//! 收件私有暂存目的地(P4a):Android 收件箱的 [`DestIo`] 实现——
//! [`FsDestIo`] 的**薄包装**。
//!
//! 磁盘面(spec §3.1/§3.5)全在 daemon 私有暂存区(默认
//! `{home}/inbox-staging`;iOS 形态 spec §5.2 经 `DaemonOpts::inbox_staging`
//! 注入 `{home}/.mtdss`——state 装配一次解析,本模块一律收**暂存区根**):
//! - 记录与 `.part`:`<staging>/.mtdss/`(intake 统一 schema/
//!   键空间/原子写,**与桌面 FsDestIo 同一布局**——写/续传/对账全部原样
//!   复用,零行为差;键空间天然隔离于桌面默认收件目录);
//! - 终件:`<staging>/<final_rel>`(finalize 原子改名落位,
//!   冲突改名 `name (n).ext` 由 FsDestIo 的 `unique_target` 天然携带);
//! - `published` 标记:P4a 增设的记录字段(发布成功后打上,intake 的
//!   `FileRecord` 是宽松 serde——未知字段加载侧忽略,桌面记录不含它),
//!   daemon 侧经 JSON 直读写(本模块),core 不动。
//!
//! 唯一覆写:**`final_state`**(spec §6.2)——记录门(done + published)
//! 给出候选 size 后,由**在场查询**收口(`fs.query_dest` → fdpass
//! `0x04`,App 查 MediaStore 真实行);**绝不 stat 暂存路径**——staged
//! 但未发布的件不得 Skip(恰是本设计要杀的假完成类),F7 失败方向铁律
//! (超时/无应答/不在场 → None 保守传输)原样承袭。桌面对账零改动(覆写
//! 只挂本收件实现)。
//!
//! 发布协调器(jobs.rs)的暂存面也在本模块:`publish_backlog`(轮落定
//! 路径 → 待发布集)、`settle_published`(删暂存终件 + 记录打标)、
//! `cleanup_inbox`(transfer.clear 的残留回收)、`sweep_legacy_records`
//! (v2-P3 旧 `inbox-records` 布局的启动清扫)。
//!
//! cfg 无关(全部本地 fs + 无 fd 的查询/发布通道;收件箱**轮的路由**在
//! flow.rs 受 cfg(unix) 门,Windows 桌面行为逐字节不变)——host 双平台
//! 单测可直构。

use std::path::{Path, PathBuf};
use std::time::Duration;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use mtdss_core::transport::intake::{
    cleanup_rels, record_key, DestIo, FsDestIo, INTAKE_DIR,
};
use mtdss_proto::manifest::FileEntry;

use crate::jobs::DestQueries;

/// 私有暂存区**默认**目录名(home 下;`.mtdss`/`tasks.json` 等 home 级
/// 键空间并列,互不触碰)。iOS 形态(spec §5.2)经
/// `DaemonOpts::inbox_staging` 注入覆盖(`{home}/.mtdss`,桥派生),桌面/
/// Android 恒走本默认,行为逐字节不变。
pub(crate) const STAGING_DIR: &str = "inbox-staging";

/// v2-P3 旧收件桥的记录目录名(退役布局,启动清扫目标,见
/// [`sweep_legacy_records`])。
const LEGACY_RECORDS_DIR: &str = "inbox-records";

/// 记录 JSON 的 published 标记字段名(P4a 增设;桌面记录缺席该字段,
/// 读侧按 false 处理)。
const PUBLISHED_FIELD: &str = "published";

/// 私有暂存区默认路径(`{home}/inbox-staging`;`DaemonOpts::inbox_staging`
/// 缺省时的解析面)。
pub(crate) fn staging_dir(home: &Path) -> PathBuf {
    home.join(STAGING_DIR)
}

/// 收件箱暂存记录路径(`<staging>/.mtdss/<sha256(rel)>.json`;staging =
/// 注入或默认的暂存区根)。
fn record_file(staging: &Path, rel: &str) -> PathBuf {
    staging.join(INTAKE_DIR).join(format!("{}.json", record_key(rel)))
}

/// 收件箱目的地:FsDestIo(**暂存区根**为根)薄包装——写/续传/
/// 终件/对账全部委托(`records_dir`/`partial_exists`/`discard_partial`/
/// `prepare_overwrite`/`free_bytes`/`open_writer`/`commit`
/// 零变化),唯三处覆写/改道:
/// - `final_state`:记录门(done+published)→ 0x04 查询;并设
///   **前缀作用域守卫**(Task 20 设防,V3-7 ④ 统一为 dirname 同域式
///   ——根向闭合,见方法注);
/// - `ensure_dir`(V3-3 返工波 4 X6 修复轮):目录行**不经暂存**——
///   广播 `fs.ensure_dir` 让 App 于**公开收件箱**建目录(Android=SAF
///   createDirectory 于发布树;iOS=Documents/MTDSS 下 create_dir_all)。
///   旧实现落暂存区:目录无记录面 ⇒ publish_backlog 永不发布、
///   cleanup_inbox 永不清理 ⇒ 私有区无限累积(评审 Important);
/// - **rel 前缀**(V3-6 Task 20,spec §6-3):子目录 vpath
///   (`/收件箱/子目录`)直发的轮携带归一前缀,全部 rel——暂存终件
///   (`.part`/commit)、overwrite 清障、目录行公开面——经
///   [`InboxDestIo::staged_rel`] **单缝**拼接;final_rel 由 commit 产物
///   (portable_rel)天然携带前缀,发布名/0x04 查询键随之同前缀(发布树
///   落点 = `前缀/rel`)。空前缀逐字节直通(根收件箱既有行为)。
///
/// 每接收轮
/// 一个实例(resident loop 哨兵路由处构造);跨轮断点续传靠记录面。
/// iOS 形态注入 `{home}/.mtdss`,桌面/Android 注入默认派生(state 装配)。
pub(crate) struct InboxDestIo {
    inner: FsDestIo,
    queries: Arc<DestQueries>,
    /// 本轮 rel 前缀("/" 分隔、无首尾斜杠;flow.rs 路由臂经
    /// [`inbox_subpath_route`] 严格归一;空 = 收件箱根,既有行为)。
    rel_prefix: String,
}

impl InboxDestIo {
    pub(crate) fn new(staging: PathBuf, queries: Arc<DestQueries>, rel_prefix: String) -> Self {
        Self {
            inner: FsDestIo::new(staging),
            queries,
            rel_prefix,
        }
    }

    /// **单缝**(Task 20):manifest rel → 暂存/公开面 rel(前置段拼接)。
    /// 全部 rel 消费面统一经此,不在各方法散拼;空前缀直通。前缀已由
    /// 路由臂严格归一(无空段/无 `..`,无首尾 '/'),拼接恒
    /// `前缀 + '/' + rel`。记录键与记录 `rel` 字段仍按 manifest rel
    /// (intake 写,平铺键空间既有口径);`final_rel` 是 commit 产物,
    /// 天然携带前缀,不再二次拼接。
    fn staged_rel(&self, rel: &str) -> String {
        if self.rel_prefix.is_empty() {
            rel.to_string()
        } else {
            format!("{}/{}", self.rel_prefix, rel)
        }
    }
}

impl DestIo for InboxDestIo {
    fn records_dir(&self) -> PathBuf {
        self.inner.records_dir()
    }

