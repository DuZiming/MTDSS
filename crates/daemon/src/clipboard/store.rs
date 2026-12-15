//! clipboard.json 本地存储(V4-2 T3):内存权威 + 去抖原子写 + 轮换/保险丝 + blob。
//!
//! **形态拆分**(spec §2;终审修扩面):条目元数据+文字内容 =
//! `{home}/clipboard.json`(`{"entries":[…],"tombstones":[…]}`);缩略图
//! 与位图 DIB 载荷 = blob 目录 `{home}/clipboard-thumbs/`(条目持
//! [`ThumbRef`] 文件名引用,DIB 为 `.dib` 件;绝不内联进 JSON——单截图
//! ~15MiB 内联会把镜像撑爆保险丝);文件粘贴缓存 = `{home}/clip-cache/
//! <entry_id>/`(本机粘贴面,随条目退役/墓碑删除清理)。
//!
//! **写面**:内存 `Mutex<StoreInner>` 为权威;专属写线程
//! (`std::thread` + mpsc 定时等待,**非 tokio worker**——store 由 async
//! 调用但不得占用 worker;brief 的「park_timeout 去抖」语义以 mpsc 原生
//! `recv_timeout` 承载:同为无忙等定时挂起,免 park/unpark 跨线程簿记)
//! 承担落盘:变更投递**整镜像快照**(克隆面,持锁只做确定性整形),线
//! 程在锁外完成序列化(终审修:整镜像序列化最坏 32MiB 级 CPU,持锁会
//! 堵死快照读面)后按 [`WRITE_DEBOUNCE_MS`] **前沿去抖**合并(首个变更
//! 定窗,窗内后续变更覆盖式并入,一窗一写,捕获风暴不逐条刷盘),落盘
//! 复用 [`crate::session::write_atomic`](同目录临时件 fsync 后 rename,
//! 半写不可见)。[`ClipboardStore::flush`] 是同步屏障:Flush 与 Dirty 同
//! 队列 FIFO,应答即此前全部变更已落盘(daemon shutdown 调;store 弃时
//! 写线程写尽待写体再退,尽力而为的临终补写)。
//!
//! **损坏面**(沿 [`crate::taskstore`] 先例):解析失败/非 UTF-8 → 改名
//! `clipboard.json.bad-<ts>` 留底后从空重开 + warn。与任务记录口径的
//! 差异(spec §2 定案):剪切板历史丢得起——重开后**连接对端全量对账
//! 自动补齐自愈**(并集合并天然自愈),故不做本地补偿。
//!
//! **轮换/清扫**(写路径收口):每次变更调 [`super::merge::rotate`]
//! (200 条帽(R5 用户钦定)/90 天 TTL/32 MiB 保险丝三闸,按 last_copied_ms 退役最老,
//! merge 纯函数承载),退役条目同步清 thumbs/DIB blob 与
//! clip-cache;墓碑 30 天([`TOMB_TTL_MS`])过期同路径清扫。退役与墓碑
//! 清扫都是本地策略,不传播(spec §1#2)。
//!
//! **写失败活力面**:落盘失败不停摆(内存权威面不受影响),失败体不
//! 驻留重试(不空转,镜像不空转后台驱动)——镜像滞留旧断面,下一次
//! 变更的全量补写自愈 + 对端对账兜底;持续失败期间 warn 限频(错误文
//! 案变化才记一条,恢复 info 一条,沿 taskstore 记账先例)。
//!
//! **id 稳定面**(T2 评审携带):files 条目的 id 对文件序敏感——store
//! 边界(upsert 入参/load 随载)一律先按 path 规范化 `files` 排序,上游
//! 漏排序的载荷不破去重。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::jobs::lock_ok;
use crate::session::write_atomic;

use super::merge;
use super::{
    ClipEntry, ClipFile, ClipTomb, DibBlob, ThumbRef, STORE_FUSE_BYTES, TOMB_TTL_MS,
    WRITE_DEBOUNCE_MS,
};

/// home 下剪切板镜像文件名。
const STORE_FILE: &str = "clipboard.json";
/// blob 目录名(存 `{home}/clipboard-thumbs/`;缩略图 `.jpg` 与位图 DIB
/// `.dib` 同目录同纪律,终审修)。
const THUMBS_DIR: &str = "clipboard-thumbs";
/// 文件粘贴缓存根目录名(条目子目录 = `{home}/clip-cache/<id>/`)。
const CLIP_CACHE_DIR: &str = "clip-cache";

/// 写线程消息。通道无界,发送恒不阻塞;投递点:upsert/delete 在持 inner
/// 锁下经 schedule_write_locked 投递,flush 锁外投递——写线程侧零锁(不
/// 碰 inner),锁内发送只是入队,不等写线程,与生产者无锁序交互面。
enum WriteMsg {
    /// 最新镜像快照(窗内覆盖式并入:只落最新;序列化在写线程锁外收口,
    /// 终审修)。
    Dirty(StoreDump),
    /// 屏障:先把待写体落盘再应答(flush 同步语义)。
    Flush(Sender<()>),
}

/// 内存权威面(镜像序列化自此处;全部字段持 inner 锁访问)。
struct StoreInner {
    /// id → 条目。
    entries: HashMap<String, ClipEntry>,
    /// id → 墓碑(30 天 TTL 过期同写路径清扫)。
    tombs: HashMap<String, ClipTomb>,
}

/// 剪切板本地存储(见模块注)。
pub(crate) struct ClipboardStore {
    /// 内存权威面。
    inner: Mutex<StoreInner>,
    /// 写线程邮槽(Dirty/Flush)。
    tx: Sender<WriteMsg>,
    /// 写线程成功落盘计数(测试缝:去抖合并断言面,生产零负担——仅
    /// 测试构建消费,模块豁免摘除后的窄留因)。
    #[cfg_attr(not(test), allow(dead_code))]
    writes: Arc<AtomicU64>,
    /// 数据根(home)。
    home: PathBuf,
}

impl ClipboardStore {
    /// 启动装配:建 home、读镜像入内存(损坏改名 `.bad-<ts>` 留底后从
    /// 空重开,自愈走对端对账——见模块注)、拉起专属写线程。任何异常
    /// 不拦 daemon 启动(可丢便利数据口径)。
    pub(crate) fn start(home: &Path) -> Arc<Self> {
        let _ = std::fs::create_dir_all(home);
        let (entries, tombs) = load_state(home);
        let (tx, rx) = mpsc::channel();
        let writes = Arc::new(AtomicU64::new(0));
        let path = home.join(STORE_FILE);
        let counter = Arc::clone(&writes);
        std::thread::Builder::new()
            .name("clipboard-store".into())
            .spawn(move || writer_loop(rx, path, counter))
            .expect("剪切板写线程 spawn 失败");
        Arc::new(Self {
            inner: Mutex::new(StoreInner { entries, tombs }),
            tx,
            writes,
            home: home.to_path_buf(),
        })
    }

    /// 全量快照,按 last_copied_ms 降序(平局按 id 升序,确定性)。
    pub(crate) fn entries(&self) -> Vec<ClipEntry> {
        let mut v: Vec<ClipEntry> = lock_ok(&self.inner).entries.values().cloned().collect();
        sort_entries_desc(&mut v);
        v
    }

    /// 最新条目快照(last_copied_ms 最大、平局 id 小 = entries() 降序首条
    /// 同口径;R1 autosync 引擎的 newest 判定消费,免全量克隆整形)。
    pub(crate) fn newest(&self) -> Option<ClipEntry> {
        lock_ok(&self.inner)
            .entries
            .values()
            .max_by(|a, b| {
                // max_by 语义:比较子对 (a, b) 回 Greater = a 胜 → 逐对比
                // ms 大者胜;平局 id 小者胜(b.id.cmp(a.id) 对 a 小回
                // Greater),与 sort_entries_desc 的降序首条同判定。
                a.last_copied_ms
                    .cmp(&b.last_copied_ms)
                    .then_with(|| b.id.cmp(&a.id))
            })
            .cloned()
    }

    /// 按 id 取一条(克隆快照)。
    pub(crate) fn get(&self, id: &str) -> Option<ClipEntry> {
        lock_ok(&self.inner).entries.get(id).cloned()
    }

