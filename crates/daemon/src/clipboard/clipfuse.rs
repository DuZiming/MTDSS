//! FUSE 按需挂载子系统(V4-3 T7,spec §6.4):剪切板文件粘贴的零下载底座。
//!
//! **形态**:复制文件条目入板时,把条目内文件按需挂成本机目录
//! (`{home}/clipfuse/<entry 短码>/`,home = `~/.mtdss` 数据目录),剪贴板
//! 系统层(T8)以 file:// URIs 写系统剪切板——文件管理器粘贴时经内核
//! FUSE 回调逐块向源端发起 Range 读,零预下载(用户钦定);条目卸载后
//! 路径即刻 ENOENT。copy-only 语义(不涉 cut 后删源)。
//!
//! **读路径 = 回环预览服务器的第四消费者**(spec §3/§6.4):FUSE read →
//! [`crate::preview::loopback::ranged_read`](handle 级 Range 读缝,与
//! `/f/{h}/raw` 同底座:块缓存/并发帽/空闲记账全复用既有原语)→ 30s 有
//! 界超时,停滞即 EIO(文件管理器报错,诚实失败;计划 Review Focus #2
//! 钉死 `fuse_read_timeout_maps_to_eio`)。源离线/读取失败同映 EIO。
//!
//! **失败语义**:复制时源不可开 = 整条目拒挂(文件不入板 + T8 toast,
//! 文字照常);读时源消失/超时 = EIO。退路门缺席 =
//! [`file_paste_available`] = false → 文件面整面禁用,**不降级预下载**
//! (钦定不破);文字/图片/查看全不受影响。
//!
//! **生命周期**:[`ensure_mounted`] 惰性挂载(同条目幂等);daemon 启动
//! [`startup_heal`] 扫 /proc/mounts 残留 `fusermount3 -u -z` 强卸自愈
//! (T0 spike F3:kill -9 残留 ~1s 清空);daemon 退出 [`shutdown_unmount`]
//! 逐挂载 `fusermount3 -u` 收口(spike F2);条目轮出/墓碑 [`evict`] 即刻
//! 摘除。挂载收口先显式 `-u` 再 drop 会话——fuser 的 Mount::drop 见挂载
//! 已卸即跳过(其二卸载竞态防护面),会话线程随 /dev/fuse EOF 自终。
//!
//! **线程形态**:fuser 会话跑在专属线程(单线程分派,kernel 请求串行;
//! 文件管理器并行缓冲的并发由引擎并发 Range 承担——每读独立入块缓存与
//! 并发帽)。会话线程与 T8 捕获线程都无 tokio 上下文,读经子系统专属
//! 多线程运行时 block_on(多调用方 block_on 于 multi_thread 运行时合法)。
//!
//! **测试口径**:纯函数内联单测(条目→fs 树映射[嵌套 rel/重名消歧/越界
//! 拒]/墓碑 ENOENT 语义、退路门探测 mock、短码、mtab 解码、超时→EIO)
//! WSL/CI ubuntu 直跑;真挂载 e2e 见 `tests/clipfuse_e2e.rs`(env 门
//! `MTDSS_FUSE_TESTS=1` 且 `/dev/fuse` 在场)。Windows 零编译面(本模块
//! 整体 cfg 门)。

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fuser::{
    FileAttr, FileType, Filesystem, MountOption, ReplyAttr, ReplyData, ReplyDirectory,
    ReplyEntry, Request,
};

use super::model::{ClipEntry, ClipFile};
use crate::preview::handles::{HandleRegistry, OpenError};
use crate::preview::loopback::ranged_read;
use crate::preview::source::{open_source, FileSource, RemoteFileSource};
use crate::state::DaemonState;

// ---------- 常量 ----------

/// 读超时(spec §6.4「30s 有界」;env 缩时注入仅测试面)。
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// attr/entry TTL(内核缓存界;树静态,秒级足够)。
const TTL: Duration = Duration::from_secs(1);
/// 条目短码长度(entry id 前 12 字符;挂载目录名)。
const CODE_LEN: usize = 12;
/// FUSE fsname(挂载识别面;heal 过滤按挂载点前缀,此名仅诊断用)。
const FS_NAME: &str = "mtdss-clipfuse";
/// fusermount3 二进制名(退路门探测与卸载同源)。
const FUSERMOUNT3: &str = "fusermount3";
/// 启动自愈轮询上界(spike F3 实测 ~1s 清空;5s 为慢机余量)。
const HEAL_WAIT: Duration = Duration::from_secs(5);
/// 自愈轮询步长。
const HEAL_POLL: Duration = Duration::from_millis(250);

// ---------- 纯函数:短码 / 条目→fs 树映射 ----------

/// 条目挂载短码(entry id 前 12 字符;同 id 恒同码;非安全字符折叠为
/// `_`,目录名永远无路径分隔符)。
fn mount_code(entry_id: &str) -> String {
    let code: String = entry_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(CODE_LEN)
        .collect();
    if code.is_empty() {
        "entry".into()
    } else {
        code
    }
}

/// 条目文件 → 挂载内相对路径表(纯函数;嵌套 rel/重名消歧/越界拒)。
///
/// - 基准 rel = 显示名按分隔符(`/`、`\`)切分量——条目名内嵌套序列按
///   目录链布局(文件夹复制后续波零改);
/// - 空分量与 `.` 丢弃,`..` 分量剥除(挂载根永不被越出,fail-safe);
/// - 分量被剥净 → 兜底 `file-{i}`;
/// - 精确重名消歧:首个保留原名,第 k 个撞名落 `{stem}-{k}{ext}`
///   (文件管理器惯例面),生成名再撞继续 +k 直至空闲。
///
/// 返回 (rel, 文件序号) 按条目序——读路径按序号回源 [`ClipFile`]。
fn entry_layout(files: &[ClipFile]) -> Vec<(String, usize)> {
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        // 分量清洗:空分量与 "." 丢弃,".." 剥除(fail-safe,永不越根)
        let comps: Vec<&str> = f
            .name
            .split(['/', '\\'])
            .filter(|c| !c.is_empty() && *c != "." && *c != "..")
            .collect();
        let fallback = format!("file-{i}");
        let base = if comps.is_empty() {
            fallback.clone()
        } else {
            comps.join("/")
        };
        let rel = if used.insert(base.clone()) {
            base
        } else {
            // 精确重名:首个保留原名,后续 {stem}-{k}{ext},生成名再撞继续 +k
            let prefix = comps[..comps.len().saturating_sub(1)]
                .iter()
                .map(|c| format!("{c}/"))
                .collect::<String>();
            let last = comps.last().copied().unwrap_or("");
            let (stem, ext) = match last.rsplit_once('.') {
                Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
                _ => (last.to_string(), String::new()),
            };
            let mut rel;
            let mut k = 2usize;
            loop {
                rel = format!("{prefix}{stem}-{k}{ext}");
                if used.insert(rel.clone()) {
                    break;
                }
                k += 1;
            }
            rel
        };
        out.push((rel, i));
    }
    out
}