    fn final_state(&self, final_rel: &str) -> Option<u64> {
        // 前缀快路径(Task 20 既有语义,零分配面):非空前缀轮的
        // final_rel 不带「本轮前缀 + '/'」即他域落点,无须开卷即可拒——
        // 0x04 绝不为外域键出题(守卫在询问前就地拦截)。空前缀(根轮)
        // 无此快路径:根域嵌套 rel 的 final_rel 合法携带目录段(目录
        // 直发),归属须靠记录面 rel 判 dirname(见下方统一守卫)。
        if !self.rel_prefix.is_empty()
            && !final_rel
                .strip_prefix(&self.rel_prefix)
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return None;
        }
        // 记录门(§6.2 双层的前层):done + published + final_rel 吻合才有
        // 候选 size。按 final_rel 反查记录(收件暂存的冲突改名使
        // final_rel ≠ rel,记录键 = sha256(rel),无从正查——扫目录匹配,
        // unique_target 保证 final_rel 实际唯一)。**记录 rel 随门同出**:
        // 它是守卫同域判定的 dirname 对象(键空间平铺,rel = manifest
        // rel)。读失败/字段不符/未 published 一律 None;**绝不 stat 暂存
        // 路径**(staged-but-unpublished 正是要判死的那类假完成)。
        let (rel, size) = published_gate(&self.records_dir(), final_rel)?;
        // 作用域守卫(V3-7 ④ 统一式,前身为 Task 20 的子前缀单侧守卫):
        // 记录键空间平铺(manifest rel 共键,intake 面不动),他域轮的
        // 记录会在同键位现形——同域判定统一为
        // `dirname(剥「轮前缀/」后的 final_rel) == dirname(rel)`
        // (空前缀退化为 `dirname(final_rel) == dirname(rel)`):
        // - 冲突改名 `名 (n).ext` 不改 dirname,同域恒过(改名件照常
        //   Skip);
        // - 他域落点恒拒——根轮 rel="a.bin" 吃子轮记录
        //   final_rel="子/a.bin" 的 Skip(根向洞,台账 73)、子轮吃错
        //   dirname 的本前缀记录,均在此收口:None → 对账 Full 重收重
        //   发布,记录改写为本域落点。
        let rest = if self.rel_prefix.is_empty() {
            Some(final_rel)
        } else {
            final_rel.strip_prefix(&format!("{}/", self.rel_prefix))
        };
        if !rest.is_some_and(|r| dirname_of(r) == dirname_of(&rel)) {
            return None;
        }
        // 在场层(双层后层,F7):记录门只证明「已发布过」,不证明「现在
        // 还在」——问 App(0x04,MediaStore 真实行)。同步签名下的等待桥
        // 与 BridgeDestIo 旧同款:intake 对账在阻塞线程池调用,oneshot
        // 有界等待经 Handle::block_on 落地;无 runtime 上下文即保守 None。
        let queries = self.queries.clone();
        let key = final_rel.to_string();
        let presence = tokio::runtime::Handle::try_current()
            .ok()
            .and_then(|h| h.block_on(async move { queries.query(&key, size).await }))?;
        (presence.exists && presence.size == size).then_some(size)
    }

    fn partial_exists(&self, rel: &str) -> bool {
        self.inner.partial_exists(&self.staged_rel(rel))
    }

    fn discard_partial(&self, rel: &str) {
        self.inner.discard_partial(&self.staged_rel(rel))
    }

    fn prepare_overwrite(&self, rel: &str) {
        self.inner.prepare_overwrite(&self.staged_rel(rel))
    }

    fn free_bytes(&self) -> u64 {
        self.inner.free_bytes()
    }

    fn open_writer<'a>(
        &'a self,
        entry: &'a FileEntry,
        resume: bool,
    ) -> BoxFuture<'a, anyhow::Result<tokio::fs::File>> {
        // 前缀单缝(Task 20):inner 按 entry.rel_path 派生 .part 路径,
        // 借引用签名('a)使本地克隆须 move 进 future(见下)——记录面
        // (intake 按**原** entry.rel_path 写键)不经过此,manifest rel
        // 键空间不受影响。
        let mut staged_entry = entry.clone();
        staged_entry.rel_path = self.staged_rel(&entry.rel_path);
        Box::pin(async move {
            DestIo::open_writer(&self.inner, &staged_entry, resume).await
        })
    }

    fn commit<'a>(
        &'a self,
        rel: &'a str,
        part: &'a mut tokio::fs::File,
    ) -> BoxFuture<'a, anyhow::Result<mtdss_core::transport::intake::Committed>> {
        let staged = self.staged_rel(rel);
        Box::pin(async move {
            // inner 按 staged rel 定位 .part(unique_target 建前缀父目录、
            // 冲突改名)→ Committed.final_rel = portable_rel 产物,**天然
            // 携带前缀**——记录 final_rel/发布名/0x04 查询键同源,原样
            // 回传不二次拼接。
            self.inner.commit(&staged, part).await
        })
    }

    fn ensure_dir<'a>(
        &'a self,
        rel: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<PathBuf>> {
        // 目录行(V3-3 返工波 4 X6 修复轮):**不经暂存**——`fs.ensure_dir`
        // 让 App 于公开收件箱建目录(SAF createDirectory / FileManager
        // create_dir_all)。目录无 .part/无记录/无冲突改名语义(幂等合并),
        // 暂存+发布管线对其无意义;旧实现落私有暂存区 = 永不发布、永不
        // 清理、无限累积(评审 Important)。失败如实上抛(App 回否/超时/
        // 旧 App 不识该事件)——公开区不可达时目录行无处落,诚实「保存
        // 失败」优于沉默假成功。返回值 = rel 标记(公开区路径归 App 侧,
        // daemon 无绝对路径面;收件报告 paths 消费方只用长度/日志)。
        // Task 20:rel 经前缀单缝——子目录轮的目录行落位 `前缀/rel`
        // (发布树 `子目录/…` 与文件落点同树)。
        let queries = self.queries.clone();
        let rel = self.staged_rel(rel);
        Box::pin(async move {
            queries.ensure_dir(&rel).await.map_err(anyhow::Error::msg)?;
            Ok(PathBuf::from(&rel))
        })
    }
}

// ---------- 子目录 vpath 路由解析(V3-6 Task 20,spec §6-3) ----------
//
// cfg(unix):唯一消费面是 unix 门的收件箱路由(flow.rs,先于
// absolute_form——INBOX_VPATH 带前导 '/',unix 恒过 absolute_form,不前置
// 即被字面路径臂截走,正是实机场 EROFS 秒败的形状)。Windows 无该路由。

/// 子路径解析结果(flow.rs 路由臂消费)。
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InboxSubpath {
    /// 非子路径形态:根 vpath `/收件箱` 自身、哨兵 `inbox`、字节前缀坑
    /// (`/收件箱-x`)、相对/空/集外 vpath——不归本解析管(哨兵/根 vpath
    /// 各有既有臂,其余走既有字面/回退臂,行为逐字节不变)。
    NotSubpath,
    /// 合法子路径 → 归一 rel 前缀("/" 分隔、无首尾斜杠;逐段非空、
    /// 无 `.`/`..`、无 NUL)。
    Prefix(String),
    /// 子路径形态但严格校验不过(尾斜杠/空段/`..` 逃逸/`.`/NUL)→
    /// 路由臂按「非法回退」落默认收件目录,绝不作字面路径落盘。
    Invalid,
}