    /// 墓碑全量快照(deleted_ms 升序,平局按 id;确定性)。
    pub(crate) fn tombstones(&self) -> Vec<ClipTomb> {
        let mut v: Vec<ClipTomb> = lock_ok(&self.inner).tombs.values().cloned().collect();
        sort_tombs(&mut v);
        v
    }

    /// 对账 digest(V4-2 T5;serve 的 ClipboardDigest 臂原料,spec §3):
    /// 条目数 + [`merge::fold_hash`] 集合指纹 + 最新复制时刻(空 store 恒
    /// 0——增量游标原料的零值面)。快照经既有 entries()/tombstones()(确
    /// 定性整形;fold 本身顺序不敏感,双保险)。纯内存面,无盘 IO。
    pub(crate) fn digest(&self) -> mtdss_proto::ctrl::ClipboardDigestResp {
        let entries = self.entries();
        let tombs = self.tombstones();
        let max = entries.iter().map(|e| e.last_copied_ms).max().unwrap_or(0);
        mtdss_proto::ctrl::ClipboardDigestResp {
            count: u32::try_from(entries.len()).unwrap_or(u32::MAX),
            fold: merge::fold_hash(&entries, &tombs),
            max_last_copied_ms: max,
        }
    }

    /// 插入/合并一条(经 [`merge::fold_entry`] max-wins);同 id 墓碑在
    /// 场且墓碑胜(条目不晚于删除时刻)→ 压制不复活。文件条目先按 path
    /// 规范化排序(id 稳定面,见模块注)。返回是否变更——变更才触发去
    /// 抖写,调用方(serve/sync)可据此广播。**同步 IO 面**:轮换退役的
    /// blob/clip-cache 清理在本调用内完成(不待写线程)。
    pub(crate) fn upsert(&self, e: &ClipEntry) -> bool {
        let mut e = e.clone();
        canonicalize_files(&mut e.files);
        let mut inner = lock_ok(&self.inner);
        if let Some(t) = inner.tombs.get(&e.id) {
            if merge::tomb_wins(t, &e) {
                return false; // 迟到的旧复制不越过删除(墓碑胜 → 压制)
            }
        }
        let mut changed = match inner.entries.get_mut(&e.id) {
            Some(existing) => merge::fold_entry(existing, &e),
            None => {
                inner.entries.insert(e.id.clone(), e);
                true
            }
        };
        if changed {
            // 写路径收口:轮换三闸 + 墓碑 30 天清扫
            changed |= self.rotate_and_gc_locked(&mut inner);
        }
        if changed {
            self.schedule_write_locked(&inner);
        }
        changed
    }

    /// 删除一条并录墓碑(跨端墓碑传播的本地落地面):同步清该条目
    /// thumbs blob 与 clip-cache;同 id 已有墓碑保留较新;条目不在场也
    /// 录墓碑(压制未来对账回灌)。返回是否变更。
    ///
    /// **墓碑 vs 在场条目的时刻仲裁**(V4-2 T6 携带修,reconcile 全量
    /// fetch 回放面的发散环收口):墓碑时刻**不早于**在场条目 = 删胜才
    /// 摘除;**早于**在场条目(陈旧墓碑,典型 = 对端 fetch 全量回放里
    /// 的旧删除撞上本端「复活晚于删除」的新态)只录墓碑不摘条目——无
    /// 仲裁摘除会把较新条目错误抹掉,并在下次全量对账形成「条目被抹 →
    /// digest 永不等 → 再 fetch 再抹」的发散环(apply 序条目先行、墓碑
    /// 随行,陈旧墓碑会反向吞掉刚应用的条目)。等于删除时刻 = 墓碑胜
    /// ([`super::merge::tomb_wins`] 同口径)。本机用户删除恒 now-ms >
    /// 条目时刻,删除路径行为不变。
    pub(crate) fn delete(&self, t: &ClipTomb) -> bool {
        let mut inner = lock_ok(&self.inner);
        let mut changed = false;
        match inner.tombs.get_mut(&t.id) {
            Some(existing) if existing.deleted_ms < t.deleted_ms => {
                *existing = t.clone();
                changed = true;
            }
            None => {
                inner.tombs.insert(t.id.clone(), t.clone());
                changed = true;
            }
            _ => {}
        }
        // 时刻仲裁(见方法注):删胜才摘除
        let tomb_wins_locally = inner
            .entries
            .get(&t.id)
            .is_some_and(|e| t.deleted_ms >= e.last_copied_ms);
        if tomb_wins_locally {
            if let Some(e) = inner.entries.remove(&t.id) {
                purge_artifacts(
                    &self.home,
                    &e.id,
                    &e.thumbs,
                    e.image_dib.as_ref().and_then(DibBlob::file),
                );
                // FUSE 挂载即刻摘除(V4-3 T8 接线;墓碑胜摘除 = evict 挂点,
                // 同 rotate 臂语义)
                #[cfg(target_os = "linux")]
                super::clipfuse::evict(&e.id);
                changed = true;
            }
        }
        if changed {
            // 墓碑 30 天过期同写路径清扫
            if sweep_expired_tombs(&mut inner.tombs, now_ms()) {
                tracing::debug!("剪切板过期墓碑清扫");
            }
            self.schedule_write_locked(&inner);
        }
        changed
    }

    /// 落一张缩略图 blob,返回本地引用。落盘原子(临时件+rename,
    /// [`write_atomic`] 形状的二进制变体);失败不拦调用方——引用悬空,
    /// 取图侧 None(UI 无封面,条目照常)。
    pub(crate) fn put_thumb(&self, jpeg: &[u8]) -> ThumbRef {
        put_blob(&self.home, jpeg, "jpg")
    }

    /// 取缩略图字节(退役/悬空/路径不安全引用 → None)。
    pub(crate) fn thumb_bytes(&self, r: &ThumbRef) -> Option<Vec<u8>> {
        if !safe_blob_name(&r.file) {
            return None;
        }
        std::fs::read(self.home.join(THUMBS_DIR).join(&r.file)).ok()
    }

    /// 落一张位图 DIB blob(终审修:image_dib 载荷出 JSON 入盘,条目持
    /// 引用;`.dib` 件与缩略图同目录同命名/安全纪律)。失败不拦调用方
    /// ——引用悬空,取侧 None(写回/推线降级臂,条目照常)。
    pub(crate) fn put_dib(&self, dib: &[u8]) -> ThumbRef {
        put_blob(&self.home, dib, "dib")
    }

    /// 取位图 DIB 字节(退役/悬空/路径不安全引用 → None)。
    pub(crate) fn dib_bytes(&self, r: &ThumbRef) -> Option<Vec<u8>> {
        if !safe_blob_name(&r.file) {
            return None;
        }
        std::fs::read(self.home.join(THUMBS_DIR).join(&r.file)).ok()
    }

    /// 条目 DIB 字节现读(写回/推线装配的统一取面):引用臂读 blob;迁
    /// 移落败残留的 Inline 臂回内存字节(兜底,常规不可达);None = 非位
    /// 图或引用未立。
    pub(crate) fn entry_dib_bytes(&self, e: &ClipEntry) -> Option<Vec<u8>> {
        match &e.image_dib {
            Some(DibBlob::Ref(r)) => self.dib_bytes(r),
            Some(DibBlob::Inline(bytes)) => (!bytes.is_empty()).then(|| bytes.clone()),
            None => None,
        }
    }

    /// 撤一张 blob(V4-2 T5 评审修:serve push 臂对被压制/无变更条目的
    /// 本调用新落件即撤,孤儿稳态泄漏半边收口;put_thumb 恒换新名,撤
    /// 的是调用方刚拿到的引用,不伤已存条目)。尽力而为(NotFound/竞态
    /// 无害)。
    pub(crate) fn remove_thumb(&self, r: &ThumbRef) {
        if safe_blob_name(&r.file) {
            let _ = std::fs::remove_file(self.home.join(THUMBS_DIR).join(&r.file));
        }
    }

    /// 撤一张 DIB blob(push 压制臂;与 [`Self::remove_thumb`] 同撤面
    /// ——同目录同纪律,撤的是调用方刚拿到的引用,不伤已存条目)。
    pub(crate) fn remove_dib(&self, r: &ThumbRef) {
        self.remove_thumb(r);
    }