/// 挂载树节点(目录链或文件叶)。
struct FuseNode {
    parent: u64,
    name: OsString,
    kind: FuseKind,
}

#[derive(Clone, Copy)]
enum FuseKind {
    Dir,
    /// 文件叶;载荷 = [`entry_layout`] 表里的文件序号。
    File { spec: usize },
}

/// 条目 → ino 树(纯映射;lookup/readdir 全查本表,挂载期静态)。
/// ino 从 2 起顺序分配(1 = 根,不复用;树随挂载生命周期)。
struct FuseTree {
    nodes: HashMap<u64, FuseNode>,
    /// 目录 → 孩子序号(名字序,确定性 readdir 续读面)。
    children: HashMap<u64, Vec<u64>>,
}

impl FuseTree {
    /// 根 ino。
    const ROOT: u64 = 1;

    /// 从相对路径表建树:逐分量走目录链,同名目录复用,文件叶挂 `spec`
    /// 序号(树只含条目现行文件——墓碑/轮出后不建树,路径即 ENOENT)。
    fn build(layout: &[(String, usize)]) -> Self {
        let mut nodes = HashMap::new();
        nodes.insert(
            Self::ROOT,
            FuseNode {
                parent: Self::ROOT,
                name: OsString::from("/"),
                kind: FuseKind::Dir,
            },
        );
        let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut next = Self::ROOT + 1;
        for (rel, spec_idx) in layout {
            let comps: Vec<&str> = rel.split('/').collect();
            let last = comps.len() - 1;
            let mut parent = Self::ROOT;
            for (ci, comp) in comps.iter().enumerate() {
                let is_file = ci == last;
                let found = children
                    .get(&parent)
                    .and_then(|v| v.iter().copied().find(|ino| nodes[ino].name == *comp));
                if let Some(ino) = found {
                    // 同名节点复用(目录链交汇);文件叶不重名(entry_layout
                    // 消歧面)——防御面:同名文件叶指最新 spec。
                    if !is_file {
                        parent = ino;
                        continue;
                    }
                    if let FuseKind::File { spec } = &mut nodes.get_mut(&ino).expect("在树").kind {
                        *spec = *spec_idx;
                        parent = ino;
                        continue;
                    }
                }
                let ino = next;
                next += 1;
                nodes.insert(
                    ino,
                    FuseNode {
                        parent,
                        name: OsString::from(*comp),
                        kind: if is_file {
                            FuseKind::File { spec: *spec_idx }
                        } else {
                            FuseKind::Dir
                        },
                    },
                );
                children.entry(parent).or_default().push(ino);
                parent = ino;
            }
        }
        // 孩子名字序(readdir 稳定续读面;HashMap 无序,必须排序定案)
        for v in children.values_mut() {
            v.sort_by(|a, b| nodes[a].name.cmp(&nodes[b].name));
        }
        Self { nodes, children }
    }

    /// 子查找(内核 lookup;缺席 = None = ENOENT)。
    fn lookup(&self, parent: u64, name: &OsStr) -> Option<u64> {
        self.children
            .get(&parent)?
            .iter()
            .copied()
            .find(|ino| self.nodes[ino].name == name)
    }

    /// 节点读取。
    fn node(&self, ino: u64) -> Option<&FuseNode> {
        self.nodes.get(&ino)
    }

    /// 目录孩子(名字序;readdir 稳定序)。
    fn children_of(&self, ino: u64) -> &[u64] {
        self.children.get(&ino).map(Vec::as_slice).unwrap_or(&[])
    }

    /// 文件叶的 spec 序号(非文件 = None)。
    fn file_spec(&self, ino: u64) -> Option<usize> {
        match &self.nodes.get(&ino)?.kind {
            FuseKind::File { spec } => Some(*spec),
            FuseKind::Dir => None,
        }
    }
}

// ---------- 纯函数:退路门探测 / mtab 解析 ----------

/// 退路门判定(纯;真值注入):`/dev/fuse` 与 `fusermount3` 两者齐备才
/// 可用(spec §6.4;缺席 = 文件面禁用,不降级预下载)。
fn probe_from(dev_fuse: bool, fusermount3: bool) -> bool {
    dev_fuse && fusermount3
}

/// PATH 扫描(纯;`probe` 注入存在性/可执行判定,生产闭包走
/// PermissionsExt):任一 PATH 目录下命中即真;空段跳过。
fn scan_path_for(path_var: &str, tool: &str, probe: impl Fn(&Path) -> bool) -> bool {
    path_var.split(':').filter(|dir| !dir.is_empty()).any(|dir| probe(&Path::new(dir).join(tool)))
}