/// `/收件箱/…` 子路径 vpath → 归一 rel 前缀(纯函数,严格校验):与根
/// vpath 同前置纪律(先于 absolute_form)。段分隔恒 '/'(浏览树 vpath
/// 形态);空段/`.`/`..`/NUL 一律非法不归一放行——发送端浏览树不产这些
/// 形态,见即为异常/伪造,「非法回退」默认收件目录(坏 dir 不拒收,
/// 不放大为传输失败)。
#[cfg(unix)]
pub(crate) fn inbox_subpath_route(target_dir: &str) -> InboxSubpath {
    let Some(rest) = target_dir
        .strip_prefix(crate::roots::INBOX_VPATH)
        .and_then(|r| r.strip_prefix('/'))
    else {
        return InboxSubpath::NotSubpath;
    };
    if rest.is_empty() {
        return InboxSubpath::Invalid; // "/收件箱/"(尾斜杠):空子路径
    }
    if rest
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == ".." || seg.contains('\0'))
    {
        return InboxSubpath::Invalid;
    }
    InboxSubpath::Prefix(rest.to_string())
}

// ---------- 发布协调器的暂存面(jobs.rs 消费) ----------

/// 发布项(协调器载荷):一轮落定后的单个待发布暂存件。
#[derive(Clone, Debug)]
pub(crate) struct PublishItem {
    /// 清单 rel(记录键定位/published 打标用)。
    pub rel: String,
    /// 发布名 = 记录 final_rel(发布名与 0x04 键同源,§6.4;冲突改名
    /// `name (n).ext` 天然携带)。
    pub final_rel: String,
    /// 暂存终件绝对路径(fs.publish 的 staging_path;发布 ok 后删除)。
    pub path: PathBuf,
    /// 字节数(fs.publish 的 size,记录面读出)。
    pub size: u64,
}

/// 轮落定路径 → 待发布集:扫暂存记录目录,`final_rel` 命中落定集且
/// **done 未 published** 的记录入集。守恒方向:读失败/畸形/已 published
/// 一律静默跳过(宁可少发布,不误删他人素材);目录缺席 = 空集(退化
/// 面由调用方沿旧收口)。阻塞 fs 面(协调器侧 spawn_blocking 调用)。
pub(crate) fn publish_backlog(staging: &Path, landed: &[PathBuf]) -> Vec<PublishItem> {
    // 落定路径 → 可移植 final_rel(剥暂存前缀 + 平台分隔符归一 '/')
    let want: std::collections::HashSet<String> = landed
        .iter()
        .filter_map(|p| {
            p.strip_prefix(staging)
                .ok()
                .map(|r| r.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"))
        })
        .collect();
    if want.is_empty() {
        return Vec::new();
    }
    let records = staging.join(INTAKE_DIR);
    let mut out: Vec<PublishItem> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in std::fs::read_dir(&records).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") || name.ends_with(".json.tmp") {
            continue; // 记录 tmp/无关件
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue; // 读失败:宁少发布不误判
        };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue; // 畸形记录:同上
        };
        let Some(final_rel) = v["final_rel"].as_str() else {
            continue; // 未完成(final_rel null)或畸形
        };
        if !want.contains(final_rel) || !seen.insert(final_rel.to_string()) {
            continue; // 非本轮落定件 / final_rel 重复(取首见)
        }
        if v["done"].as_bool() != Some(true) || v[PUBLISHED_FIELD].as_bool() == Some(true) {
            continue; // 未完成 / 已发布(幂等重入防御)
        }
        let (Some(rel), Some(size)) = (v["rel"].as_str(), v["size"].as_u64()) else {
            continue; // 身份/尺寸面不完整
        };
        out.push(PublishItem {
            rel: rel.to_string(),
            final_rel: final_rel.to_string(),
            path: staging.join(final_rel.replace('/', std::path::MAIN_SEPARATOR_STR)),
            size,
        });
    }
    out
}

/// r70s #2:全量未发布积压(暂存对账面,无落定集过滤)——扫暂存记录,
/// **done 未 published 且记录龄 ≥ [min_age]** 的全部入集。龄以记录文件
/// mtime 计(≈ done 落定时刻):避开与在途发布协调器的同件竞速(正常
/// 协调器秒级落定;超龄未发布 = 协调器已亡/事件丢失,归对账)。守恒方向
/// 与 [publish_backlog] 同:读失败/畸形/已发布静默跳过。阻塞 fs 面。
pub(crate) fn unpublished_backlog(staging: &Path, min_age: Duration) -> Vec<PublishItem> {
    let records = staging.join(INTAKE_DIR);
    let cutoff = std::time::SystemTime::now()
        .checked_sub(min_age)
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    let mut out: Vec<PublishItem> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in std::fs::read_dir(&records).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") || name.ends_with(".json.tmp") {
            continue;
        }
        // 龄门:记录 mtime 未超龄 = 疑似在途协调器所有,不对账
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        if modified >= cutoff {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else { continue };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else { continue };
        let Some(final_rel) = v["final_rel"].as_str() else { continue };
        if !seen.insert(final_rel.to_string()) {
            continue;
        }
        if v["done"].as_bool() != Some(true) || v[PUBLISHED_FIELD].as_bool() == Some(true) {
            continue;
        }
        let (Some(rel), Some(size)) = (v["rel"].as_str(), v["size"].as_u64()) else {
            continue;
        };
        out.push(PublishItem {
            rel: rel.to_string(),
            final_rel: final_rel.to_string(),
            path: staging.join(final_rel.replace('/', std::path::MAIN_SEPARATOR_STR)),
            size,
        });
    }
    out
}

/// 发布成功的本地收尾(协调器逐件调用,阻塞 fs 面):**先删暂存终件,
/// 后记录打 published**(顺序钉死,§6.2——两步间崩溃最坏走重收重发布,
/// App 侧撞名由发布面 policy 收口;反序则崩溃留下「记录已 published 而
/// 暂存件泄明文」的 F4 同款孤儿)。打标为 tmp+rename 原子写。尽力而为,
/// 失败仅留痕(App 的 ok 应答是发布事实的终审)。
pub(crate) fn settle_published(staging: &Path, item: &PublishItem) {
    if let Err(e) = std::fs::remove_file(&item.path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(%e, path = %item.path.display(), "删除暂存终件失败(尽力而为)");
        }
    }
    if !mark_record_published(staging, &item.rel) {
        tracing::warn!(
            rel = %item.rel,
            "记录 published 打标失败(重发将对账重收,不损数据)"
        );
    }
}

/// 记录打 published:读改写 + tmp+rename 原子替换(字段面与 intake
/// FileRecord 一致,published 为增设字段)。false = 记录缺席/畸形/写失败。
fn mark_record_published(staging: &Path, rel: &str) -> bool {
    let path = record_file(staging, rel);
    let Ok(bytes) = std::fs::read(&path) else {
        return false;
    };
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    v[PUBLISHED_FIELD] = serde_json::Value::Bool(true);
    let tmp = path.with_extension("json.tmp");
    let write = serde_json::to_vec(&v)
        .map_err(|e| e.to_string())
        .and_then(|b| std::fs::write(&tmp, b).map_err(|e| e.to_string()));
    if let Err(e) = write {
        tracing::warn!(%e, path = %tmp.display(), "published 打标 tmp 写失败");
        return false;
    }
    match std::fs::rename(&tmp, &path) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(%e, path = %path.display(), "published 打标 rename 失败");
            false
        }
    }
}