    /// 同步屏障:排干写线程——此前全部变更已落盘后返回(daemon shutdown
    /// 调)。无线程/发送失败时不等待(不挂死);无待写体时即时应答;应答
    /// 超过 [`FLUSH_ACK_BOUND`] 限时放行(warn)——flush 是尽力而为屏障,
    /// 滞留/死亡的写线程不得挂死调用方(内存权威面不受影响)。
    pub(crate) fn flush(&self) {
        let (ack_tx, ack_rx) = mpsc::channel();
        if self.tx.send(WriteMsg::Flush(ack_tx)).is_ok()
            && !wait_flush_ack(&ack_rx, FLUSH_ACK_BOUND)
        {
            tracing::warn!(
                bound_secs = FLUSH_ACK_BOUND.as_secs(),
                "clipboard flush 应答超时,按尽力而为屏障放行(写线程滞留,内存面不受影响)"
            );
        }
    }

    /// 写线程成功落盘次数(仅测试构建:去抖合并断言缝)。
    #[cfg(test)]
    fn write_count(&self) -> u64 {
        self.writes.load(Ordering::Relaxed)
    }

    /// 孤儿缩略图/DIB 清扫(V4-2 T6 缓债②的余下半边;终审修扩面 DIB):
    /// 枚举 `clipboard-thumbs/` 盘上文件,删除**无活条目引用**的(名称
    /// 差集;活引用面 = thumbs refs + 位图 DIB refs)——serve push 臂只收
    /// 口了「被压制/无变更条目本次新落件即撤」的一半;「upsert true 走折
    /// 叠臂时既有条目保留旧 refs、本次新落 refs 被弃」的另一半是 store 级
    /// 缓债,差集清扫一并收口(全量对账收口处调一次,sync 消费;测试直
    /// 驱)。返回删除数。尽力而为(读目录失败 = 目录未建,零孤儿;单件删
    /// 除失败不拦)。竞态面:并发 put(捕获/对端应用/载入迁移)刚落未挂
    /// 引用的窗内可被误扫——后果 = 引用悬空取图 None(UI 无封面,条目照
    /// 常),store 注既定口径,可丢便利数据下不成比例防御。
    pub(crate) fn sweep_orphan_thumbs(&self) -> usize {
        let referenced: std::collections::HashSet<String> = lock_ok(&self.inner)
            .entries
            .values()
            .flat_map(|e| {
                e.thumbs
                    .iter()
                    .map(|t| t.file.clone())
                    .chain(e.image_dib.iter().filter_map(|d| d.file().map(|r| r.file.clone())))
            })
            .collect();
        let dir = self.home.join(THUMBS_DIR);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            return 0; // 目录未建 = 零孤儿
        };
        let mut removed = 0usize;
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !referenced.contains(&name) && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        if removed > 0 {
            tracing::debug!(removed, "剪切板孤儿缩略图清扫(差集面)");
        }
        removed
    }

    /// 写路径收口:轮换三闸(条数/TTL/保险丝,经 [`merge::rotate`])+
    /// 墓碑 30 天清扫;退役条目同步清 thumbs/DIB blob 与 clip-cache(差
    /// 集面识别退役者,不 clone 全量)。返回是否发生轮换/清扫(并入本次
    /// 变更面)。**持 inner 锁调用**。
    fn rotate_and_gc_locked(&self, inner: &mut StoreInner) -> bool {
        let now = now_ms();
        let tombs_swept = sweep_expired_tombs(&mut inner.tombs, now);
        // 轮换走 Vec 面(merge 纯函数签名);退役 = 前后差集,清产物
        let mut entries: Vec<ClipEntry> = inner.entries.values().cloned().collect();
        let before: Vec<(String, Vec<ThumbRef>, Option<ThumbRef>)> = entries
            .iter()
            .map(|e| {
                (
                    e.id.clone(),
                    e.thumbs.clone(),
                    e.image_dib.as_ref().and_then(DibBlob::file).cloned(),
                )
            })
            .collect();
        merge::rotate(&mut entries, now, STORE_FUSE_BYTES);
        let survivors: std::collections::HashSet<&str> =
            entries.iter().map(|e| e.id.as_str()).collect();
        let mut purged = 0usize;
        for (id, thumbs, dib) in &before {
            if !survivors.contains(id.as_str()) {
                purge_artifacts(&self.home, id, thumbs, dib.as_ref());
                // FUSE 挂载即刻摘除(V4-3 T8 接线;spec §6.4「条目轮出/
                // 墓碑 evict 即刻摘除」——轮出条目的挂载路径此后 ENOENT,
                // 文件管理器粘贴诚实报缺而非读到陈旧流)。幂等,未挂载
                // 条目 no-op false。
                #[cfg(target_os = "linux")]
                super::clipfuse::evict(id);
                purged += 1;
            }
        }
        inner.entries = entries.into_iter().map(|e| (e.id.clone(), e)).collect();
        if purged > 0 {
            tracing::debug!(purged, "剪切板条目轮换退役,blob/clip-cache 已清");
        }
        purged > 0 || tombs_swept
    }

    /// 内存面 → 镜像快照投递写线程(去抖合并落盘)。**持 inner 锁调用**,
    /// 只做确定性快照整形(克隆面;终审修:序列化挪出锁——整镜像序列化
    /// 最坏 32MiB 级 CPU,持锁会堵死快照/读者,改由写线程锁外收口):
    /// 条目按 last_copied_ms 降序、墓碑按 deleted_ms 升序整形,文件内容
    /// 确定(人读/排障/对账原料稳定)。投递失败(写线程已死,store 弃
    /// 中)静默——内存权威面不受影响。
    fn schedule_write_locked(&self, inner: &StoreInner) {
        let mut entries: Vec<ClipEntry> = inner.entries.values().cloned().collect();
        sort_entries_desc(&mut entries);
        let mut tombstones: Vec<ClipTomb> = inner.tombs.values().cloned().collect();
        sort_tombs(&mut tombstones);
        let _ = self.tx.send(WriteMsg::Dirty(StoreDump { entries, tombstones }));
    }
}

/// 镜像落盘形态(brief 钉死 `{"entries":[…],"tombstones":[…]}`);双字段
/// serde default:残缺文件前向兼容加载(缺字段取空,不拒载)。
#[derive(Serialize, Deserialize, Default)]
struct StoreDump {
    #[serde(default)]
    entries: Vec<ClipEntry>,
    #[serde(default)]
    tombstones: Vec<ClipTomb>,
}

/// 启动读镜像:缺失 = 首次从空;解析失败/非 UTF-8(InvalidData)= 损坏
/// → 改名 `.bad-<ts>` 留底后从空重开(自愈走对账,见模块注);其余读
/// 失败按空表继续 + warn(内容原地不动)。条目 files 随载规范化(id 稳
/// 定面)。
fn load_state(home: &Path) -> (HashMap<String, ClipEntry>, HashMap<String, ClipTomb>) {
    let path = home.join(STORE_FILE);
    match std::fs::read_to_string(&path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {} // 首次:无文件即空
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
            backup_corrupt(home, &path, "非 UTF-8 内容", &err);
        }
        Err(err) => {
            tracing::warn!(%err, path = %path.display(), "clipboard.json 读取失败,按空表继续")
        }
        Ok(s) => match serde_json::from_str::<StoreDump>(&s) {
            Ok(dump) => {
                let entries: HashMap<String, ClipEntry> = dump
                    .entries
                    .into_iter()
                    .map(|mut e| {
                        canonicalize_files(&mut e.files);
                        // 存量迁移(终审修):旧镜像内联 imageDib 数组 →
                        // blob 换引用(下一次去抖写持久化引用形态)
                        migrate_inline_dib(home, &mut e);
                        (e.id.clone(), e)
                    })
                    .collect();
                let tombs: HashMap<String, ClipTomb> = dump
                    .tombstones
                    .into_iter()
                    .map(|t| (t.id.clone(), t))
                    .collect();
                return (entries, tombs);
            }
            Err(err) => backup_corrupt(home, &path, "解析失败", &err),
        },
    }
    (HashMap::new(), HashMap::new())
}