/// `/proc/mounts` 挂载点字段解码(`\040` 空格等八进制转义还原;其余
/// 反斜杠原样保留——只认合法三联八进制)。
fn unescape_mount(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('\\') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + 1..];
        let oct = tail.as_bytes();
        if oct.len() >= 3 && oct[..3].iter().all(|b| (b'0'..=b'7').contains(b)) {
            // 三联八进制(2^8 界内,高位 ≤ 3——解析恒成功)
            if let Some(b) = u32::from_str_radix(&tail[..3], 8).ok().and_then(|v| u8::try_from(v).ok()) {
                out.push(b as char);
                rest = &tail[3..];
                continue;
            }
        }
        out.push('\\');
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// 残留挂载点解析(纯;mtab 内容注入):fstype `fuse*` 且挂载点恰为
/// root 或其子路径的行——只有本子系统在自身根下挂载,前缀即所有权。
fn mtab_residues(mtab: &str, root: &Path) -> Vec<String> {
    let root_s = root.to_string_lossy().trim_end_matches('/').to_string();
    let mut out = Vec::new();
    for line in mtab.lines() {
        let mut it = line.split(' ');
        let _dev = it.next();
        let Some(mp) = it.next() else { continue };
        let Some(fstype) = it.next() else { continue };
        if !fstype.starts_with("fuse") {
            continue;
        }
        let mp = unescape_mount(mp);
        if mp == root_s || mp.starts_with(&format!("{root_s}/")) {
            out.push(mp);
        }
    }
    out.sort();
    out.dedup();
    out
}

/// 挂载根(`{home}/clipfuse`;home = `~/.mtdss` 数据目录,生产默认落
/// `~/.mtdss/clipfuse`)。
fn clipfuse_root(home: &Path) -> PathBuf {
    home.join("clipfuse")
}

// ---------- 退路门(启动探测,OnceLock 缓存) ----------

/// 退路门(T8 据此拒绝文件入板;启动探测由 lib.rs 预热,此处惰性兜底):
/// `/dev/fuse` 在场 ∧ `fusermount3` 在 PATH(可执行)。OnceLock 缓存
/// (探测面进程内恒定——设备节点与 PATH 中途增减不翻面)。
pub fn file_paste_available() -> bool {
    static AVAIL: OnceLock<bool> = OnceLock::new();
    *AVAIL.get_or_init(|| {
        let dev = Path::new("/dev/fuse").exists();
        let tool = scan_path_for(&std::env::var("PATH").unwrap_or_default(), FUSERMOUNT3, |p| {
            p.is_file()
                && std::fs::metadata(p).is_ok_and(|m| {
                    use std::os::unix::fs::PermissionsExt;
                    m.permissions().mode() & 0o111 != 0
                })
        });
        let ok = probe_from(dev, tool);
        tracing::info!(available = ok, dev_fuse = dev, fusermount3 = tool, "FUSE 退路门探测");
        ok
    })
}

// ---------- 读身份与有界读 ----------

/// 挂载内单文件的读身份(源装配与读共用;registry handle 随 60s 空闲
/// 清扫失效——挂载后分钟级才粘贴是常态,重开恰一次)。
struct HandleSpec {
    device: String,
    path: String,
    mtime: i64,
    size: u64,
    /// true = 本机源(origin = self/local,挂载时定案;本机文件不随登录
    /// 态漂移);false = 远端 ctrl 按需读源。
    is_local: bool,
    /// registry handle(读经 ranged_read;NotFound 即重开换新)。
    handle: Mutex<String>,
}

/// 读失败面(FUSE 回调一律映 EIO;enum 仅为测试断言与留痕)。
#[derive(Debug)]
enum ReadFailure {
    /// 30s 有界超时(停滞即败,daemon 不锁死——Review Focus #2)。
    Timeout,
    /// 源读失败(离线/短读尽/重开失败等)。
    Io(io::Error),
}

impl ReadFailure {
    /// FUSE errno(全部映 EIO,诚实失败)。
    fn errno(&self) -> i32 {
        libc::EIO
    }

    /// 留痕面(超时/源错的可读详情;读内件 = dead-code 消费点)。
    fn detail(&self) -> String {
        match self {
            Self::Timeout => "读取超时(有界壳)".into(),
            Self::Io(e) => format!("{e}"),
        }
    }
}