/// 记录门查询:final_rel → 已发布记录的 (记录 rel, 候选 size)(扫目录
/// 匹配 final_rel && done && published;首见即返)。None = 无门(未完成/
/// 未发布/缺席/畸形)。rel 随门同出:作用域守卫的同域判定以它为
/// dirname 对象(V3-7 ④——键空间平铺,同键位可能现形他域记录)。
fn published_gate(records_dir: &Path, final_rel: &str) -> Option<(String, u64)> {
    for entry in std::fs::read_dir(records_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".json") || name.ends_with(".json.tmp") {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if v["final_rel"].as_str() != Some(final_rel) {
            continue;
        }
        if v["done"].as_bool() != Some(true) || v[PUBLISHED_FIELD].as_bool() != Some(true) {
            continue; // 门未过:不问 App,更不 stat 暂存
        }
        if let (Some(rel), Some(size)) = (v["rel"].as_str(), v["size"].as_u64()) {
            return Some((rel.to_string(), size));
        }
    }
    None
}

/// rel 的 dirname('/' 分隔;无 '/' 即根域空 dirname)。作用域守卫的
/// 同域判定口径(V3-7 ④)。
fn dirname_of(rel: &str) -> &str {
    match rel.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => "",
    }
}

/// 重发分区(P4a T2,spec §6.3 裁定 3;`Jobs::reinitiate` 的收件箱
/// download 臂消费):rec.rels 逐项分类,返回 `(staged, missing)`——
/// - 记录 **done 且未 published 且暂存终件在场** → **staged**(republish
///   素材:纯本地重发布,免登录/免对端;size 取终件实 stat——发布协议
///   的 size 必须与素材吻合,记录面尺寸仅供参考);
/// - 记录 **done 且已 published** → **无动作面**(不进任何集:App 侧
///   正身已在场;若用户事后删除,网络相里源端重推的同名件会经 0x04 在场
///   查询答「不在场」→ 引擎重收,发布锚不被分区蒙蔽);
/// - 其余(**无记录 / 未完成(done≠true)/ 终件缺失**)→ **missing**
///   (走网络分支重收;终件缺失按缺失处理是自愈面——发布素材不在场,
///   重收是唯一出路,且无终件在场即无 unique_target 撞名 "(1)" 面)。
///
/// 分区的不变量(评审验收 #1/#2 的根):staged 件**永不进接收集**——
/// 重发的网络相只对 missing 集发起,staged 件在发布落定(记录打
/// published)后由既有 final_state 记录门 + 0x04 在场查询天然 Skip,
/// 引擎 Full 截断与 unique_target 改名 "(1)" 均无从触及。阻塞 fs 面
/// (reinitiate 侧 spawn_blocking 调用)。
pub(crate) fn republish_partition(
    staging: &Path,
    rels: &[String],
) -> (Vec<PublishItem>, Vec<String>) {
    let mut staged = Vec::new();
    let mut missing = Vec::new();
    for rel in rels {
        let Some(v) = read_record(staging, rel) else {
            missing.push(rel.clone()); // 无记录:网络重收
            continue;
        };
        if v["done"].as_bool() != Some(true) {
            missing.push(rel.clone()); // 未完成(传输中断面):.part 续传归网络相
            continue;
        }
        if v["published"].as_bool() == Some(true) {
            continue; // 已发布:无动作面(0x04 在场查询的领地)
        }
        let Some(final_rel) = v["final_rel"].as_str() else {
            missing.push(rel.clone()); // done 无 final_rel(畸形记录):按缺失自愈
            continue;
        };
        let path = staging.join(final_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        // 终件在场性以实 stat 为准(记录说有不算——素材真不在场即无从发布)
        let Ok(meta) = std::fs::metadata(&path) else {
            missing.push(rel.clone());
            continue;
        };
        staged.push(PublishItem {
            rel: rel.clone(),
            final_rel: final_rel.to_string(),
            path,
            size: meta.len(),
        });
    }
    (staged, missing)
}

/// 收件箱清除的本地残留回收(`transfer.clear`,jobs.rs 消费;阻塞 fs
/// 面):记录与 `.part` 经 `cleanup_rels` 的身份终审语义(暂存区就是
/// FsDestIo 布局,经 [`InboxDestIo`] 定位);前缀轮中断的带前缀
/// `.part` 由 `.part` 后缀清扫兜底([`sweep_part_residue`],V3-7 ④);
/// 已落定(done)记录的暂存**终件**按记录 final_rel 一并回收——旧桥
/// provider 侧无此面,P4a 起暂存在本地(不回收即孤儿)。返回完成清理
/// 的 rel 数(cleanup_rels 口径)。
pub(crate) fn cleanup_inbox(staging: &Path, rels: &[String], queries: &Arc<DestQueries>) -> u32 {
    // 先记终件面(cleanup_rels 会删记录,读面在删前)
    let mut finals: Vec<PathBuf> = Vec::new();
    for rel in rels {
        let Some(v) = read_record(staging, rel) else {
            continue;
        };
        if v["done"].as_bool() == Some(true) {
            if let Some(fr) = v["final_rel"].as_str() {
                finals.push(staging.join(fr.replace('/', std::path::MAIN_SEPARATOR_STR)));
            }
        }
    }
    // 清除面的 dest 空前缀(Task 20):rels 是 manifest rel(记录键空间
    // 平铺),空前缀 = 既有直通——清除不属任何前缀轮,只按 manifest rel
    // 定位记录面。前缀轮的 `.part` 键带前缀(open_writer 经 staged_rel,
    // 跨前缀隔离),平铺清除面(cleanup_rels → discard_partial)够不着
    // ——V3-7 ④ 起由下方 `.part` 后缀清扫收口(边界已闭合);根向对账
    // 吃他域记录 Skip 的洞同波闭合(final_state 统一 dirname 守卫)。
    let dest = InboxDestIo::new(staging.to_path_buf(), queries.clone(), String::new());
    let cleaned = cleanup_rels(&dest, rels);
    sweep_part_residue(staging, rels);
    for p in finals {
        let _ = std::fs::remove_file(p); // 尽力而为:记录已删,残留件下次清除幂等跳过
    }
    cleaned
}

/// `.part` 残留后缀清扫(V3-7 ④):前缀轮中断的 `.part` 键带前缀
/// (`前缀/rel.part`,前缀可嵌套 `子/孙`),平铺 rel 的清除面够不着
/// ——递归扫暂存树,删**路径恰以 `sep + rel + ".part"` 结尾**的文件
/// (精确后缀:rel 含自身内部目录段,`子/other.bin.part` 不匹配
/// rel="rel.bin" 的清扫,他人 rel 的 part 只被其自身 rel 的规则命中)。
/// `.part` 单体是惰性垃圾:记录面身份终审已由 cleanup_rels 完成(键位
/// 命中不算数,记录 rel 字段才是删与不删的终审),记录面结构性不可达
/// (`.json`/`.json.tmp` 名不匹配 `.part` 后缀)。但 rel 本身以
/// `.part` 结尾的收件终件(如 rel="x/a.part")可被他 rel(如
/// rel="a")的清扫后缀命中——暴露面仅 staged-未发布 终件,后果属既
/// 裁定的 C1 同名域盲区类(republish→missing→网络 Full 自愈,hash
/// 门护完整性),记录与已发布件不受扰。阻塞 fs 面(cleanup_inbox
/// 同步面,调用方 spawn_blocking——jobs.rs transfer.clear 臂既有)。
/// 显式栈深走(不递归),尽力而为:读/删失败静默,下次清除幂等重扫。
fn sweep_part_residue(staging: &Path, rels: &[String]) {
    if rels.is_empty() {
        return;
    }
    let suffixes: Vec<String> = rels
        .iter()
        .map(|rel| {
            format!(
                "{}{}.part",
                std::path::MAIN_SEPARATOR_STR,
                rel.replace('/', std::path::MAIN_SEPARATOR_STR)
            )
        })
        .collect();
    let mut stack = vec![staging.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue; // 读失败:尽力而为,下次清除幂等重扫
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let s = path.to_string_lossy();
            if suffixes.iter().any(|sfx| s.ends_with(sfx.as_str())) {
                let _ = std::fs::remove_file(&path); // 尽力而为
            }
        }
    }
}