/// 存量迁移(终审修):旧镜像的 `imageDib` 内联字节数组 → blob 文件换
/// 引用(`.dib` 件,与缩略图同纪律)。Ref/None 形态原样过(幂等);落
/// 盘失败持悬空引用(同 put_blob 纪律,取侧 None 降级——不保留内联面
/// 防镜像再被 15MiB 级载荷撑爆)。下次去抖写起,落盘镜像恒引用形态。
fn migrate_inline_dib(home: &Path, e: &mut ClipEntry) {
    // take 后按形态还回:仅 Inline 臂换引用,Ref/None 原样保留(if-let
    // 挂 take 会把不匹配臂的值吞成 None——重开面即丢引用,此坑勿踩)。
    match e.image_dib.take() {
        Some(DibBlob::Inline(dib)) => {
            tracing::debug!(id = %e.id, bytes = dib.len(), "存量内联 DIB 迁移:落 blob 换引用");
            e.image_dib = Some(DibBlob::Ref(put_blob(home, &dib, "dib")));
        }
        other => e.image_dib = other,
    }
}

/// 损坏兜底(taskstore 同款):改名 `.bad-<ts>` 留底后从空开始(毫秒戳
/// 防连坏多次互相覆盖);备份失败不拦启动,仅留痕。
fn backup_corrupt(home: &Path, path: &Path, what: &str, err: &dyn std::fmt::Display) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let bad = home.join(format!("{STORE_FILE}.bad-{ts}"));
    match std::fs::rename(path, &bad) {
        Ok(()) => tracing::warn!(
            err = %err,
            bad = %bad.display(),
            "clipboard.json 损坏({what}),已留底后从空重开(对端对账自愈)"
        ),
        Err(rerr) => tracing::warn!(
            err = %err,
            %rerr,
            path = %path.display(),
            "clipboard.json 损坏且留底失败,按空表继续"
        ),
    }
}

/// flush 应答等待上界(屏障加固,T3 评审携带):写线程滞留/死亡不得挂
/// 死调用方——限时等待,超时 warn 放行。取值宽松(30s):正常路径落盘
/// 是毫秒级,只有写线程真滞留(盘长期卡死/线程僵死)才会触线。
const FLUSH_ACK_BOUND: Duration = Duration::from_secs(30);

/// flush 应答限时等待:应答抵达(`Ok`)或对端死亡(`Disconnected`,
/// 写线程已退 = 无可写)即放行(返回 true);超时返回 false,由调用方
/// warn 放行。
fn wait_flush_ack(rx: &mpsc::Receiver<()>, bound: Duration) -> bool {
    match rx.recv_timeout(bound) {
        Ok(()) | Err(RecvTimeoutError::Disconnected) => true,
        Err(RecvTimeoutError::Timeout) => false,
    }
}

/// 写线程主体(模块内唯一磁盘写者):**前沿去抖**——首个变更定窗
/// ([`WRITE_DEBOUNCE_MS`]),窗内新体覆盖并入,窗到点一写;flush 屏障
/// 即时落盘后应答。序列化在本线程锁外收口(终审修,见
/// schedule_write_locked 注)。无待写体时阻塞等信(零忙等);发送端全
/// 弃(store 已弃)时写尽待写体再退(临终补写)。
fn writer_loop(rx: mpsc::Receiver<WriteMsg>, path: PathBuf, writes: Arc<AtomicU64>) {
    let mut pending: Option<StoreDump> = None;
    let mut deadline: Option<Instant> = None;
    let mut last_err: Option<String> = None;
    loop {
        let msg = match deadline {
            Some(d) => match rx.recv_timeout(d.saturating_duration_since(Instant::now())) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => {
                    // 去抖窗到点且无新变更并入:落盘最新体,清窗
                    if let Some(dump) = pending.take() {
                        write_once(&path, &dump, &writes, &mut last_err);
                    }
                    deadline = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    if let Some(dump) = pending.take() {
                        write_once(&path, &dump, &writes, &mut last_err);
                    }
                    return;
                }
            },
            None => match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return, // 发送端全弃:store 已死,无事可写
            },
        };
        match msg.expect("两分支返回必为 Some(其余路径已 return/continue)") {
            WriteMsg::Dirty(dump) => {
                if deadline.is_none() {
                    deadline = Some(Instant::now() + Duration::from_millis(WRITE_DEBOUNCE_MS));
                }
                pending = Some(dump); // 窗内覆盖式合并:只落最新
            }
            WriteMsg::Flush(ack) => {
                if let Some(dump) = pending.take() {
                    write_once(&path, &dump, &writes, &mut last_err);
                }
                deadline = None;
                let _ = ack.send(()); // 排干后应答(屏障语义)
            }
        }
    }
}

/// 单次落盘(写线程唯一磁盘触点):先序列化(终审修:序列化在写线程
/// ——出锁收口,见 schedule_write_locked 注),成功计数 + 恢复 info;
/// 序列化/落盘失败不驻留重试(不空转)——限频 warn(错误文案变化才
/// 记),镜像自愈走下一次变更全量补写 + 对端对账(模块注「写失败活力
/// 面」)。
fn write_once(path: &Path, dump: &StoreDump, writes: &AtomicU64, last_err: &mut Option<String>) {
    // 纯数据面序列化理论不可达;失败按落盘失败同口径(限频 warn,不写
    // 半个文件)
    let body = match serde_json::to_string(dump) {
        Ok(b) => b,
        Err(err) => {
            let msg = err.to_string();
            if last_err.as_deref() != Some(msg.as_str()) {
                tracing::warn!(%err, "clipboard.json 序列化失败,跳过本次落盘");
                *last_err = Some(msg);
            }
            return;
        }
    };
    match write_atomic(path, &body) {
        Ok(()) => {
            if last_err.take().is_some() {
                tracing::info!("clipboard.json 落盘恢复(全量补写已愈合镜像)");
            }
            writes.fetch_add(1, Ordering::Relaxed);
        }
        Err(err) => {
            let msg = err.to_string();
            if last_err.as_deref() != Some(msg.as_str()) {
                tracing::warn!(
                    %err,
                    "clipboard.json 落盘失败(内存面不受影响,下一变更全量补写)"
                );
                *last_err = Some(msg);
            }
        }
    }
}

/// 墓碑 30 天 TTL 清扫(写路径收口;返回是否有清扫)。
fn sweep_expired_tombs(tombs: &mut HashMap<String, ClipTomb>, now: u64) -> bool {
    let before = tombs.len();
    tombs.retain(|_, t| now.saturating_sub(t.deleted_ms) < TOMB_TTL_MS);
    before != tombs.len()
}

/// 文件表规范化:按 path 升序(store 边界的 id 稳定面——files_entry_id
/// 对文件序敏感,上游漏排序的载荷不得破去重;T2 评审携带要求)。
fn canonicalize_files(files: &mut [ClipFile]) {
    files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
}