/// 读超时(env 缩时注入仅测试面 `MTDSS_TEST_FUSE_READ_TIMEOUT_MS`;
/// 生产恒 30s)。
fn read_timeout() -> Duration {
    std::env::var("MTDSS_TEST_FUSE_READ_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(READ_TIMEOUT)
}

/// 有界单读(超时壳包 [`read_via`];超时/失败 → [`ReadFailure`],调用面
/// 映 EIO)。`state` 在场 = handle 失效时允许重开(生产);None = 单发
/// (测试/挂载前)。`timeout` 由调用面给(生产 = [`read_timeout`] 注入
/// 面,测试注入短值)。
async fn read_bounded(
    registry: &Arc<HandleRegistry>,
    cache: &crate::preview::loopback::Readahead,
    spec: &HandleSpec,
    offset: u64,
    len: u32,
    state: Option<&std::sync::Weak<DaemonState>>,
    timeout: Duration,
) -> Result<Vec<u8>, ReadFailure> {
    match tokio::time::timeout(timeout, read_via(registry, cache, spec, offset, len, state)).await {
        Ok(r) => r.map_err(ReadFailure::Io),
        Err(_elapsed) => Err(ReadFailure::Timeout),
    }
}

/// 经 registry handle 读一把;NotFound(空闲清扫收走)∧ state 在场 =
/// 重开恰一次再读(源消失/size 漂移 = 诚实失败)。须在 fuse_rt 上下文
/// 内调用(重开的 RemoteFileSource 抓当前运行时句柄)。
async fn read_via(
    registry: &Arc<HandleRegistry>,
    cache: &crate::preview::loopback::Readahead,
    spec: &HandleSpec,
    offset: u64,
    len: u32,
    state: Option<&std::sync::Weak<DaemonState>>,
) -> io::Result<Vec<u8>> {
    let h = spec.handle.lock().unwrap().clone();
    match ranged_read(registry, cache, &h, offset, len).await {
        Err(e) if e.kind() == io::ErrorKind::NotFound && state.is_some() => {
            // 空闲清扫收走的 handle(挂载常态:复制后分钟级才粘贴)——
            // 重开恰一次(源消失/size 漂移 = 诚实失败)。
            let st = state
                .expect("上方已验在场")
                .upgrade()
                .ok_or_else(|| io::Error::other("daemon 已收尾"))?;
            let nh = open_handle_for(&st, spec)?;
            *spec.handle.lock().unwrap() = nh.clone();
            ranged_read(registry, cache, &nh, offset, len).await
        }
        r => r,
    }
}

/// 单文件源装配 + 开 registry handle(挂载与重开共用缝;declared size
/// 核对在场——源尺寸漂移 = Stale 诚实失败)。须在 fuse_rt 上下文内调用
/// (RemoteFileSource 构造抓当前运行时句柄)。
fn open_handle_for(state: &Arc<DaemonState>, spec: &HandleSpec) -> io::Result<String> {
    let source: Arc<dyn FileSource> = if spec.is_local {
        open_source(&spec.device, &spec.path, spec.mtime, spec.size)?
    } else {
        Arc::new(RemoteFileSource::new(
            state,
            &spec.device,
            &spec.path,
            spec.mtime,
            spec.size,
        ))
    };
    state
        .preview_gate()
        .registry()
        .open(&spec.device, &spec.path, Some(spec.mtime), Some(spec.size), source)
        .map_err(|e: OpenError| match e {
            OpenError::Stale(m) => io::Error::other(m),
        })
}

// ---------- 挂载簿册与生命周期 ----------

/// 活挂载(key = entry id;值 = 收口所需的簿记)。
struct MountHandle {
    entry_id: String,
    mountpoint: PathBuf,
    /// ensure_mounted 幂等返回的路径表(条目序)。
    paths: Vec<PathBuf>,
    /// 每文件 registry handle(卸载时 close 引用;registry 句柄随簿册,
    /// 引用计数面与 gate 同源)。
    registry: Arc<HandleRegistry>,
    handles: Vec<String>,
    /// fuser 后台会话(在场 = 挂载活着;收口 drop)。
    session: Mutex<Option<fuser::BackgroundSession>>,
}

static MOUNTS: OnceLock<Mutex<HashMap<String, Arc<MountHandle>>>> = OnceLock::new();

fn mounts() -> &'static Mutex<HashMap<String, Arc<MountHandle>>> {
    MOUNTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 子系统专属运行时(fuser 会话线程与 T8 捕获线程无 tokio 上下文;
/// multi_thread 使多调用方 block_on 合法——FUSE 串行分派下的读阻塞不占
/// daemon 运行时)。
fn fuse_rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("clipfuse 运行时构建失败")
    })
}

/// 同步入口的统一驱动面:调用线程可能是任何 tokio 执行器上下文(e2e
/// 直驱/未来 async 调用方——block_on 即「自运行时内起运行时」panic),
/// 也可能是裸线程(T8 捕获线程——无运行时句柄)。统一投 fuse_rt 阻塞池
/// 执行并同步收结果:池线程无执行器上下文,内层 block_on 恒合法(阻塞
/// 池按需扩线程,无饿死面)。
fn on_fuse_rt_blocking<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    fuse_rt().spawn_blocking(move || {
        let _ = tx.send(f());
    });
    rx.recv().expect("fuse_rt 阻塞池回传结果")
}

/// clipfuse 块缓存(与回环服务器同原语、独立实例——服务器重绑换代即换
/// 缓存,本表随进程;64MiB LRU 同规格)。
fn clip_cache() -> &'static crate::preview::loopback::Readahead {
    static C: OnceLock<crate::preview::loopback::Readahead> = OnceLock::new();
    C.get_or_init(crate::preview::loopback::Readahead::new)
}

/// 惰性挂载(复制入板时剪贴板系统层 T8 消费):同条目幂等(已挂 = 返回
/// 既有路径,单挂载);任一文件源不可开 = None(**文件不入板**,spec
/// §6.4,文字照常);退路门缺席 = None。返回条目各文件的挂载绝对路径
/// (条目序;file:// URIs 来源,嵌套 rel 已在路径里)。
pub(crate) fn ensure_mounted(state: &Arc<DaemonState>, entry: &ClipEntry) -> Option<Vec<PathBuf>> {
    if !entry.is_files || entry.files.is_empty() {
        return None;
    }
    if !file_paste_available() {
        tracing::warn!("FUSE 退路门缺席,文件不入板(文字/图片不受影响)");
        return None;
    }
    let state = Arc::clone(state);
    let entry = entry.clone();
    on_fuse_rt_blocking(move || ensure_mounted_locked(state, entry))
}