/// 读一条暂存记录(JSON);缺席/畸形 → None。
fn read_record(staging: &Path, rel: &str) -> Option<serde_json::Value> {
    let raw = std::fs::read_to_string(record_file(staging, rel)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// v2-P3 旧收件桥记录布局的启动清扫(`{home}/inbox-records`,Daemon::
/// start 调用):直发未上架无存量用户,残留只在测试机——**不做迁移**
/// (spec §2 非目标),装新版自然清。尽力而为:失败仅留痕不拦启动。
pub(crate) fn sweep_legacy_records(home: &Path) {
    let legacy = home.join(LEGACY_RECORDS_DIR);
    if !legacy.exists() {
        return;
    }
    match std::fs::remove_dir_all(&legacy) {
        Ok(()) => tracing::info!(dir = %legacy.display(), "已清扫 v2-P3 旧收件桥记录布局(无迁移,spec §2 非目标)"),
        Err(e) => tracing::warn!(%e, dir = %legacy.display(), "旧收件桥记录布局清扫失败(忽略,不拦启动)"),
    }
}

// ---------- 单元测试(host 双平台:全部本地 fs + 无 fd 的查询面) ----------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{DestQueries, EV_PUBLISH};
    use mtdss_ipc::EventFrame;
    use std::sync::Mutex;

    /// 测试装配:真实 DestQueries + 测试自持的事件接收端(broadcast 驱动
    /// 0x04 应答;不触 fdpass)。
    fn queries() -> (Arc<DestQueries>, tokio::sync::broadcast::Receiver<EventFrame>) {
        let (events, rx) = tokio::sync::broadcast::channel(16);
        (Arc::new(DestQueries::new(events)), rx)
    }

    fn dest(home: &Path) -> InboxDestIo {
        let (q, _rx) = queries();
        InboxDestIo::new(staging_dir(home), q, String::new())
    }

    /// 落一份暂存记录(字段面与 intake FileRecord 一致;published 可选)。
    fn put_record(home: &Path, rel: &str, final_rel: Option<&str>, published: bool) {
        let dir = staging_dir(home).join(INTAKE_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let v = serde_json::json!({
            "rel": rel,
            "size": 42,
            "sha256": format!("{:064}", 0),
            "chunk_count": 1,
            "bitmap": "01",
            "done": final_rel.is_some(),
            "final_rel": final_rel,
            "published": published,
        });
        std::fs::write(record_file(&staging_dir(home), rel), serde_json::to_vec(&v).unwrap())
            .unwrap();
    }

    /// 布局锚:暂存区 = {home}/inbox-staging,记录 = 其下 .mtdss
    /// (FsDestIo 同款,桌面键空间隔离)。
    #[test]
    fn staging_layout_is_home_scoped() {
        let home = tempfile::tempdir().unwrap();
        let d = dest(home.path());
        assert_eq!(staging_dir(home.path()), home.path().join("inbox-staging"));
        assert_eq!(d.records_dir(), home.path().join("inbox-staging").join(".mtdss"));
    }

    /// final_state 记录门(§6.2,评审焦点 1 的本体):done+published → 0x04
    /// 在场查询收口(在场且 size 吻合 → Some;不在场 → None);**done 未
    /// published → None(不问,更不 stat 暂存——暂存终件就是在场也绝不
    /// Skip)**;final_rel 不符/记录缺席 → None。
    #[tokio::test]
    async fn final_state_gates_on_published_record_then_queries_presence() {
        let home = tempfile::tempdir().unwrap();
        let (q, evs) = queries();
        let d = InboxDestIo::new(staging_dir(home.path()), q.clone(), String::new());
        put_record(home.path(), "docs/a.bin", Some("docs/a.bin"), true); // 门过
        put_record(home.path(), "docs/staged.bin", Some("docs/staged.bin"), false); // staged 未发布
        put_record(home.path(), "docs/del.bin", Some("docs/del.bin"), true); // 门过,App 答已删
        put_record(home.path(), "docs/b.bin", Some("docs/改名.bin"), true); // final_rel 不符该键
        // 「守卫」本体:staged 未发布件在暂存区**真实在场**——记录门未过,
        // 不得因其在场而 Some(绝不 stat 暂存路径)
        std::fs::create_dir_all(staging_dir(home.path()).join("docs")).unwrap();
        std::fs::write(staging_dir(home.path()).join("docs/staged.bin"), b"staged").unwrap();
        // 伪 App:fs.query_dest 到达即应答(docs/a.bin 与 docs/改名.bin
        // 在场;docs/del.bin 已删)
        let answerer = tokio::spawn(async move {
            let mut evs = evs;
            while let Ok(ev) = evs.recv().await {
                if ev.method != "fs.query_dest" {
                    continue;
                }
                let id = ev.params["request_id"].as_u64().unwrap();
                let rel = ev.params["rel"].as_str().unwrap().to_string();
                let size = ev.params["size"].as_u64().unwrap();
                let present = matches!(rel.as_str(), "docs/a.bin" | "docs/改名.bin");
                assert!(
                    q.answer(id, present, if present { size } else { 0 }),
                    "在场查询应答必须被受理: {rel}"
                );
            }
        });
        // 生产调用面:对账在阻塞线程池上调 final_state(同步签名)。
        let got = tokio::task::spawn_blocking(move || {
            (
                d.final_state("docs/a.bin"),
                d.final_state("docs/staged.bin"),
                d.final_state("docs/del.bin"),
                d.final_state("docs/改名.bin"),
                d.final_state("docs/missing.bin"),
            )
        })
        .await
        .unwrap();
        answerer.abort();
        assert_eq!(got.0, Some(42), "门过 + 在场 + size 吻合 → Some");
        assert_eq!(
            got.1, None,
            "staged 未发布:暂存件在场也必须 None(绝不 stat 暂存)"
        );
        assert_eq!(got.2, None, "门过但 App 答已删(F7)→ None");
        assert_eq!(got.3, Some(42), "final_rel 命中他键记录(冲突改名反查)→ Some");
        assert_eq!(got.4, None, "记录缺席 → None");
    }

    /// publish_backlog:done 未 published + final_rel 命中落定集 → 入集;
    /// published/未完成/非本轮落定件跳过;settle_published 后终件删除 +
    /// 记录打标(再扫为空)。
    #[test]
    fn backlog_and_settle_roundtrip() {
        let home = tempfile::tempdir().unwrap();
        put_record(home.path(), "a.bin", Some("a.bin"), false);
        put_record(home.path(), "b.bin", Some("b (1).bin"), false); // 冲突改名携带
        put_record(home.path(), "pub.bin", Some("pub.bin"), true); // 已发布
        put_record(home.path(), "part.bin", None, false); // 未完成
        let staging = staging_dir(home.path());
        for (f, c) in [("a.bin", b"a"), ("b (1).bin", b"b"), ("pub.bin", b"p")] {
            std::fs::write(staging.join(f), c).unwrap();
        }
        let landed = vec![staging.join("a.bin"), staging.join("b (1).bin")];
        let items = publish_backlog(&staging, &landed);
        let mut rels: Vec<&str> = items.iter().map(|i| i.rel.as_str()).collect();
        rels.sort();
        assert_eq!(rels, vec!["a.bin", "b.bin"], "恰两件待发布: {items:?}");
        let a = items.iter().find(|i| i.rel == "a.bin").unwrap();
        assert_eq!(a.final_rel, "a.bin");
        assert_eq!(a.path, staging.join("a.bin"));
        assert_eq!(a.size, 42);
        // settle:终件删除 + 记录打 published
        for it in &items {
            settle_published(&staging, it);
        }
        assert!(!staging.join("a.bin").exists(), "发布后终件删除");
        assert!(!staging.join("b (1).bin").exists(), "发布后终件删除(改名件)");
        for rel in ["a.bin", "b.bin"] {
            let v = read_record(&staging, rel).unwrap();
            assert_eq!(v["published"].as_bool(), Some(true), "{rel} 打标");
            assert_eq!(v["done"].as_bool(), Some(true), "{rel} 记录保留");
        }
        // 幂等重扫:已发布不入集
        assert!(
            publish_backlog(&staging, &landed).is_empty(),
            "published 后重扫为空"
        );
    }

    /// cleanup_inbox:身份吻合的记录 + `.part` + done 终件三件全回收;
    /// 未请求 rel 的素材不动。
    #[test]
    fn cleanup_inbox_removes_record_part_and_final() {
        use mtdss_core::transport::intake::{part_path, record_path};
        let home = tempfile::tempdir().unwrap();
        let staging = staging_dir(home.path());
        let rel = "docs/a.bin";
        put_record(home.path(), rel, Some("docs/a.bin"), false);
        std::fs::write(part_path(&staging, rel), b"part").unwrap();
        std::fs::create_dir_all(staging.join("docs")).unwrap();
        std::fs::write(staging.join("docs").join("a.bin"), b"final").unwrap();
        // 旁人素材:不被请求
        put_record(home.path(), "other.bin", Some("other.bin"), false);
        std::fs::write(staging.join("other.bin"), b"o").unwrap();

        let (q, _rx) = queries();
        let cleaned = cleanup_inbox(&staging, &[rel.to_string()], &q);
        assert_eq!(cleaned, 1, "恰一条记录被清");
        assert!(!record_path(&staging, rel).exists(), "记录删除");
        assert!(!part_path(&staging, rel).exists(), ".part 删除");
        assert!(!staging.join("docs").join("a.bin").exists(), "done 终件回收");
        assert!(staging.join("other.bin").exists(), "未请求素材不动");
        assert!(
            record_path(&staging, "other.bin").exists(),
            "未请求记录不动"
        );
    }

    /// `.part` 后缀清扫(V3-7 ④,键空间对的清扫盲区闭合):前缀轮中断
    /// 的 `.part` 键带前缀(`子/rel.bin.part`,嵌套前缀 `子/孙` 同理),
    /// 平铺 rel 的清除面(cleanup_rels → discard_partial)够不着——清扫
    /// 按精确后缀 `sep + rel + ".part"` 递归删之;旁人 rel 的 part
    /// (`子/other.bin.part`)不被 rel="rel.bin" 的清扫误删(后缀含完整
    /// rel);字符级边界:文件名仅含真前缀杂字符的 `xrel.bin.part`
    /// (ba.part 类——rel 名前的杂字符非段界)不得命中;平铺
    /// `rel.bin.part` 照旧由既有 discard_partial 删除(清扫对它幂等补刀)。
    #[test]
    fn cleanup_inbox_sweeps_prefixed_part_residue() {
        let home = tempfile::tempdir().unwrap();
        let staging = staging_dir(home.path());
        let rel = "rel.bin";
        put_record(home.path(), rel, None, false); // 中断面:未完成记录(身份终审照常走)
        std::fs::create_dir_all(staging.join("子").join("孙")).unwrap();
        std::fs::write(staging.join("子").join("rel.bin.part"), b"p").unwrap();
        std::fs::write(staging.join("子").join("孙").join("rel.bin.part"), b"p").unwrap();
        std::fs::write(staging.join("rel.bin.part"), b"f").unwrap(); // 平铺 .part:既有面
        std::fs::write(staging.join("子").join("other.bin.part"), b"o").unwrap(); // 旁人 rel 的 .part
        std::fs::write(staging.join("xrel.bin.part"), b"x").unwrap(); // 字符级边界:杂字符紧贴 rel 名

        let (q, _rx) = queries();
        let cleaned = cleanup_inbox(&staging, &[rel.to_string()], &q);
        assert_eq!(cleaned, 1, "记录面照常清");
        assert!(
            !staging.join("子").join("rel.bin.part").exists(),
            "前缀轮残留 .part 须被清扫"
        );
        assert!(
            !staging.join("子").join("孙").join("rel.bin.part").exists(),
            "嵌套前缀轮残留 .part 须被清扫(递归)"
        );
        assert!(
            staging.join("子").join("other.bin.part").exists(),
            "旁人 rel 的 .part 不得误删(后缀含完整 rel)"
        );
        assert!(
            staging.join("xrel.bin.part").exists(),
            "字符级边界:xrel.bin.part 不得命中(杂字符非 <sep> 段界,文件名前缀不匹配)"
        );
        assert!(
            !staging.join("rel.bin.part").exists(),
            "平铺 .part 照旧删除(discard_partial 既有面)"
        );
    }

    /// 重发分区(P4a T2,spec §6.3):done 未发布且终件在场 → staged(size
    /// 取终件实 stat);已发布 → 无动作面(不进任何集);无记录/未完成/
    /// 终件缺失 → missing。三类完备、互斥——staged 件永不进网络接收集。
    #[test]
    fn republish_partition_categories() {
        let home = tempfile::tempdir().unwrap();
        let staging = staging_dir(home.path());
        // staged:done 未发布 + 终件在场(内容 7 字节,记录面 size 42 故意
        // 不符——分区的 size 必须以实 stat 为准)
        put_record(home.path(), "a.bin", Some("a.bin"), false);
        std::fs::write(staging.join("a.bin"), b"staged!").unwrap();
        // 已发布:无动作面
        put_record(home.path(), "pub.bin", Some("pub.bin"), true);
        // 未完成:missing(.part 续传归网络相)
        put_record(home.path(), "half.bin", None, false);
        // done 未发布但终件缺失:missing(自愈重收,且无 "(1)" 撞名面)
        put_record(home.path(), "orphan.bin", Some("orphan.bin"), false);
        // 无记录:missing(gone.bin 不落任何记录)

        let rels: Vec<String> = ["a.bin", "pub.bin", "half.bin", "orphan.bin", "gone.bin"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (staged, missing) = republish_partition(&staging, &rels);
        assert_eq!(staged.len(), 1, "恰一件 staged: {staged:?}");
        assert_eq!(staged[0].rel, "a.bin");
        assert_eq!(staged[0].final_rel, "a.bin");
        assert_eq!(staged[0].path, staging.join("a.bin"));
        assert_eq!(
            staged[0].size, 7,
            "size 取终件实 stat(非记录面 42): {staged:?}"
        );
        let mut miss: Vec<&str> = missing.iter().map(|s| s.as_str()).collect();
        miss.sort();
        assert_eq!(
            miss,
            vec!["gone.bin", "half.bin", "orphan.bin"],
            "missing = 无记录/未完成/终件缺失;已发布不进任何集"
        );
    }

    /// 启动清扫:v2-P3 旧 inbox-records 布局连根删除;缺席时为 no-op。
    #[test]
    fn sweep_legacy_records_removes_old_layout() {
        let home = tempfile::tempdir().unwrap();
        let legacy = home.path().join("inbox-records");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("junk.json"), b"{}").unwrap();
        sweep_legacy_records(home.path());
        assert!(!legacy.exists(), "旧布局必须被清扫");
        sweep_legacy_records(home.path()); // 幂等:缺席 no-op 不 panic
    }

    /// DestQueries 统一面(host 直驱,不触 fdpass):0x04 与 0x05 共用同
    /// 一 id 计数器(§6.5——交替应答 id 连续单调,无两套空间);发布应答
    /// ok:false 的 error 文案透传。超时/无应答面由 e2e(注入 1500ms)覆盖。
    #[tokio::test]
    async fn dest_queries_shared_counter_and_publish_faces() {
        let (q, mut evs) = queries();
        let seen: Arc<Mutex<Vec<(u64, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let qq = q.clone();
        let answerer = tokio::spawn(async move {
            let mut n = 0u64;
            while let Ok(ev) = evs.recv().await {
                let id = ev.params["request_id"].as_u64().unwrap();
                log.lock().unwrap().push((id, ev.method.clone()));
                match ev.method.as_str() {
                    "fs.query_dest" => {
                        assert!(qq.answer(id, true, 42), "0x04 应答受理");
                    }
                    EV_PUBLISH => {
                        n += 1;
                        let ok = n == 1;
                        assert!(
                            qq.answer_publish(id, ok, if ok { None } else { Some("注入失败") }),
                            "0x05 应答受理"
                        );
                    }
                    _ => {}
                }
            }
        });
        // 混发 0x04/0x05:id 必须来自同一单调面(全序无重号)
        let presence = q.query("a.bin", 42).await.expect("查询在场");
        assert!(presence.exists && presence.size == 42);
        let ok_path = std::path::PathBuf::from("/tmp/x");
        assert!(
            q.publish("a.bin", &ok_path, 42).await.is_ok(),
            "首次发布 ok"
        );
        let err = q.publish("b.bin", &ok_path, 42).await.unwrap_err();
        assert!(
            err.contains("App 发布失败") && err.contains("注入失败"),
            "失败文案透传: {err}"
        );
        let ids: Vec<u64> = seen.lock().unwrap().iter().map(|(i, _)| *i).collect();
        assert_eq!(ids, vec![0, 1, 2], "统一 id 计数器:交替请求全序单调");
        answerer.abort();
    }

    // ---------- 目录行公开区建目录(V3-3 返工波 4 X6 修复轮) ----------

    /// ensure_dir 测试装配:独立 broadcast 通道(调用方持有接收端作伪 App
    /// 事件源)+ 注入的小超时(先设 env 再构造——DestQueries::new 读注入)。
    fn ensure_dir_fixture() -> (
        Arc<DestQueries>,
        tokio::sync::broadcast::Receiver<EventFrame>,
        InboxDestIo,
        tempfile::TempDir,
    ) {
        std::env::set_var("MTDSS_TEST_ENSURE_DIR_TIMEOUT_MS", "500");
        let home = tempfile::tempdir().unwrap();
        let (events, evs) = tokio::sync::broadcast::channel(16);
        let q = Arc::new(DestQueries::new(events));
        let d = InboxDestIo::new(staging_dir(home.path()), q.clone(), String::new());
        (q, evs, d, home)
    }

    /// 目录行落**公开区**而非暂存(X6 修复轮本体):ensure_dir 广播
    /// `fs.ensure_dir`(rel 原样透传,尾 '/' 保留)→ App 回 ok → Ok;
    /// **暂存区零残留**(旧实现落私有暂存区 = 永不发布、永不清理、无限
    /// 累积,评审 Important)。公开区路径面归 App(SAF 发布树/Documents),
    /// daemon 无绝对路径——断言落在请求面(伪 App stub 即发布树概念)。
    #[tokio::test]
    async fn ensure_dir_requests_public_tree_not_staging() {
        let (q, mut evs, d, home) = ensure_dir_fixture();
        // 伪 App(SAF stub):fs.ensure_dir 到达即按 0x05 口径回 ok
        let answerer = tokio::spawn(async move {
            while let Ok(ev) = evs.recv().await {
                if ev.method != "fs.ensure_dir" {
                    continue;
                }
                let id = ev.params["request_id"].as_u64().unwrap();
                let rel = ev.params["rel"].as_str().unwrap();
                assert_eq!(rel, "空巢/", "目录行 rel 原样透传");
                assert!(q.answer_publish(id, true, None), "应答受理");
            }
        });
        let got = d.ensure_dir("空巢/").await;
        answerer.abort();
        assert!(got.is_ok(), "App ok → Ok: {got:?}");
        // 暂存区零残留:私有区不收目录(目录名与 .mtdss 键空间都不出现)
        let staging = staging_dir(home.path());
        let residue = staging.exists()
            && std::fs::read_dir(&staging)
                .unwrap()
                .filter_map(|e| e.ok())
                .any(|e| e.file_name().to_string_lossy() != INTAKE_DIR);
        assert!(!residue, "暂存区不得出现目录行任何落位: {staging:?}");
    }

    /// App 回否(同名文件占位等极端冲突)→ Err 词面透传(0x05 ok:false
    /// 的 error 词面原样到达引擎「保存失败」收口);暂存区同样零落位。
    #[tokio::test]
    async fn ensure_dir_app_reject_surfaces_error() {
        let (q, mut evs, d, home) = ensure_dir_fixture();
        let answerer = tokio::spawn(async move {
            while let Ok(ev) = evs.recv().await {
                if ev.method != "fs.ensure_dir" {
                    continue;
                }
                let id = ev.params["request_id"].as_u64().unwrap();
                assert!(
                    q.answer_publish(id, false, Some("同名文件占用")),
                    "应答受理"
                );
            }
        });
        let err = d.ensure_dir("占/").await.unwrap_err().to_string();
        answerer.abort();
        assert!(
            err.contains("App 发布失败") && err.contains("同名文件占用"),
            "失败词面透传: {err}"
        );
        assert!(
            !staging_dir(home.path()).join("占").exists(),
            "失败面暂存区零落位"
        );
    }

    /// 无应答(超时)→ 诚实失败:公开区不可达时目录行无处落,沉默假成功
    /// 即评审 Important 的「暂存无限累积」变体;词面点名超时(旧 App 不识
    /// fs.ensure_dir 的兼容面 = 明确「保存失败」,不退化旧暂存行为)。
    #[tokio::test]
    async fn ensure_dir_no_answer_fails_honestly() {
        std::env::set_var("MTDSS_TEST_ENSURE_DIR_TIMEOUT_MS", "150");
        let home = tempfile::tempdir().unwrap();
        let (events, _evs) = tokio::sync::broadcast::channel(16);
        let d = InboxDestIo::new(
            staging_dir(home.path()),
            Arc::new(DestQueries::new(events)),
            String::new(),
        );
        let err = d.ensure_dir("空/").await.unwrap_err().to_string();
        assert!(err.contains("超时"), "无应答 = 诚实失败: {err}");
    }

    // ---------- 子目录 vpath 直发(V3-6 Task 20,spec §6-3) ----------

    /// 单缝拼接锚:空前缀逐字节直通(根收件箱既有行为);非空前缀
    /// `前缀/rel`(嵌套 rel 叠加成 `前缀/内/深`)。
    #[test]
    fn staged_rel_prefix_seam() {
        let home = tempfile::tempdir().unwrap();
        let (q, _rx) = queries();
        let root = InboxDestIo::new(staging_dir(home.path()), q.clone(), String::new());
        assert_eq!(root.staged_rel("a.txt"), "a.txt", "空前缀直通");
        let sub = InboxDestIo::new(staging_dir(home.path()), q, "子/孙".into());
        assert_eq!(sub.staged_rel("a.txt"), "子/孙/a.txt");
        assert_eq!(sub.staged_rel("内/深.bin"), "子/孙/内/深.bin");
    }

    /// 前缀作用域守卫:子前缀轮的 final_state 只认带本前缀的 final_rel
    /// ——根域旧记录(同名 rel 平铺键位)不判 Skip,同名件重发子目录照常
    /// 落位;本域记录照常 Skip 锚(0x04 收口不变)。
    #[tokio::test]
    async fn final_state_scope_guard_rejects_other_prefix_finals() {
        let home = tempfile::tempdir().unwrap();
        let (q, evs) = queries();
        let d = InboxDestIo::new(staging_dir(home.path()), q.clone(), "子目录".into());
        put_record(home.path(), "a.bin", Some("a.bin"), true); // 根域 published 记录
        put_record(home.path(), "b.bin", Some("子目录/b.bin"), true); // 本域记录
        // 伪 App:fs.query_dest 一律答在场(守卫必须在询问前就地拦截)
        let answerer = tokio::spawn(async move {
            let mut evs = evs;
            while let Ok(ev) = evs.recv().await {
                if ev.method != "fs.query_dest" {
                    continue;
                }
                let id = ev.params["request_id"].as_u64().unwrap();
                let size = ev.params["size"].as_u64().unwrap();
                assert!(q.answer(id, true, size), "在场查询应答必须被受理");
            }
        });
        let got = tokio::task::spawn_blocking(move || {
            (d.final_state("a.bin"), d.final_state("子目录/b.bin"))
        })
        .await
        .unwrap();
        answerer.abort();
        assert_eq!(
            got.0, None,
            "他域 final_rel 不判 Skip(作用域守卫,对账走 Full 重收)"
        );
        assert_eq!(got.1, Some(42), "本域 final_rel 正常 Skip 锚");
    }

    /// 根向守卫(V3-7 ④,键空间对的根向闭合;前身 Task 20 守卫只护子前缀
    /// 轮):子目录轮的记录落平铺键位(final_rel 携带前缀),根轮同 rel
    /// 对账时不得吃他域记录的 Skip——即便伪 App 对一切键答「在场」,
    /// final_state("子/a.bin") 必须 None(对账走 Full 重收,文件如实落
    /// 根位,而非被树里的同名件蒙混 Skip 永不落根)。同域锚照常:根轮
    /// 自己的冲突改名(`b (1).bin`,dirname 不变)与根域嵌套 rel
    /// (docs/c.bin,目录直发)均 Skip。
    #[tokio::test]
    async fn final_state_root_round_rejects_foreign_prefix_finals() {
        let home = tempfile::tempdir().unwrap();
        let (q, evs) = queries();
        let d = InboxDestIo::new(staging_dir(home.path()), q.clone(), String::new());
        put_record(home.path(), "a.bin", Some("子/a.bin"), true); // 子轮记录落平铺键位(他域落点)
        put_record(home.path(), "b.bin", Some("b (1).bin"), true); // 根轮冲突改名(同域)
        put_record(home.path(), "docs/c.bin", Some("docs/c.bin"), true); // 根域嵌套 rel(同域)
        // 伪 App:fs.query_dest 一律答在场(他域键必须在询问前被守卫拦截)
        let answerer = tokio::spawn(async move {
            let mut evs = evs;
            while let Ok(ev) = evs.recv().await {
                if ev.method != "fs.query_dest" {
                    continue;
                }
                let id = ev.params["request_id"].as_u64().unwrap();
                let size = ev.params["size"].as_u64().unwrap();
                assert!(q.answer(id, true, size), "在场查询应答必须被受理");
            }
        });
        // 生产调用面:对账在阻塞线程池上调 final_state(同步签名),
        // 实参 = 记录 final_rel(plan_for 口径)。
        let got = tokio::task::spawn_blocking(move || {
            (
                d.final_state("子/a.bin"),
                d.final_state("b (1).bin"),
                d.final_state("docs/c.bin"),
            )
        })
        .await
        .unwrap();
        answerer.abort();
        assert_eq!(
            got.0, None,
            "根轮不得吃他域(子前缀)记录的 Skip:对账 Full 重收,文件落根位"
        );
        assert_eq!(
            got.1, Some(42),
            "根轮冲突改名(dirname 不变)同域照常 Skip 锚"
        );
        assert_eq!(got.2, Some(42), "根域嵌套 rel(目录直发)同域照常 Skip 锚");
    }

    /// 子路径解析矩阵(cfg(unix),纯函数):非子路径形态(根 vpath/哨兵/
    /// 字节前缀坑/相对/空/集外)不合前缀;合法子路径归一无首尾斜杠前缀;
    /// 非法形态(尾斜杠/空段/`..` 逃逸/`.`/NUL)→ Invalid(路由臂按
    /// 「非法回退」落默认收件目录)。
    #[cfg(unix)]
    #[test]
    fn inbox_subpath_route_matrix() {
        use crate::inbox_dest::InboxSubpath;
        let r = inbox_subpath_route;
        // 非子路径形态
        assert_eq!(r("/收件箱"), InboxSubpath::NotSubpath, "根 vpath 归既有臂");
        assert_eq!(r("inbox"), InboxSubpath::NotSubpath, "哨兵归既有臂");
        assert_eq!(r("/收件箱-x"), InboxSubpath::NotSubpath, "字节前缀坑");
        assert_eq!(r("/收件箱x/y"), InboxSubpath::NotSubpath);
        assert_eq!(r("收件箱/x"), InboxSubpath::NotSubpath, "相对形态");
        assert_eq!(r(""), InboxSubpath::NotSubpath);
        assert_eq!(r("/照片图库/x"), InboxSubpath::NotSubpath, "集外 vpath");
        // 合法子路径(归一前缀)
        assert_eq!(
            r("/收件箱/子目录"),
            InboxSubpath::Prefix("子目录".to_string())
        );
        assert_eq!(r("/收件箱/子/孙"), InboxSubpath::Prefix("子/孙".to_string()));
        assert_eq!(
            r("/收件箱/带 空格/图.pdf"),
            InboxSubpath::Prefix("带 空格/图.pdf".to_string())
        );
        // 非法子路径(形态命中、严格校验不过)
        assert_eq!(r("/收件箱/"), InboxSubpath::Invalid, "尾斜杠空子路径");
        assert_eq!(r("/收件箱//x"), InboxSubpath::Invalid, "空段");
        assert_eq!(r("/收件箱/../x"), InboxSubpath::Invalid, "父逃逸");
        assert_eq!(r("/收件箱/.."), InboxSubpath::Invalid);
        assert_eq!(r("/收件箱/./x"), InboxSubpath::Invalid, "`.` 段");
        assert_eq!(r("/收件箱/子/../x"), InboxSubpath::Invalid);
        assert_eq!(r("/收件箱/子/尾/"), InboxSubpath::Invalid, "尾斜杠");
        assert_eq!(r("/收件箱/a\0b"), InboxSubpath::Invalid, "NUL");
    }
}