/// 条目整形:last_copied_ms 降序、平局 id 升序(快照与落盘同序,确定性)。
fn sort_entries_desc(v: &mut [ClipEntry]) {
    v.sort_by(|a, b| {
        b.last_copied_ms
            .cmp(&a.last_copied_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// 墓碑整形:deleted_ms 升序、平局 id 升序(快照与落盘同序,确定性)。
fn sort_tombs(v: &mut [ClipTomb]) {
    v.sort_by(|a, b| {
        a.deleted_ms
            .cmp(&b.deleted_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// blob/缓存名安全面(引用与 id 均源于可被手改的盘上数据):只认单个
/// 纯名——拒空、路径分隔与盘符,防读取/清理越出所属目录。
fn safe_blob_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\', ':'])
        && name != "."
        && name != ".."
}

/// 清退役/被删条目的本地产物:clip-cache 条目目录 + thumbs/DIB blob 文件
/// (尽力而为:NotFound/竞态无害,不拦内存面;dib 引用经
/// [`DibBlob::file`] 面,Inline 残留无盘上件)。
fn purge_artifacts(home: &Path, id: &str, thumbs: &[ThumbRef], dib: Option<&ThumbRef>) {
    if safe_blob_name(id) {
        let _ = std::fs::remove_dir_all(home.join(CLIP_CACHE_DIR).join(id));
    }
    for t in thumbs {
        if safe_blob_name(&t.file) {
            let _ = std::fs::remove_file(home.join(THUMBS_DIR).join(&t.file));
        }
    }
    if let Some(r) = dib {
        if safe_blob_name(&r.file) {
            let _ = std::fs::remove_file(home.join(THUMBS_DIR).join(&r.file));
        }
    }
}

/// blob 落盘公共体(终审修:缩略图 `.jpg` 与位图 DIB `.dib` 同目录同纪
/// 律):唯一名(毫秒戳+序号,不共享——删一条不误伤他条)原子写;失败
/// 不拦调用方——引用悬空,取侧 None。
fn put_blob(home: &Path, bytes: &[u8], ext: &str) -> ThumbRef {
    let dir = home.join(THUMBS_DIR);
    let _ = std::fs::create_dir_all(&dir);
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "{:x}-{:x}.{ext}",
        now_ms(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    if let Err(err) = write_blob_atomic(&dir.join(&name), bytes) {
        tracing::warn!(%err, file = %name, "blob 落盘失败(引用悬空,取图 None)");
    }
    ThumbRef { file: name }
}

/// blob 原子写([`write_atomic`] 的二进制变体:同目录唯一临时件写全
/// fsync 后 rename;session 版只收 &str,blob 是字节面)。
fn write_blob_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "thumb".into());
    name.push(format!(".tmp-{seq}-{}", std::process::id()));
    let tmp = path.with_file_name(name);
    let res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp); // 残件不留(NotFound 无害)
    }
    res
}

/// 本机时钟(Unix 毫秒;时钟回拨退 0,不 panic)。
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::{files_entry_id, text_entry_id, HISTORY_KEEP};

    /// newest()(R1 autosync 消费面):取 last_copied_ms **最大**者,
    /// 平局 id **小**者(= entries() 降序首条同口径)——比较子方向钉死,
    /// 防反取出最老(autosync 边沿判定即全错)。
    #[test]
    fn newest_picks_max_ts_then_smallest_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        // 时标用现实值防 TTL 误触(store 每次 upsert 都过 90 天轮换)。
        let base = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        assert!(store.newest().is_none(), "空仓 = None");
        store.upsert(&text_entry("a", base, "d"));
        assert_eq!(store.newest().unwrap().id, text_entry_id("a"));
        store.upsert(&text_entry("b", base + 10, "d"));
        assert_eq!(
            store.newest().unwrap().id,
            text_entry_id("b"),
            "时标最大者胜(非最老)"
        );
        // 平局:id 小者胜(降序首条同口径;同 ms 双条)
        let tie_small = text_entry("zzz", base + 10, "d");
        let tie_big = text_entry("yyy", base + 10, "d");
        // 构造「id 字典序小但时标并列」:zzz 的 sha256 与 yyy 的相对序未知,
        // 直接双条同 ms 断言 newest ∈ {小 id} 且与 entries() 首条一致——
        // 判定与降序整形同源,双口径互证。
        store.upsert(&tie_small);
        store.upsert(&tie_big);
        let n = store.newest().unwrap();
        let first = store.entries().first().unwrap().clone();
        assert_eq!(n.id, first.id, "newest 与 entries() 降序首条同判定");
        assert_eq!(n.last_copied_ms, base + 10);
        assert!(n.id <= tie_big.id, "平局取 id 小者: n={} big={}", n.id, tie_big.id);
    }

    /// 文字条目速造(id 随文,ts 用现实时标防 TTL 误触)。
    fn text_entry(text: &str, ts: u64, dev: &str) -> ClipEntry {
        ClipEntry {
            id: text_entry_id(text),
            is_files: false,
            text: text.to_string(),
            chars: text.chars().count() as u32,
            origin_device: dev.into(),
            last_device: dev.into(),
            last_copied_ms: ts,
            origin_ms: ts,
            ..Default::default()
        }
    }

    /// 文件条目速造(id = 哈希按给定文件序,同 model 面语义)。
    fn file_entry(dev: &str, paths: &[&str], ts: u64) -> ClipEntry {
        let files: Vec<ClipFile> = paths
            .iter()
            .map(|p| ClipFile {
                path: (*p).into(),
                name: (*p).into(),
                size: 1,
                mtime: ts as i64,
            })
            .collect();
        ClipEntry {
            id: files_entry_id(dev, &files),
            is_files: true,
            files,
            total_size: paths.len() as u64,
            origin_device: dev.into(),
            last_device: dev.into(),
            last_copied_ms: ts,
            origin_ms: ts,
            ..Default::default()
        }
    }

    /// ① 去抖(brief):500ms 内 10 次 upsert → 落盘 ≤2 次(前沿去抖窗
    /// 合并;本实现典型 1 次)。write_count = 写线程成功落盘计数(测试缝);
    /// 合并不丢变更:镜内衣全 10 条。
    ///
    /// 计时型测试:并行套件负载下 10ms×10 的节奏可能被调度拉长——前沿
    /// 窗语义下,场景拉长超 ~750ms 时合法地落第 3 次(每个安静的 250ms
    /// 窗一写),并非实现缺陷。故重试 3 轮取首次收敛,钉住名义场景语义。
    #[test]
    fn debounce_coalesces_disk_writes() {
        let mut attempts: Vec<String> = Vec::new();
        for _ in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let store = ClipboardStore::start(dir.path());
            let base = now_ms();
            for i in 0..10 {
                store.upsert(&text_entry(&format!("t{i}"), base + i, "dev-a"));
                std::thread::sleep(Duration::from_millis(10));
            }
            // 末次变更的去抖窗(250ms)走完,写线程计数即定
            std::thread::sleep(Duration::from_millis(600));
            let n = store.write_count();
            let dump: Option<StoreDump> = std::fs::read_to_string(dir.path().join(STORE_FILE))
                .ok()
                .and_then(|b| serde_json::from_str(&b).ok());
            match (n, dump) {
                (n, Some(d)) if (1..=2).contains(&n) && d.entries.len() == 10 => return,
                (n, d) => attempts.push(format!(
                    "落盘 {n} 次 / 镜像 {} 条",
                    d.map(|d| d.entries.len()).unwrap_or(0)
                )),
            }
        }
        panic!(
            "500ms 内 10 次 upsert 应合并为 ≤2 次落盘且镜不丢条目;3 轮皆败: {attempts:?}"
        );
    }

    /// ② 轮换(brief):1001 条 → 盘上 ≤1000,最老(最小 last_copied_ms)
    /// 被退役,且其 thumbs/DIB blob(终审修)与 clip-cache 同步清(不待
    /// 落盘窗)。
    #[test]
    fn rotation_caps_entries_and_purges_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let base = now_ms();
        // 最老条目带 blob/DIB blob 与 clip-cache 产物,退役时必须一并清
        let oldest = text_entry("oldest", base, "dev-a");
        let thumb = store.put_thumb(b"old-jpeg");
        let dib = store.put_dib(b"old-dib-bytes");
        let mut with_thumb = oldest.clone();
        with_thumb.thumbs = vec![thumb.clone()];
        with_thumb.is_image = true;
        with_thumb.image_dib = Some(DibBlob::Ref(dib.clone()));
        // total_size 钉小值:本测试钉条数闸,不受位图载荷核算干扰
        with_thumb.total_size = 14;
        store.upsert(&with_thumb);
        let thumb_path = dir.path().join(THUMBS_DIR).join(&thumb.file);
        let dib_path = dir.path().join(THUMBS_DIR).join(&dib.file);
        let cache_dir = dir.path().join(CLIP_CACHE_DIR).join(&oldest.id);
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(cache_dir.join("payload.bin"), b"x").unwrap();
        assert!(thumb_path.exists() && dib_path.exists());
        for i in 1..=1000u64 {
            store.upsert(&text_entry(&format!("t{i}"), base + i, "dev-a"));
        }
        // 第 1001 条入列 → 最老退役(产物同步清)
        let newest = text_entry("t-newest", base + 1001, "dev-a");
        store.upsert(&newest);
        assert_eq!(store.entries().len(), HISTORY_KEEP, "条数收敛到帽 1000");
        assert!(store.get(&oldest.id).is_none(), "最老条目被退役");
        assert!(store.get(&newest.id).is_some(), "最新条目保留");
        assert!(!thumb_path.exists(), "退役条目 blob 同步清");
        assert!(!dib_path.exists(), "退役条目 DIB blob 同步清(终审修)");
        assert!(!cache_dir.exists(), "退役条目 clip-cache 同步清");
        // 落盘镜像一致:flush 后重开读回,盘上 ≤1000 且退役不在场
        store.flush();
        let reopened = ClipboardStore::start(dir.path());
        assert_eq!(reopened.entries().len(), HISTORY_KEEP, "盘上 ≤1000");
        assert!(reopened.get(&oldest.id).is_none(), "退役随镜像持久");
    }

    /// ③ 保险丝(brief):总 JSON 体积 >32MiB(2 条 × ~17MiB 大文字,
    /// 条数远小于帽 1000 也触发)→ 轮换到线下:盘上镜像 ≤32MiB,最老先
    /// 退役、最新保留。store 不复检捕获侧的 1MiB 文字帽(那是 Task 8 的
    /// 预算面),大条目直造以最小化测试的序列化平方开销。
    #[test]
    fn fuse_rotates_below_budget_before_count_cap() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let base = now_ms();
        let big = "a".repeat(17 * 1024 * 1024);
        let mk = |i: u64| text_entry(&format!("{i}{big}"), base + i, "dev-a");
        for i in 0..2u64 {
            store.upsert(&mk(i));
        }
        let oldest = mk(0);
        let newest = mk(1);
        store.flush();
        let body = std::fs::read_to_string(dir.path().join(STORE_FILE)).unwrap();
        assert!(
            body.len() as u64 <= STORE_FUSE_BYTES,
            "保险丝:盘上镜像必须压到线下 {} ≤ {}",
            body.len(),
            STORE_FUSE_BYTES
        );
        let n = store.entries().len();
        assert!(n < 2, "条数远小于帽即触发保险丝轮换: {n}");
        assert!(n >= 1, "不得过度退役(退役到线下即止): {n}");
        assert!(store.get(&newest.id).is_some(), "最新保留");
        assert!(store.get(&oldest.id).is_none(), "最老先退役");
    }

    /// ④ 损坏(brief):坏 JSON → 从空重开 + `clipboard.json.bad-<ts>`
    /// 留底(原样保留损坏内容,原路径让位);非 UTF-8 同一兜底面。
    #[test]
    fn corrupt_json_backs_up_and_reopens_empty() {
        // 坏 JSON
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(STORE_FILE), "{not json").unwrap();
        let store = ClipboardStore::start(dir.path());
        assert!(store.entries().is_empty(), "损坏后从空重开");
        let bads: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("clipboard.json.bad-"))
            .collect();
        assert_eq!(bads.len(), 1, "应恰好一个 .bad-<ts> 留底");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&bads[0])).unwrap(),
            "{not json",
            "留底须原样保留损坏内容"
        );
        assert!(!dir.path().join(STORE_FILE).exists(), "原路径已让位");

        // 非 UTF-8:同一兜底面(留底原样保留字节)
        let dir2 = tempfile::tempdir().unwrap();
        let raw: &[u8] = &[0xff, 0xfe, 0x00, 0x7b];
        std::fs::write(dir2.path().join(STORE_FILE), raw).unwrap();
        let store2 = ClipboardStore::start(dir2.path());
        assert!(store2.entries().is_empty());
        let bads2: Vec<String> = std::fs::read_dir(dir2.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("clipboard.json.bad-"))
            .collect();
        assert_eq!(bads2.len(), 1, "非 UTF-8 同样留底");
        assert_eq!(std::fs::read(dir2.path().join(&bads2[0])).unwrap(), raw);
    }

    /// ⑤ flush(brief):upsert → flush → 不等去抖窗立即读盘可见;
    /// 无待写体时 flush 即答(屏障幂等,不挂死不空写)。
    #[test]
    fn flush_makes_writes_visible_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let e = text_entry("hello", now_ms(), "dev-a");
        store.upsert(&e);
        store.flush();
        let body = std::fs::read_to_string(dir.path().join(STORE_FILE)).unwrap();
        assert!(body.contains(&e.id), "flush 后盘上可见: {body}");
        let dump: StoreDump = serde_json::from_str(&body).unwrap();
        assert_eq!(dump.entries.len(), 1);
        assert!(dump.tombstones.is_empty());
        store.flush(); // 无待写体:即答,不空写
    }

    /// upsert 折叠与 id 稳定面(T2 评审携带):store 边界先按 path 规范化
    /// 文件序;同 id 新时刻合并单条(max-wins:翻 last_device/
    /// last_copied_ms,origin 不可变);乱序载荷(上游漏排序的同 id 手造
    /// 形态)规范化后与已存条目全等 → 无变更不空写;迟到的旧时刻不翻新。
    #[test]
    fn upsert_folds_max_wins_and_canonicalizes_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let base = now_ms();
        // 乱序文件表(路径故意倒序)入 store → 存储面规范化
        let e = file_entry("dev-a", &["C:\\b.txt", "C:\\a.txt"], base);
        assert!(store.upsert(&e), "新条目 = 变更");
        let paths: Vec<String> = store
            .get(&e.id)
            .unwrap()
            .files
            .iter()
            .map(|f| f.path.clone())
            .collect();
        assert_eq!(
            paths,
            vec!["C:\\a.txt".to_string(), "C:\\b.txt".to_string()],
            "store 边界必须规范化文件序(id 稳定面)"
        );
        // 同 id 新时刻:合并单条,last_* 翻新,origin 不动
        let mut newer = e.clone();
        newer.last_device = "dev-b".into();
        newer.last_copied_ms = base + 5;
        assert!(store.upsert(&newer));
        let folded = store.get(&e.id).unwrap();
        assert_eq!(store.entries().len(), 1, "同 id 合并单条");
        assert_eq!(folded.last_device, "dev-b");
        assert_eq!(folded.last_copied_ms, base + 5);
        assert_eq!(folded.origin_device, "dev-a", "origin 不可变");
        assert_eq!(folded.origin_ms, base);
        // 同 id 但乱序载荷(手造:上游漏排序)→ 规范化后全等 → 无变更
        let mut same_id_unsorted = newer.clone();
        same_id_unsorted.files.reverse();
        assert_eq!(same_id_unsorted.id, e.id);
        assert!(!store.upsert(&same_id_unsorted), "乱序载荷规范化后 = 无变更");
        let after: Vec<String> = store
            .get(&e.id)
            .unwrap()
            .files
            .iter()
            .map(|f| f.path.clone())
            .collect();
        assert_eq!(after, vec!["C:\\a.txt".to_string(), "C:\\b.txt".to_string()]);
        // 迟到的旧时刻:无变更,不翻新
        let mut stale = e.clone();
        stale.last_copied_ms = base - 1;
        stale.last_device = "dev-c".into();
        assert!(!store.upsert(&stale), "旧时刻不翻新");
        assert_eq!(store.get(&e.id).unwrap().last_device, "dev-b");
    }

    /// 墓碑压制(upsert × tomb_wins):同 id 墓碑在场且条目不晚于删除
    /// 时刻 = 墓碑胜,迟到复制不复活;晚于删除的条目 = 条目胜,复活入场。
    #[test]
    fn upsert_suppressed_by_fresh_tombstone() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let base = now_ms();
        let e = text_entry("gone", base, "dev-a");
        let tomb = ClipTomb {
            id: e.id.clone(),
            deleted_ms: base + 10,
            deleted_by: "dev-b".into(),
        };
        assert!(store.delete(&tomb));
        // 迟到的复制(不晚于删除)→ 压制
        let mut stale = e.clone();
        stale.last_copied_ms = base + 5;
        assert!(!store.upsert(&stale), "墓碑胜:迟到复制不复活");
        assert!(store.get(&e.id).is_none());
        // 更新的复制(晚于删除)→ 条目胜,复活
        let mut revived = e.clone();
        revived.last_copied_ms = base + 20;
        assert!(store.upsert(&revived), "条目胜:确定复活");
        assert!(store.get(&e.id).is_some());
    }

    /// delete:墓碑落地面——条目摘除 + blob/clip-cache 同步清 + 墓碑持久
    /// (重开在场);同墓碑幂等 false;较新墓碑覆盖;条目不在场也录墓碑
    /// (压制对账回灌)。
    #[test]
    fn delete_records_tomb_and_purges_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let base = now_ms();
        let e = file_entry("dev-a", &["/a.png"], base);
        let thumb = store.put_thumb(b"jpeg");
        let mut e2 = e.clone();
        e2.thumbs = vec![thumb.clone()];
        store.upsert(&e2);
        let cache_dir = dir.path().join(CLIP_CACHE_DIR).join(&e.id);
        std::fs::create_dir_all(&cache_dir).unwrap();
        let thumb_path = dir.path().join(THUMBS_DIR).join(&thumb.file);
        assert!(thumb_path.exists() && cache_dir.exists());

        let tomb = ClipTomb {
            id: e.id.clone(),
            deleted_ms: base + 10,
            deleted_by: "dev-b".into(),
        };
        assert!(store.delete(&tomb), "删除 = 变更");
        assert!(store.get(&e.id).is_none());
        assert!(!thumb_path.exists(), "blob 同步清");
        assert!(!cache_dir.exists(), "clip-cache 同步清");
        assert_eq!(store.tombstones(), vec![tomb.clone()], "墓碑在场");
        assert!(!store.delete(&tomb), "同墓碑重复删 = 无变更");
        // 条目不在场也录墓碑
        let ghost = ClipTomb {
            id: "ghost-id".into(),
            deleted_ms: base + 11,
            deleted_by: "dev-b".into(),
        };
        assert!(store.delete(&ghost));
        assert_eq!(store.tombstones().len(), 2);
        // 较新墓碑覆盖较旧
        let tomb2 = ClipTomb {
            id: e.id.clone(),
            deleted_ms: base + 20,
            deleted_by: "dev-c".into(),
        };
        assert!(store.delete(&tomb2));
        assert!(
            store
                .tombstones()
                .iter()
                .any(|t| t.id == e.id && t.deleted_ms == base + 20),
            "较新墓碑覆盖"
        );
        // 位图条目臂(终审修):DIB blob 随条目摘除同清(镜像 thumbs 生命周期)
        let dib = store.put_dib(b"del-dib-bytes");
        let img = ClipEntry {
            id: "img-del".into(),
            is_image: true,
            total_size: 12,
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: base,
            origin_ms: base,
            image_dib: Some(DibBlob::Ref(dib.clone())),
            ..Default::default()
        };
        store.upsert(&img);
        let dib_path = dir.path().join(THUMBS_DIR).join(&dib.file);
        assert!(dib_path.exists(), "DIB blob 在场");
        assert!(store.delete(&ClipTomb {
            id: img.id.clone(),
            deleted_ms: base + 30,
            deleted_by: "dev-b".into(),
        }));
        assert!(store.get(&img.id).is_none());
        assert!(!dib_path.exists(), "删除条目 DIB blob 同步清");
        // 持久:flush 后重开读回(墓碑面:e+ghost+img = 3)
        store.flush();
        let reopened = ClipboardStore::start(dir.path());
        assert_eq!(reopened.tombstones().len(), 3, "墓碑随镜像持久");
        assert!(reopened.get(&e.id).is_none(), "删除随镜像持久");
        assert!(reopened.get(&img.id).is_none(), "位图删除随镜像持久");
    }

    /// blob 面:put/thumb_bytes 往返;重 put 换名(不共享,删一条不误伤
    /// 他条封面);盘上手改形态的路径不安全引用拒读。DIB blob 面(终审
    /// 修)同纪律:put_dib/dib_bytes 往返 + 不安全引用拒读。
    #[test]
    fn thumb_blob_roundtrip_and_guards() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let r1 = store.put_thumb(b"jpeg-bytes-1");
        let r2 = store.put_thumb(b"jpeg-bytes-1"); // 同字节不同名(不共享)
        assert_ne!(r1.file, r2.file, "blob 不共享(删除不误伤他条封面)");
        assert_eq!(store.thumb_bytes(&r1).unwrap(), b"jpeg-bytes-1");
        assert_eq!(store.thumb_bytes(&r2).unwrap(), b"jpeg-bytes-1");
        assert!(store
            .thumb_bytes(&ThumbRef {
                file: "missing.jpg".into()
            })
            .is_none());
        for evil in ["../clipboard.json", "a\\b.jpg", "", "..", ".", "C:nul.jpg"] {
            assert!(
                store
                    .thumb_bytes(&ThumbRef {
                        file: evil.into()
                    })
                    .is_none(),
                "拒不安全引用: {evil}"
            );
        }
        // DIB blob 面:字节往返 + 同目录纪律 + 不安全引用拒读 + remove
        let d1 = store.put_dib(b"dib-bytes-1");
        assert!(d1.file.ends_with(".dib"), "DIB 件扩展名面: {}", d1.file);
        assert_eq!(store.dib_bytes(&d1).unwrap(), b"dib-bytes-1");
        assert_eq!(store.entry_dib_bytes(&ClipEntry {
            id: "i".into(),
            is_image: true,
            image_dib: Some(DibBlob::Ref(d1.clone())),
            ..Default::default()
        }).unwrap(), b"dib-bytes-1", "条目级取面(引用臂)");
        assert_eq!(
            store.entry_dib_bytes(&ClipEntry {
                id: "i".into(),
                is_image: true,
                image_dib: Some(DibBlob::Inline(vec![9, 9])),
                ..Default::default()
            })
            .unwrap(),
            vec![9u8, 9],
            "条目级取面(Inline 残留臂回内存字节)"
        );
        assert!(store.entry_dib_bytes(&ClipEntry::default()).is_none(), "None 臂");
        assert!(store.dib_bytes(&ThumbRef { file: "../x.dib".into() }).is_none());
        assert!(store.dib_bytes(&ThumbRef { file: "missing.dib".into() }).is_none());
        store.remove_dib(&d1);
        assert!(store.dib_bytes(&d1).is_none(), "remove_dib 撤件");
    }

    /// 快照面:entries 按 last_copied_ms 降序;get 命中/缺失。
    #[test]
    fn snapshot_order_desc_and_get() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let base = now_ms();
        store.upsert(&text_entry("e1", base + 5, "a"));
        store.upsert(&text_entry("e2", base + 1, "a"));
        store.upsert(&text_entry("e3", base + 3, "a"));
        let ts: Vec<u64> = store.entries().iter().map(|e| e.last_copied_ms).collect();
        assert_eq!(ts, vec![base + 5, base + 3, base + 1], "降序快照");
        assert_eq!(
            store
                .get(&text_entry_id("e2"))
                .unwrap()
                .text,
            "e2"
        );
        assert!(store.get("nope").is_none());
    }

    /// 双源同 id 合并(T4 brief 执行注回归):同一内容两端先后复制
    /// (内容寻址同 id),经 store.upsert 折叠单条,last_device = 较新者、
    /// origin 不可变;较旧源迟到回灌不翻新。
    #[test]
    fn upsert_dual_source_folds_to_single_entry() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let base = now_ms();
        // 源 A 首复制
        let from_a = text_entry("shared", base, "dev-a");
        assert!(store.upsert(&from_a), "首源 = 变更");
        // 源 B 复制同一内容(同 id),更晚
        let mut from_b = from_a.clone();
        from_b.last_device = "dev-b".into();
        from_b.last_copied_ms = base + 5;
        assert!(store.upsert(&from_b), "双源折叠 = 变更");
        assert_eq!(store.entries().len(), 1, "双源折叠单条");
        let folded = store.get(&from_a.id).unwrap();
        assert_eq!(folded.last_device, "dev-b", "last_device = 较新者");
        assert_eq!(folded.last_copied_ms, base + 5);
        assert_eq!(folded.origin_device, "dev-a", "origin 不可变");
        assert_eq!(folded.origin_ms, base, "origin 不可变");
        // 源 A 的旧时刻镜像迟到回灌:无变更,不翻新
        let stale_from_a = text_entry("shared", base + 1, "dev-a");
        assert!(!store.upsert(&stale_from_a), "迟到旧源不翻新");
        assert_eq!(store.get(&from_a.id).unwrap().last_device, "dev-b");
    }

    /// flush 应答加固(T3 评审携带):写线程滞留限时放行不挂死(短界
    /// 验证确实等待过且按时返回);写线程死亡(应答端断开)即时放行。
    #[test]
    fn flush_ack_bounded_no_hang() {
        // 滞留:对端永不应答 → 限时判超时(50ms 短界,不拖套件)
        let (_ack_tx, ack_rx) = mpsc::channel::<()>();
        let t = Instant::now();
        assert!(
            !wait_flush_ack(&ack_rx, Duration::from_millis(50)),
            "无应答须判超时"
        );
        let el = t.elapsed();
        assert!(el >= Duration::from_millis(45), "确实等待过界: {el:?}");
        assert!(el < Duration::from_secs(5), "限时等待不得挂死: {el:?}");
        // 死亡:应答发送端已弃(写线程已退)→ 即时放行(无可写)
        let (ack_tx, ack_rx2) = mpsc::channel::<()>();
        drop(ack_tx);
        assert!(
            wait_flush_ack(&ack_rx2, Duration::from_secs(30)),
            "写线程死亡即时放行"
        );
    }

    /// 墓碑 30 天 TTL 同写路径清扫:load 不清扫(写路径收口),下一次
    /// 变更触发写路径时过期墓碑扫出、新鲜保留,清扫随镜像持久。
    #[test]
    fn expired_tombstones_swept_on_write_path() {
        let dir = tempfile::tempdir().unwrap();
        let now = now_ms();
        let expired = ClipTomb {
            id: "expired".into(),
            deleted_ms: now - TOMB_TTL_MS - 86_400_000,
            deleted_by: "d".into(),
        };
        let fresh = ClipTomb {
            id: "fresh".into(),
            deleted_ms: now - 86_400_000,
            deleted_by: "d".into(),
        };
        let dump = StoreDump {
            entries: Vec::new(),
            tombstones: vec![expired, fresh.clone()],
        };
        std::fs::write(
            dir.path().join(STORE_FILE),
            serde_json::to_string(&dump).unwrap(),
        )
        .unwrap();
        let store = ClipboardStore::start(dir.path());
        assert_eq!(store.tombstones().len(), 2, "load 不清扫(写路径收口)");
        // 任一变更触发写路径 → 过期墓碑扫出
        assert!(store.upsert(&text_entry("trigger", now, "dev-a")));
        assert_eq!(
            store.tombstones(),
            vec![fresh.clone()],
            "过期墓碑扫出,新鲜保留"
        );
        store.flush();
        let reopened = ClipboardStore::start(dir.path());
        assert_eq!(reopened.tombstones(), vec![fresh], "清扫随镜像持久");
    }

    /// delete 的墓碑 vs 在场条目时刻仲裁(V4-2 T6 携带修,reconcile 全量
    /// 回放发散环收口):陈旧墓碑(早于在场条目)只录墓碑不摘条目;新鲜
    /// 墓碑(不早于条目)照常摘除;条目不在场照常录墓碑。
    #[test]
    fn stale_tomb_keeps_newer_entry_fresh_tomb_removes() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        let base = now_ms();
        let e = text_entry("revived", base + 100, "dev-a");
        assert!(store.upsert(&e));
        // 陈旧墓碑(早于条目 100ms):只录墓碑,条目保留(复活态不被抹)
        let stale = ClipTomb {
            id: e.id.clone(),
            deleted_ms: base,
            deleted_by: "dev-b".into(),
        };
        assert!(store.delete(&stale), "录墓碑 = 变更");
        assert!(store.get(&e.id).is_some(), "陈旧墓碑不得摘除较新条目");
        assert_eq!(store.tombstones(), vec![stale.clone()], "墓碑在场(压制后续迟到回灌)");
        // 同 id 更新复制迟到(不晚于墓碑)仍被压制(仲裁面只管在场摘除,
        // upsert 的 tomb_wins 面不变)
        let mut stale_copy = e.clone();
        stale_copy.last_copied_ms = base;
        assert!(!store.upsert(&stale_copy), "迟到旧复制仍被墓碑压制");
        assert!(store.get(&e.id).is_some(), "压制不摘除既存条目");
        // 新鲜墓碑(晚于条目):照常摘除
        let fresh = ClipTomb {
            id: e.id.clone(),
            deleted_ms: base + 200,
            deleted_by: "dev-b".into(),
        };
        assert!(store.delete(&fresh));
        assert!(store.get(&e.id).is_none(), "删胜摘除");
        assert_eq!(store.tombstones(), vec![fresh], "较新墓碑覆盖");
    }

    /// 孤儿缩略图差集清扫(V4-2 T6 缓债②):无引用盘上件扫除,活条目
    /// 引用件保留;目录未建 = 零孤儿零错。
    #[test]
    fn sweep_orphan_thumbs_removes_unreferenced_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        // 活条目 + 其引用 blob
        let e = text_entry("with-thumb", now_ms(), "dev-a");
        let keep = store.put_thumb(b"referenced-jpeg");
        let mut with_thumb = e.clone();
        with_thumb.thumbs = vec![keep.clone()];
        store.upsert(&with_thumb);
        // 孤儿两件:无主 put(返回引用即弃)+ 手造陌生名
        store.put_thumb(b"never-referenced");
        std::fs::write(
            dir.path().join(THUMBS_DIR).join("stranger.jpg"),
            b"orphan",
        )
        .unwrap();
        let removed = store.sweep_orphan_thumbs();
        assert_eq!(removed, 2, "恰两孤儿扫除: {removed}");
        assert!(
            dir.path().join(THUMBS_DIR).join(&keep.file).exists(),
            "活条目引用件保留"
        );
        assert_eq!(
            store.thumb_bytes(&keep).unwrap(),
            b"referenced-jpeg",
            "保留件字节完好"
        );
        // 再扫:稳态零删除(幂等)
        assert_eq!(store.sweep_orphan_thumbs(), 0, "稳态再扫零删除");
        // 目录未建的空 home:零孤儿零错
        let empty = ClipboardStore::start(tempfile::tempdir().unwrap().path());
        assert_eq!(empty.sweep_orphan_thumbs(), 0);
    }

    /// 存量迁移(终审修):旧镜像内联 imageDib 数组 → 启动载入即落 blob
    /// 换引用;字节保真(写回取面读回同字节 = paste-back 等价);flush 后
    /// 落盘镜像恒引用形态(内联数组消亡),重开仍读回同字节;孤儿清扫不
    /// 误扫迁移件(活引用面含 DIB)。
    #[test]
    fn inline_dib_migration_writes_blob_and_drops_inline() {
        let dir = tempfile::tempdir().unwrap();
        let base = now_ms();
        let dib: Vec<u8> = (0..=63u8).collect();
        // 旧形态条目手造:Inline 序列化 = 历史落盘的 `"imageDib":[…]` 数组
        let old = ClipEntry {
            id: "img-old".into(),
            is_image: true,
            total_size: dib.len() as u64,
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: base,
            origin_ms: base,
            image_dib: Some(DibBlob::Inline(dib.clone())),
            ..Default::default()
        };
        let dump = StoreDump {
            entries: vec![old],
            tombstones: Vec::new(),
        };
        let raw = serde_json::to_string(&dump).unwrap();
        assert!(
            raw.contains("\"imageDib\":["),
            "夹具须为历史内联形态: {raw}"
        );
        std::fs::write(dir.path().join(STORE_FILE), &raw).unwrap();

        let store = ClipboardStore::start(dir.path());
        let got = store.get("img-old").expect("条目载入");
        let r = match &got.image_dib {
            Some(DibBlob::Ref(r)) => r.clone(),
            other => panic!("载入迁移后须引用形态: {other:?}"),
        };
        assert!(
            dir.path().join(THUMBS_DIR).join(&r.file).exists(),
            "迁移 blob 文件在场"
        );
        assert_eq!(
            store.entry_dib_bytes(&got).unwrap(),
            dib,
            "paste-back 取面字节保真"
        );
        // 下一次去抖写持久化引用形态(load 不写,写路径收口——任一变更
        // 触发):内联数组不再落盘
        assert!(store.upsert(&text_entry("trigger", base + 1, "dev-a")));
        store.flush();
        let body = std::fs::read_to_string(dir.path().join(STORE_FILE)).unwrap();
        assert!(
            !body.contains("\"imageDib\":["),
            "落盘镜像不得再内联数组: {body}"
        );
        assert!(
            body.contains("\"imageDib\":{\"file\""),
            "落盘镜像 = 引用形态: {body}"
        );
        // 重开仍读回同字节(持久面);迁移件不被孤儿清扫误扫
        let reopened = ClipboardStore::start(dir.path());
        let got2 = reopened.get("img-old").unwrap();
        assert_eq!(reopened.entry_dib_bytes(&got2).unwrap(), dib, "重开字节保真");
        assert_eq!(reopened.sweep_orphan_thumbs(), 0, "活引用 DIB 不误扫");
    }
}