/// 挂载本体(经 [`on_fuse_rt_blocking`] 落池线程;簿册锁横跨全程——挂载
/// 是稀有慢操作,串行化防同条目双挂载竞速)。
fn ensure_mounted_locked(state: Arc<DaemonState>, entry: ClipEntry) -> Option<Vec<PathBuf>> {
    let mut map = mounts().lock().unwrap();
    if let Some(m) = map.get(&entry.id) {
        return Some(m.paths.clone());
    }
    let is_local = entry.origin_device == "local"
        || state.self_device_id().as_deref() == Some(entry.origin_device.as_str());
    let root = clipfuse_root(&state.home());
    let code = mount_code(&entry.id);
    let mountpoint = root.join(&code);
    let layout = entry_layout(&entry.files);
    let tree = FuseTree::build(&layout);
    // 全源装配 + 开 handle(任一失败 = 整条目拒挂,spec §6.4「复制时源
    // 离线 = 文件不入板」)。fuse_rt 上下文:RemoteFileSource 抓运行时句柄。
    let mut specs: Vec<HandleSpec> = Vec::with_capacity(entry.files.len());
    let mut handles: Vec<String> = Vec::with_capacity(entry.files.len());
    let opened = fuse_rt().block_on(async {
        for f in &entry.files {
            let spec = HandleSpec {
                device: entry.origin_device.clone(),
                path: f.path.clone(),
                mtime: f.mtime,
                size: f.size,
                is_local,
                handle: Mutex::new(String::new()),
            };
            let h = open_handle_for(&state, &spec)?;
            *spec.handle.lock().unwrap() = h.clone();
            specs.push(spec);
            handles.push(h);
        }
        Ok::<(), io::Error>(())
    });
    if let Err(e) = opened {
        tracing::warn!(entry = %entry.id, error = %e, "源不可开,文件不入板(文字照常)");
        return None;
    }
    // 挂载点就位 + fuser 会话(spawn_mount2;失败 = 文件不入板)
    if let Err(e) = std::fs::create_dir_all(&mountpoint) {
        tracing::warn!(entry = %entry.id, error = %e, "挂载点创建失败,文件不入板");
        let reg = state.preview_gate().registry();
        for h in &handles {
            reg.close(h);
        }
        return None;
    }
    let fs = ClipFuseFs {
        tree,
        specs,
        state: Arc::downgrade(&state),
        cache: clip_cache(),
    };
    match fuser::spawn_mount2(fs, &mountpoint, &[MountOption::FSName(FS_NAME.to_string())]) {
        Ok(session) => {
            let paths: Vec<PathBuf> = layout.iter().map(|(rel, _)| mountpoint.join(rel)).collect();
            map.insert(
                entry.id.clone(),
                Arc::new(MountHandle {
                    entry_id: entry.id.clone(),
                    mountpoint: mountpoint.clone(),
                    paths: paths.clone(),
                    registry: state.preview_gate().registry(),
                    handles,
                    session: Mutex::new(Some(session)),
                }),
            );
            tracing::info!(
                entry = %entry.id,
                mountpoint = %mountpoint.display(),
                files = entry.files.len(),
                "clipfuse 挂载完成"
            );
            Some(paths)
        }
        Err(e) => {
            tracing::warn!(entry = %entry.id, error = %e, "clipfuse 挂载失败,文件不入板");
            let reg = state.preview_gate().registry();
            for h in &handles {
                reg.close(h);
            }
            let _ = std::fs::remove_dir(&mountpoint); // 空挂载点不残留
            None
        }
    }
}

/// 条目轮出/墓碑的即刻摘除面(T8+/store 接线;幂等):卸载 + 关 handle
/// 引用。此后该条目路径即刻 ENOENT(spec §6.4)。返回是否有挂载被摘。
pub fn evict(entry_id: &str) -> bool {
    let m = mounts().lock().unwrap().remove(entry_id);
    let Some(m) = m else {
        return false;
    };
    end_mount(&m);
    true
}

/// daemon 退出收口(spec §6.4 退出 lazy unmount):全部活挂载
/// `fusermount3 -u`。崩溃/kill 不经过此处——残留由下次启动
/// [`startup_heal`] 自愈。
pub fn shutdown_unmount() {
    let all: Vec<Arc<MountHandle>> =
        mounts().lock().unwrap().drain().map(|(_, v)| v).collect();
    for m in &all {
        end_mount(m);
    }
    if !all.is_empty() {
        tracing::info!(count = all.len(), "clipfuse 全量收口完成");
    }
}

/// 单挂载收口:显式 `fusermount3 -u`(spike F2 口径;EBUSY 在途读面 =
/// 残留,下一启动自愈)→ drop 会话(fuser 的 Mount::drop 见挂载已卸即
/// 跳过,防其二卸载竞态)→ 会话线程随 /dev/fuse EOF 自终(detach 收尾,
/// 不占调用方)→ close 每文件 handle 引用。
fn end_mount(m: &MountHandle) {
    tracing::info!(entry = %m.entry_id, mountpoint = %m.mountpoint.display(), "clipfuse 卸载");
    let _ = std::process::Command::new(FUSERMOUNT3)
        .arg("-u")
        .arg(&m.mountpoint)
        .output();
    let sess = m.session.lock().unwrap().take();
    drop(sess); // Mount::drop 见挂载已卸即跳过(fuser 防竞态面);会话线程自终
    for h in &m.handles {
        m.registry.close(h); // 引用计数归位(fd 即释;余引用属他消费者不受影响)
    }
}

/// 启动自愈(T0 spike F3):/proc/mounts 中落在本子系统根下的 fuse 挂载
/// = 上代崩溃残留 → `fusermount3 -u -z` 强卸,轮询挂载表直至清空(有界
/// [`HEAL_WAIT`])。尽力而为:失败仅 warn(退路门与 ensure_mounted 承接
/// 挂载面)。
pub fn startup_heal(home: &Path) {
    let root = clipfuse_root(home);
    let mtab = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let targets = mtab_residues(&mtab, &root);
    if targets.is_empty() {
        return; // 净表:零动作(常态;e2e 幂等冒烟同面)
    }
    tracing::warn!(count = targets.len(), "clipfuse 崩溃残留,启动自愈强卸");
    for t in &targets {
        let _ = std::process::Command::new(FUSERMOUNT3)
            .args(["-u", "-z"])
            .arg(t)
            .output();
        // 轮询有界(spike F3 实测 ~1s 清空)
        let deadline = std::time::Instant::now() + HEAL_WAIT;
        while std::time::Instant::now() < deadline {
            let cur = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
            if mtab_residues(&cur, &root).is_empty() {
                break;
            }
            std::thread::sleep(HEAL_POLL);
        }
    }
    let cur = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    if !mtab_residues(&cur, &root).is_empty() {
        tracing::warn!("clipfuse 残留强卸未清空(挂载面由退路门与 ensure_mounted 承接)");
    }
}

// ---------- FUSE 文件系统本体 ----------

/// FUSE 文件系统本体(单条目挂载;树静态,读走有界 ranged_read)。
struct ClipFuseFs {
    tree: FuseTree,
    specs: Vec<HandleSpec>,
    /// daemon state 弱引用(读面 gate registry 取用与重开;升级失败 =
    /// daemon 收尾,读面 EIO)。
    state: std::sync::Weak<DaemonState>,
    cache: &'static crate::preview::loopback::Readahead,
}

/// 时间换算(Unix 毫秒 → SystemTime;缺省 0 = epoch,proto 口径)。
fn unix_ms(ms: i64) -> SystemTime {
    if ms <= 0 {
        UNIX_EPOCH
    } else {
        UNIX_EPOCH + Duration::from_millis(ms as u64)
    }
}

impl ClipFuseFs {
    /// 节点属性(uid/gid 取请求方——挂载面无 allow_other,请求方即挂载
    /// 用户本人;目录 size 惯例 4096,nlink 2)。
    fn attr_of(&self, ino: u64, req: &Request<'_>) -> Option<FileAttr> {
        let node = self.tree.node(ino)?;
        let (kind, perm, nlink, size, mtime) = match node.kind {
            FuseKind::Dir => (FileType::Directory, 0o755, 2, 4096u64, unix_ms(0)),
            FuseKind::File { spec } => {
                let s = &self.specs[spec];
                let now = unix_ms(s.mtime);
                (FileType::RegularFile, 0o644, 1, s.size, now)
            }
        };
        Some(FileAttr {
            ino,
            size,
            blocks: size.div_ceil(512),
            atime: mtime,
            mtime,
            ctime: mtime,
            crtime: mtime,
            kind,
            perm,
            nlink,
            uid: req.uid(),
            gid: req.gid(),
            rdev: 0,
            blksize: 512,
            flags: 0,
        })
    }
}

impl Filesystem for ClipFuseFs {
    fn lookup(&mut self, req: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEntry) {
        match self.tree.lookup(parent, name).and_then(|ino| self.attr_of(ino, req)) {
            Some(attr) => reply.entry(&TTL, &attr, 0),
            None => reply.error(libc::ENOENT),
        }
    }

    fn getattr(&mut self, req: &Request<'_>, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        match self.attr_of(ino, req) {
            Some(attr) => reply.attr(&TTL, &attr),
            None => reply.error(libc::ENOENT),
        }
    }

    fn read(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        size: u32,
        _flags: i32,
        _lock_owner: Option<u64>,
        reply: ReplyData,
    ) {
        let spec_idx = match self.tree.file_spec(ino) {
            Some(s) => s,
            None => {
                reply.error(libc::ENOENT);
                return;
            }
        };
        let off = offset.max(0) as u64;
        let spec = &self.specs[spec_idx];
        if off >= spec.size {
            reply.data(&[]); // 越界读 = EOF 空读(FUSE 常规)
            return;
        }
        let Some(state) = self.state.upgrade() else {
            reply.error(libc::EIO); // daemon 收尾,诚实失败
            return;
        };
        let registry = state.preview_gate().registry();
        let res = fuse_rt().block_on(read_bounded(
            &registry,
            self.cache,
            spec,
            off,
            size,
            Some(&self.state),
            read_timeout(),
        ));
        match res {
            Ok(bytes) => reply.data(&bytes),
            Err(e) => {
                tracing::warn!(failure = %e.detail(), ino, offset, size, "clipfuse 读失败(映 EIO)");
                reply.error(e.errno());
            }
        }
    }

    fn readdir(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        mut reply: ReplyDirectory,
    ) {
        let Some(node) = self.tree.node(ino) else {
            reply.error(libc::ENOENT);
            return;
        };
        if !matches!(node.kind, FuseKind::Dir) {
            reply.error(libc::ENOTDIR);
            return;
        }
        // . / .. / 孩子(名字序;offset = 枚举序号续读,spike 同款)
        let mut entries: Vec<(u64, OsString, FileType)> = vec![
            (ino, OsString::from("."), FileType::Directory),
            (node.parent, OsString::from(".."), FileType::Directory),
        ];
        for c in self.tree.children_of(ino) {
            let Some(n) = self.tree.node(*c) else { continue };
            let kind = match n.kind {
                FuseKind::Dir => FileType::Directory,
                FuseKind::File { .. } => FileType::RegularFile,
            };
            entries.push((*c, n.name.clone(), kind));
        }
        for (i, (eino, name, kind)) in entries.iter().enumerate() {
            let i = i as i64 + 1;
            if i <= offset {
                continue;
            }
            if reply.add(*eino, i, *kind, name) {
                break;
            }
        }
        reply.ok();
    }
}

// ---------- 内联单测(纯函数 + mock 读面;WSL/CI ubuntu 直跑) ----------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::loopback::Readahead;

    /// Mock 源:静态字节 / 挂起(超时臂,10s 自缚防泄漏)/ 恒错(EIO 臂)。
    struct MockSource {
        size: u64,
        behavior: MockBehavior,
    }

    enum MockBehavior {
        Static(Vec<u8>),
        Hang,
        Fail,
    }

    impl FileSource for MockSource {
        fn size(&self) -> u64 {
            self.size
        }

        fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<usize> {
            match &self.behavior {
                MockBehavior::Static(b) => {
                    let start = off as usize;
                    if start >= b.len() {
                        return Ok(0);
                    }
                    let n = buf.len().min(b.len() - start);
                    buf[..n].copy_from_slice(&b[start..start + n]);
                    Ok(n)
                }
                MockBehavior::Hang => {
                    for _ in 0..100 {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(io::Error::other("hang 自缚结束(测试应早已超时)"))
                }
                MockBehavior::Fail => Err(io::Error::other("mock 源读失败")),
            }
        }
    }

    fn static_source(bytes: Vec<u8>) -> Arc<dyn FileSource> {
        let size = bytes.len() as u64;
        Arc::new(MockSource { size, behavior: MockBehavior::Static(bytes) })
    }

    fn spec_with_handle(h: String, size: u64) -> HandleSpec {
        HandleSpec {
            device: "dev-a".into(),
            path: "/p".into(),
            mtime: 0,
            size,
            is_local: true,
            handle: Mutex::new(h),
        }
    }

    fn clip_file(name: &str) -> ClipFile {
        ClipFile { path: format!("/src/{name}"), name: name.to_string(), size: 1, mtime: 0 }
    }

    // ---------- 短码 ----------

    /// 短码稳定:同 id 恒同码;截断 ≤12;非法字符折叠(无路径分隔符)。
    #[test]
    fn mount_code_stable_and_safe() {
        let id = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(mount_code(id), "0123456789ab");
        assert_eq!(mount_code(id), mount_code(id), "同 id 恒同码");
        assert_eq!(mount_code(id).len(), CODE_LEN);
        assert_eq!(mount_code(""), "entry", "空 id 兜底");
        for bad in ["a/b", "..\\x", "白板"] {
            let c = mount_code(bad);
            assert!(c.len() <= CODE_LEN);
            assert!(!c.contains('/') && !c.contains('\\'), "短码无路径分隔符: {c}");
        }
    }

    // ---------- 条目→fs 树映射 ----------

    /// 嵌套 rel:名内 `/` 分量按目录链布局;`.`/空分量丢弃。
    #[test]
    fn entry_layout_nested_rel() {
        let files = vec![
            clip_file("a.txt"),
            clip_file("sub/a.txt"),
            clip_file("sub/deep/b.bin"),
            clip_file("sub/./c.md"),
        ];
        let layout = entry_layout(&files);
        let rels: Vec<&str> = layout.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(rels, vec!["a.txt", "sub/a.txt", "sub/deep/b.bin", "sub/c.md"]);
    }

    /// 重名消歧:同名文件各自有路;与生成名再撞继续 +k;全行互异。
    #[test]
    fn entry_layout_renames_collisions() {
        let files = vec![clip_file("a.txt"), clip_file("a.txt"), clip_file("a-2.txt"), clip_file("a.txt")];
        let layout = entry_layout(&files);
        let rels: Vec<&str> = layout.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(rels[0], "a.txt", "首个保留原名");
        assert_eq!(rels[1], "a-2.txt", "第二份 = stem-2ext");
        assert_eq!(rels[2], "a-2-2.txt", "原名 a-2.txt 已被占,自名派生 a-2-2.txt");
        assert_eq!(rels[3], "a-3.txt", "a.txt 第 k 撞继续 +k(2 已占 → 3)");
        let uniq: HashSet<&str> = rels.iter().copied().collect();
        assert_eq!(uniq.len(), rels.len(), "全行互异");
    }

    /// 越界拒:`..` 剥除、绝对前缀剥净、纯分隔符名兜底——rel 永不出挂载根。
    #[test]
    fn entry_layout_never_escapes_root() {
        let files = vec![
            clip_file("../evil.txt"),
            clip_file("..\\..\\evil2.txt"),
            clip_file("/abs/path/x.txt"),
            clip_file("///"),
            clip_file(""),
            clip_file("."),
        ];
        let layout = entry_layout(&files);
        for (rel, i) in &layout {
            assert!(!rel.starts_with('/'), "rel 不得为绝对路径: {rel}");
            assert!(!rel.split('/').any(|c| c == ".."), "rel 不得含 ..: {rel}");
            assert!(!rel.is_empty(), "空 rel 应兜底(序 {i})");
        }
        assert_eq!(layout[0].0, "evil.txt", ".. 剥除后保留其余分量");
        assert_eq!(layout[2].0, "abs/path/x.txt", "绝对前缀剥净");
        assert_eq!(layout[3].0, "file-3", "纯分隔符名兜底 file-序号");
        assert_eq!(layout[4].0, "file-4");
        assert_eq!(layout[5].0, "file-5");
    }

    /// 树查找与墓碑 ENOENT 语义:树只含条目现行文件;缺席 = ENOENT;
    /// 嵌套链同名目录复用;孩子名字序(readdir 稳定续读面)。
    #[test]
    fn tree_lookup_enoent_and_sorted_children() {
        let files = vec![
            clip_file("b.txt"),
            clip_file("sub/a.txt"),
            clip_file("a.txt"),
            clip_file("sub/z.txt"),
        ];
        let layout = entry_layout(&files);
        let tree = FuseTree::build(&layout);
        let root = FuseTree::ROOT;
        // 顶层面(名字序)
        let kids = tree.children_of(root);
        let names: Vec<String> = kids
            .iter()
            .map(|ino| tree.node(*ino).expect("孩子必在树").name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["a.txt", "b.txt", "sub"], "孩子名字序");
        // 嵌套链
        let sub = tree.lookup(root, OsStr::new("sub")).expect("sub 目录在场");
        assert!(matches!(tree.node(sub).expect("sub 在树").kind, FuseKind::Dir));
        let sa = tree.lookup(sub, OsStr::new("a.txt")).expect("嵌套文件在场");
        let spec_idx = tree.file_spec(sa).expect("文件叶持 spec 序号");
        assert_eq!(layout[spec_idx].0, "sub/a.txt", "spec 序号回源正确");
        // 墓碑/缺席 = ENOENT 语义(树外路径一律查无)
        assert!(tree.lookup(root, OsStr::new("ghost.txt")).is_none(), "缺席 = ENOENT");
        assert!(tree.lookup(sub, OsStr::new("missing")).is_none());
        assert!(tree.lookup(root, OsStr::new(".")).is_none(), "lookup 只认名字,不认 .");
        // 空条目(墓碑后)仅根,任何查找落空
        let empty = FuseTree::build(&[]);
        assert!(empty.children_of(FuseTree::ROOT).is_empty());
        assert!(empty.lookup(FuseTree::ROOT, OsStr::new("x")).is_none(), "空树全 ENOENT");
    }

    /// 空名兜底与 spec 序号保持:兜底文件同样可从树回源到正确序号。
    #[test]
    fn tree_keeps_spec_index_through_fallback() {
        let files = vec![clip_file(""), clip_file("ok.txt")];
        let layout = entry_layout(&files);
        assert_eq!(layout[0].0, "file-0");
        let tree = FuseTree::build(&layout);
        let ino = tree.lookup(FuseTree::ROOT, OsStr::new("file-0")).expect("兜底名在场");
        let spec_idx = tree.file_spec(ino).expect("文件叶");
        assert_eq!(spec_idx, 0, "兜底名保 spec 序号");
    }

    // ---------- 退路门探测 ----------

    /// 退路门矩阵:两者齐备才可用(spec §6.4;缺席 = 文件面禁用)。
    #[test]
    fn probe_matrix() {
        assert!(probe_from(true, true));
        assert!(!probe_from(false, true), "缺 /dev/fuse = 禁用");
        assert!(!probe_from(true, false), "缺 fusermount3 = 禁用");
        assert!(!probe_from(false, false));
    }

    /// PATH 扫描(注入判定):命中目录任一即真;空 PATH/缺席 = 假;
    /// 空段跳过但不影响后续真目录命中。
    #[test]
    fn scan_path_injected() {
        let hit = |p: &Path| p == Path::new("/usr/bin/fusermount3");
        assert!(scan_path_for("/usr/local/bin:/usr/bin:/bin", "fusermount3", hit));
        assert!(!scan_path_for("/usr/local/bin:/bin", "fusermount3", hit));
        assert!(!scan_path_for("", "fusermount3", hit));
        assert!(!scan_path_for("::", "fusermount3", hit), "全空段 = 无命中");
        assert!(
            scan_path_for("::/usr/bin", "fusermount3", hit),
            "空段跳过后真目录照常命中"
        );
    }

    // ---------- mtab 解码与残留过滤 ----------

    /// 八进制转义还原 + 残留过滤:根自身与子路径命中,fuse 外类型与
    /// 无关挂载不命中。
    #[test]
    fn mtab_decode_and_residue_filter() {
        let root = Path::new("/home/u/.mtdss/clipfuse");
        // 挂载点含空格 → /proc/mounts 里是 \040
        let mtab = concat!(
            "/dev/fuse /home/u/.mtdss/clipfuse/abc fuse.mtdss-clipfuse rw,nosuid 0 0\n",
            "/dev/fuse /home/u/.mtdss/clipfuse/a\\040b fuse.mtdss-clipfuse rw 0 0\n",
            "/dev/sda1 / ext4 rw 0 0\n",
            "/dev/fuse /home/u/other fuse.fuse-x rw 0 0\n",
        );
        let mut got = mtab_residues(mtab, root);
        got.sort();
        assert_eq!(got, vec!["/home/u/.mtdss/clipfuse/a b", "/home/u/.mtdss/clipfuse/abc"]);
        // 根自身命中(恰等)
        let mtab_self = "/dev/fuse /home/u/.mtdss/clipfuse fuse.mtdss-clipfuse rw 0 0\n";
        assert_eq!(mtab_residues(mtab_self, root), vec!["/home/u/.mtdss/clipfuse"]);
        // 空表/前缀相似但越界不命中
        assert!(mtab_residues("", root).is_empty());
        let near = "/dev/fuse /home/u/.mtdss/clipfusezz fuse.x rw 0 0\n";
        assert!(mtab_residues(near, root).is_empty(), "前缀相似不误吞");
    }

    // ---------- 有界读:超时→EIO / EOF / 切片 ----------

    /// 计划 Review Focus #2 钉死:`fuse_read_timeout_maps_to_eio`——源
    /// 挂起 = 有界超时(注入 200ms,远小于 30s 生产界)→ ReadFailure::
    /// Timeout → errno EIO;源报错 = ReadFailure::Io → 同映 EIO。
    #[tokio::test(flavor = "current_thread")]
    async fn fuse_read_timeout_maps_to_eio() {
        let reg = Arc::new(HandleRegistry::new());
        let cache = Readahead::new();
        // 挂起源:注入短超时,断言有界(<10s)与 Timeout→EIO
        let hang = Arc::new(MockSource { size: 4096, behavior: MockBehavior::Hang });
        let h = reg.open("dev-a", "/hang", None, None, hang).expect("开句柄");
        let spec = spec_with_handle(h, 4096);
        let t0 = std::time::Instant::now();
        let r = read_bounded(&reg, &cache, &spec, 0, 4096, None, Duration::from_millis(200)).await;
        assert!(t0.elapsed() < Duration::from_secs(10), "超时必须有界,实耗 {:?}", t0.elapsed());
        assert!(matches!(r, Err(ReadFailure::Timeout)), "挂起源应落 Timeout,实得 {r:?}");
        assert_eq!(r.expect_err("应落 Timeout").errno(), libc::EIO, "超时映 EIO");
        // 恒错源:Io 失败同映 EIO(超时给宽——本子断言钉「源错→Io→EIO」
        // 映射,不钉界;界由上方挂起源钉;并行测试负载下线程握手可超百毫秒,
        // 窄超时会误伤为 Timeout)
        let bad = Arc::new(MockSource { size: 4096, behavior: MockBehavior::Fail });
        let h2 = reg.open("dev-a", "/bad", None, None, bad).expect("开句柄");
        let spec2 = spec_with_handle(h2, 4096);
        let r2 = read_bounded(&reg, &cache, &spec2, 0, 100, None, Duration::from_secs(10)).await;
        assert!(matches!(r2, Err(ReadFailure::Io(_))), "错源应落 Io,实得 {r2:?}");
        assert_eq!(r2.expect_err("应落 Io").errno(), libc::EIO, "源失败映 EIO");
    }

    /// ranged_read 缝的 EOF/切片语义(经 mock 源走真块机制):offset 越界
    /// = 空;尾段 = 短切片;中部 = 精确切片;短返 = 无尾零。
    #[tokio::test(flavor = "current_thread")]
    async fn ranged_read_eof_and_slice_semantics() {
        let reg = Arc::new(HandleRegistry::new());
        let cache = Readahead::new();
        let body: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
        let src = static_source(body.clone());
        let h = reg.open("dev-a", "/data", None, None, src).expect("开句柄");
        // 越界 = EOF 空
        let r = ranged_read(&reg, &cache, &h, 2000, 100).await.expect("越界读");
        assert!(r.is_empty(), "offset ≥ size = 空(EOF)");
        // 尾段短切片
        let r = ranged_read(&reg, &cache, &h, 990, 100).await.expect("尾读");
        assert_eq!(r.len(), 10, "短读至源末");
        assert_eq!(r, body[990..], "尾段字节精确");
        // 中部切片
        let r = ranged_read(&reg, &cache, &h, 100, 50).await.expect("中读");
        assert_eq!(r, body[100..150], "中部字节精确");
        // 块界跨越(2MiB 块界在小源上退化为整源块;切长读)
        let r = ranged_read(&reg, &cache, &h, 0, 1000).await.expect("全量");
        assert_eq!(r, body, "全量字节精确");
    }
}
