//! 传输作业注册表 + upload/download/local_copy/remote_copy 驱动 + 速度
//! EMA + 事件节流(M3c Task 6/7/8)。
//!
//! 生命周期不变量(取消/暂停的语义钉死,改动前必读):
//!
//! - **取消 = 置 watch + abort 驱动任务**。[`Jobs::cancel`] 在同一临界区里
//!   查终态 → 发取消 watch(流内 select 感知)→ 终态落定 `cancelled` →
//!   取走 JoinHandle 并 abort——连 run_send_with 的重试循环一并杀,**绝不
//!   复活**(JoinHandle 取走后注册表不再持有任务面)。abort 与流内 select
//!   是双保险:abort 在任务挂起点立即生效,select 让取消在退避睡眠/暂停
//!   门等待中也能以干净错误收束。终态粘滞:done/failed/cancelled 一旦
//!   落定,后续 cancel/finish/翻转全部无操作(cancel 与完成竞速时先到者
//!   胜,后到者只落空,不回滚)。
//!
//! - **暂停 = 双侧共享 PauseGate**(任务注册表持一份,流进
//!   SendOptions.pause)。门在发送引擎的每波前/每条块流开启前挂起(在途
//!   写不受影响,接收侧靠 QUIC 流控背压);重试循环轮间也持同一门——
//!   **暂停期间不烧重连预算、不退避、不重打洞**;若网络失败发生时门处于
//!   暂停态(连接死于用户挂起期间,如接收端 idle 超时),该失败按暂停
//!   归因,attempt 不增(预算 re-arm),门上等恢复后按原预算重试。
//!   pause + 断链 + resume 由此收敛:恢复后既有重试循环重新打洞,接收方
//!   按 .mtdss 记录对账断点续传。可见状态随之翻转(running↔paused,事件
//!   即发),但驱动起步时若用户已暂停(queued 期 pause),状态保持
//!   paused——门会在流内生效,不会出现「状态 running 实际挂死」的假象。
//!
//! - **事件契约**:`event.transfer {id,kind,name,state,files_done,files_total,
//!   bytes_done,bytes_total,speed_bps,error?}`——状态翻转即发;进度节流
//!   ≥1s(首条进度即发,保证快传也有最早反馈;终态帧恒即发,不受节流
//!   约束)。transfer.wait 长轮询由 Notify 唤醒(enable-先于-查 的登记序
//!   防漏唤醒)。name 为任务代表名(V3-1 §6):发起端建卡算好并经
//!   ConnectRequest/OrchestrateRequest `display_name` 下发,接收端会话行
//!   非空采纳、空回退对端设备名(id 兜底;V3-6 §6-6)——发起端建卡两端
//!   同名,旧端来件不再显 id 串。
//!
//! - **持久层(v2-P2 Task 4;v3p6 §5.1-4 扩面)**:四类网络作业
//!   (upload/download/remote_copy/匿名 incoming)建卡即全字段落盘
//!   `{home}/tasks.json`(经 [`crate::taskstore::TaskStore`];编排回显/
//!   local_copy 是被动回显或本机面不持久化——记录只在发起端/本机面,
//!   spec §2)。状态翻转即时落盘,进度 ≥5s 节流且 FileDone 恒写(窗口内
//!   崩溃至多回退一个检查点,续传由对账兜底)。**终态持久上限 100**
//!   (超限按终态时刻退役最老,含 incoming;taskstore 侧收口);id 计数
//!   水位随写持久,Jobs 播种自增面(裸数字域跨会话不撞号,计划 Review
//!   Focus 4)。**内存注册表不驱逐终态(持久层即历史面)**,
//!   唯一例外(终审修复#2):clear 成功删记录 / reinitiate 摘旧翻新时,该
//!   id 的终态 live 条目同步逐出——记录已不在,live 行失去消费面(行上按
//!   钮全报「任务不存在」)。transfer.list 由持久层打底 + live 快照按 id
//!   覆盖合并;重启后非终态由 load 标 interrupted,注册表不自动复活作业
//!   (匿名卡恢复面亦然:重试轮查重恒不命中,重试 = 新卡)。
//!
//! - **清除(v2-P2 Task 7,spec §5.2「各清各的」)**:`transfer.clear` 按记
//!   录类型回收残留面——download 本地清目标目录 `.mtdss`(恒可执行,不依
//!   赖对端);upload/remote_copy(含 cancelled 终态)对端 `cleanup_outbox`
//!   回执 Ok 才删本地记录(离线失败保留可重试);done 拒清(完成行无操作
//!   入口,对端 done 记录是后续 SKIP 素材,spec 明文不动);live 态
//!   (queued/running/paused)拒清(先取消或等终态,门在空 rels 短路之前);
//!   rels 为空直接删记录(无可清面)。删除成功时同步把该 id 的终态 live
//!   条目逐出注册表(终审修复#2:行随记录走,不再幽灵至重启;live 非终
//!   态条目不经此路径)。
//!
//! - **重新发起(v2-P2 Task 6/8,spec §5.1)**:failed/interrupted 记录翻新
//!   重发(store.remove + 原参数 + 新 id),一次调用一次驱动。摘旧成功即
//!   同步逐出终态 live 行(同清除口径,终审修复#2);摘旧后重发起动失败
//!   (全源消失/未登录等)原记录回插——记录不自动删除(spec 裁定 6),
//!   不留「记录蒸发、对端残留无清除入口」的死面。upload 走本
//!   地 partial 预检(T6);**download/remote_copy = 重发编排**:orchestrate
//!   携 `old_rels = rec.rels` 给源端,源端以同一 partial 机制预检,dropped
//!   由**源端**在推流前统一清接收端残留(spec §5.1,与 upload 清理同一机
//!   制);缺失项混入 missing → 混合后果 failed(在的文件照常交付)。
//!   rec.rels 空(尚未经 job_query 回填)= 退化重发:old_rels 空 → 源端
//!   普通首发预检,行为正确只是残留清理面窄。**幂等门**:store.get 返回
//!   克隆,并发 reinitiate 可能双双过校验门——`remove` 的命中返回值是唯一
//!   原子裁决,未命中即已被并发重发摘走,按存在性报错(不造第二个并行
//!   驱动)。cancelled 的记录一律拒(仅 failed/interrupted,同 T6 门)。
//!   **收件箱 download 例外(P4a T2,spec §6.3)**:target_dir=收件箱哨兵
//!   的记录先做**重发分区**(`inbox_dest::republish_partition`:暂存记录
//!   done 未发布 → staged;缺失 → missing;已发布 → 无动作面)——
//!   republish-only(缺集空)时 **cancelled 亦放行**(republish 资格=暂存
//!   记录 done,不限显示态;P2「cancelled 拒」约束的是网络重发,本地发布
//!   经「重新发起」入口分流);**同一新 job** 承载两相([`Jobs::start_
//!   download_republish`]):republish 相(纯本地重发 fs.publish,免登录/
//!   免对端,**先于网络相落定**——发布打 published 后网络相同名件经 0x04
//!   在场查询天然 Skip,staged 件永不进接收集,Full 截断/"(1)" 改名无从
//!   触及)+ 网络相(缺失集走既有 download 编排)。翻新记录携带 rels 全集
//!   (分区语义,后续重发可再分区)。
//!
//! - **cut 收尾**:cut=true 的 upload 在驱动成功后本地 `fs::delete_paths
//!   (force=false)` 删源(回收优先,尽力而为:失败仅留痕,不翻终态);
//!   删源先于 done 落定——wait 返回 done 时删源已完成,磁盘事实与状态
//!   一致(cancel 若落在本窗口,终态由先到者定)。混合后果路径(partial
//!   预检有 missing,终态落 failed)同样删源:删源挂在驱动 Ok 之后、终态
//!   翻转之前,与终态是 done 还是 failed 无关——在的文件交付完即回收。
//!
//! - **并发面**:作业不经遗留 send 的互斥(code 2 只属遗留 send RPC);
//!   多作业并发合法。V1 已知限制:同一接收端的入件仍按常驻接收轮串行。
//!
//! - **RoundHandle/bind_incoming**:resident 接收轮与作业的双向句柄
//!   (进度入注册表 + 作业侧取消/暂停直达该轮)。Task 7 接线:resident
//!   loop 在 ConnectRequest 处装配三件套并 `bind_incoming`(仅 download
//!   作业可作绑定目标——跨设备普通作业的 id 撞号不构成绑定,防误路由);
//!   cancel/pause 直达绑定的轮,进度回调随轮进 RecvCtl。终审修复补两
//!   面绑定纪律:绑定即把作业级暂停门现值**种子**进轮门(暂停可能落在
//!   轮装配前——orchestrate/打洞/重试间隙,作业级门无消费方,不抄即
//!   静默丢失);**终态作业拒绝绑定**并驱动该轮取消 watch(取消后仍在
//!   途的来件数据不得落地)。
//!
//! - **download(Task 7)**:操作端注册 download 作业 → ctrl `orchestrate`
//!   发给源设备(to_device=自己)→ 源端起 upload 驱动(回显同一 job_id,
//!   [`Jobs::accept_orchestration`],外部 id 已存在即拒)→ ConnectRequest
//!   带 job_id 回来 → resident loop 绑定轮路由进度/取消。轮成功记落定
//!   事实(round_ok),**终局由驱动按源端作业态合流收口**(Task 8:混合
//!   后果的 failed 终因只在源端,轮先落 done 会被终态粘滞吞掉映射;源端
//!   done + 轮落定 → done,源端 failed/missing → failed);轮失败作业保
//!   持 running——源端驱动自行重试,重来的 ConnectRequest 重绑续流,终
//!   局失败由 download 驱动周期 `job_query` 探测源端作业态收口。取消 =
//!   本地照常(cancel watch + abort + 轮取消)+ 独立哨任务在 cancelled
//!   终态后 best-effort `cancel_job` 通知源端停重试(哨不经驱动任务,
//!   abort 杀不掉)。
//!   cut 收尾 = 本地 done 后对源端 ctrl `delete`(回收优先,尽力而为)。
//!   计数面:数据在远端,预扫不可为——files/bytes 总数恒 0(未知),
//!   RecvProgress 逐步填 done/bytes。查询持续不可达超
//!   [`SOURCE_POLL_FAIL_BOUND`] 亦按失败收口(对端真下线不悬挂)。
//!   **rels 回填(Task 8,spec §4.1)**:源端回显 upload 驱动的预扫 rel 全
//!   集随 JobQueryResponse.rels 回带,操作端轮询处非空即写回 store
//!   ([`JobCore::backfill_rels`])——重发 diff 的「全集」原料;回填前的
//!   空集是 spec 明文的退化可接受面(行为正确,残留清理面窄)。
//!
//! - **local_copy(Task 7;M4b 移交债①策略化)**:本机复制(spawn_blocking
//!   跑 `fs::copy_paths_with`,cut=false)或移动快路(`fs::move_entries_
//!   with` 逐顶层条目 rename,cut=true;文件覆盖语义、目录撞名逐对失败),
//!   冲突策略(skip/overwrite)与传输面同口径经 RPC 下发进驱动——同设备
//!   复制不再有「35s RPC 同步等待」的旧脸面,作业卡/取消/暂停全量可用。
//!   纯本地操作不要求登录;fs 层无逐字节进度,作业卡以预扫计数呈现,完成
//!   时一次性补齐 done/bytes;策略 skip 命中数落 `JobSnap.skipped`(各
//!   kind 缺省 0),事件与快照同带。
//!
//! - **remote_copy(Task 8)**:操作端 X 编排**两台远端设备间**的直传
//!   (from 源 → to 目标;数据不经 X 落地,X home 无传输数据)。预扫(from
//!   端逐源 stat × to 端目标目录 list;目录缺失 = 无冲突,列表截断按顶层
//!   可见集比对 + 警示;命中同名仅留痕,策略以调用方下发表为准)→
//!   orchestrate 发给 **from 设备**(其起回显 job_id 的 upload 驱动,
//!   ConnectRequest 定向 to)→ 本端卡片 1.5s 轮询 from 端 job_query 至终态
//!   并即时映射——done 无宽限窗(X 无本机数据面,from 发完 = to 已收口,
//!   与 download 的收端时差语义不同);failed/cancelled/missing 同 download
//!   口径,查询持续不可达超 [`SOURCE_POLL_FAIL_BOUND`](60s)亦按失败收口
//!   ——对端真下线不悬挂(单次瞬时失败不计,任一成功查询归零,取消不受
//!   此界约束)。cut 收尾 = done 后对 from 端 ctrl delete(回收优先,尽力
//!   而为);
//!   cancel = 本地终态 + 独立哨 cancel_job 发 from(哨不受驱动 abort 影响,
//!   同 download)。暂停面缺位(本机无数据流,门无消费方):set_paused 对
//!   remote_copy 直接拒,防「状态 paused 实际在传」假象。id 命名空间沿
//!   download 口径(`<本机 device_id>:<序号>`,回显键与 from 端自增面/其他
//!   操作端永不撞号)。计数面:数据在远端两端之间,预扫不可为——files/
//!   bytes 总数恒 0(未知)。已知 V1 限制:冲突策略顶层粒度,嵌套同名交
//!   接收端引擎安全网。重发与 rels 回填同 download 口径(见「重新发起」
//!   与 download 节;X 的 rec.rels 经轮询 from 端回带写回)。
//!
//! - **匿名 incoming 卡(Task 7)**:ConnectRequest 不带 job_id(legacy
//!   send / 对端无任务面)→ resident loop 注册 kind="incoming" 的匿名卡
//!   并绑定轮——每笔传输都有可见卡片。轮失败即落 failed(源端重试会起新
//!   卡),轮成功落 done。

use crate::ctrl::CtrlErr;
use crate::state::DaemonState;
use crate::taskstore::{TaskRec, TaskStore};
use mtdss_core::protocol::manifest::SourceFile;
use mtdss_core::transport::intake::TransferPolicy;
use mtdss_core::transport::transfer::{PauseGate, RecvProgress, SendProgress};
use mtdss_ipc::EventFrame;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{watch, Notify};
// fd 桥面(v2-P3 T4 起):fdpass 通道与 fd 类型仅 unix;Windows 编译单元
// 整体缺席(SourceResolver 走占位实现,见下方)
#[cfg(unix)]
use mtdss_ipc::fdpass::{
    FdMsg, FdMsgHandler, FdReply, KIND_ACK, KIND_DEST_QUERY, KIND_PHOTO_EXPORT, KIND_PHOTO_LIST,
    KIND_PUBLISH_RESULT, KIND_RENDITION_DATA, KIND_SEEK_FD, KIND_SERVE_DELETE, KIND_SERVE_EXPORT,
    KIND_SERVE_LIST, KIND_SOURCE_FD, KIND_THUMB_DATA,
};
#[cfg(unix)]
use serde_json::Value;
#[cfg(unix)]
use std::future::Future;
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::pin::Pin;
#[cfg(unix)]
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

/// 事件方法名:作业状态翻转(立即)与节流进度(≥1s;r70s:400ms→1s,App 事件消费压垮→断连→发布事件丢失的洪峰减半)。
pub(crate) const EV_TRANSFER: &str = "event.transfer";
/// 进度事件最小间隔(节流):进度帧两两间隔不得小于它;状态翻转帧不受限。
/// jobs 的 transfer 进度与 update.rs 的下载进度共用同一口径。
pub(crate) const PROGRESS_EVENT_MIN_GAP: Duration = Duration::from_millis(1000);
/// 速度 EMA 采样窗口(毫秒)。
const SPEED_WINDOW_MS: u64 = 5_000;
/// 速度采样保留上限(窗口过滤之外的无界硬帽,防长跑作业样本无界增长)。
const SPEED_SAMPLE_CAP: usize = 256;
/// 策略上限(全局约束):skip+overwrite 合计条数。
pub(crate) const POLICY_MAX_ENTRIES: usize = 2048;
/// 策略上限(全局约束):单条字节数。
pub(crate) const POLICY_MAX_ENTRY_BYTES: usize = 4096;
/// bridge 上行条目数上限(护栏,v2-P3 T4 评审 Important#1):当前实现为
/// 「驱动源表整表持有逐文件 fd」(懒逐文件请求,表存活至 hash+send
/// 收尾,见 [`SourceResolver`] 文档)——条目数即峰值句柄数,而 Android
/// 进程 fd 软限 1024,扣除基线 socket/文件句柄与并发 try_clone 副本
/// 余量后取 512。超限在 [`Jobs::start_upload_bridge`] 入口即拒(可读
/// 错误指向分批发送),防 EMFILE 在 resolve 处暴露成「源不可用: 等待
/// App 应答超时」的误诊(重试必然再败)。这是 spec §5.2「惰性按需
/// fd……免大目录句柄耗尽」意图的入口级护栏;真·窗口化(逐文件释放/
/// 重试轮内重解析)开跟进票:T9/T11 实机大目录验证后 P4 收敛。
pub(crate) const MAX_BRIDGE_ITEMS: usize = 512;
/// 源端作业态查询持续失败的上界(download/remote_copy 两驱动共用,评审
/// Important:轮询缝查询失败原为无限重试——A 中途下线会让操作端卡片永远
/// running,只有用户取消能救)。连续查询不可达(打洞失败/对端掉线)超过
/// 它 → 本端卡片失败收口,文案可行动(可重试)。单次瞬时失败不烧计数:
/// 任一成功查询即归零;取消走 waiter 臂/任务 abort,即时胜出不受此界约束。
/// 60s ≈ 若干次打洞尝试的自然上界,把「偶发断链」与「真下线」分开。
const SOURCE_POLL_FAIL_BOUND: Duration = Duration::from_secs(60);
/// 事件方法名:bridge 上行逐文件请求源 fd(v2-P3 T4;参数面钉死
/// `{"request_id":u64,"ref":str}`;登记先于广播、request_id 单调、
/// oneshot 有界等待——收件侧 0x04/0x05(DestQueries)沿本模式)。
#[cfg(unix)]
pub(crate) const EV_REQUEST_SOURCE: &str = "fs.request_source";
/// resolve 的应答等待上限(默认 10s):App 端打开 SAF fd(可能触达用户
/// 可见的授权面)的人机时延上界;超窗即「源不可用」收口,不悬挂。
#[cfg(unix)]
pub(crate) const REQUEST_SOURCE_TIMEOUT: Duration = Duration::from_secs(10);
/// 超时常量的测试注入缝(MTDSS_TEST_* 家族口径,构造期一次读定):
/// `MTDSS_TEST_REQUEST_SOURCE_TIMEOUT_MS` = 毫秒值(e2e 注入小值,不真等
/// 10s)。非法值回默认。
#[cfg(unix)]
fn request_source_timeout() -> Duration {
    std::env::var("MTDSS_TEST_REQUEST_SOURCE_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(REQUEST_SOURCE_TIMEOUT, Duration::from_millis)
}
/// 事件方法名:可 seek fd 源请求(V4-1 T8;参数面钉死
/// `{"request_id":u64,"path":str}`,path = 完整 vpath——`/照片图库` 前缀
/// = MediaStore 臂、其余 = SAF 服务桥根 vpath)。App 经 fdpass `0x0D
/// seek_fd` 回 fd;登记先于广播、request_id 单调、oneshot 有界等待——
/// SourceResolver 同纪律。事件面 cfg(unix)(fd 交付面随 fdpass 通道,
/// Windows 编译单元整体缺席)。
#[cfg(unix)]
pub(crate) const EV_REQUEST_SEEK: &str = "fs.request_seek";
/// seek 源应答等待上限(默认 10s,与 request_source 同窗——同一 App 侧
/// openFileDescriptor 机制;超窗即 Err,读面落「导出再读」回退)。
#[cfg(unix)]
pub(crate) const SEEK_SOURCE_TIMEOUT: Duration = Duration::from_secs(10);
/// seek 等待窗的测试注入缝(`MTDSS_TEST_SEEK_TIMEOUT_MS`,构造期一次读定;
/// e2e/回退用例注入小值,不真等 10s)。非法值回默认。
#[cfg(unix)]
fn seek_source_timeout() -> Duration {
    std::env::var("MTDSS_TEST_SEEK_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(SEEK_SOURCE_TIMEOUT, Duration::from_millis)
}
/// 事件方法名:缩略图请求(V4-1 T9;参数面钉死
/// `{"request_id":u64,"path":str,"w":u64}`,path = 完整 vpath——`/照片图库`
/// 前缀 = MediaStore 臂、其余 = SAF 服务桥根 vpath,w = 请求宽,调用方
/// (thumb 引擎面)已钳制)。App 生成 JPEG 落 `{home}/thumb-serve/` 经
/// fdpass `0x0B thumb_data` 回路径;登记先于广播、request_id 单调、
/// oneshot 有界等待——SeekBridge/PhotoBridge 同纪律。事件面 cfg(unix)
/// (fdpass 通道面,Windows 编译单元整体缺席)。
#[cfg(unix)]
pub(crate) const EV_REQUEST_THUMB: &str = "fs.request_thumb";
/// thumb 应答等待上限(默认 10s,与 seek 源/request_source 同窗——同一
/// App 侧解码+落盘机制;超窗即 Err,thumb 面落既有回退)。
#[cfg(unix)]
pub(crate) const THUMB_BRIDGE_TIMEOUT: Duration = Duration::from_secs(10);
/// thumb 等待窗的测试注入缝(`MTDSS_TEST_THUMB_TIMEOUT_MS`,构造期一次读定;
/// e2e/回退用例注入小值,不真等 10s)。非法值回默认(家族前缀:
/// MTDSS_TEST_SEEK/SERVE_TIMEOUT_MS 同形)。
#[cfg(unix)]
fn thumb_bridge_timeout() -> Duration {
    std::env::var("MTDSS_TEST_THUMB_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(THUMB_BRIDGE_TIMEOUT, Duration::from_millis)
}
/// 事件方法名:转码会话开启请求(V4-1 T13;参数面钉死
/// `{"path":str,"request_id":u64,"start_at":u64}`,path = 完整 vpath
/// (`/照片图库` 前缀 = MediaStore 臂、其余 = SAF 服务桥根 vpath,App 侧
/// 与 seek/thumb 桥同源分流),start_at = 起点毫秒(0 = 从头;seek =
/// 「起点段」重开会话的原料,App 侧就近关键帧落地)。App 受理后经 fdpass
/// `0x0C rendition_data` 回 `{ok, request_id}`(拒答 `{error, ok:false}`),
/// 管线产段即回 `{index, ok, path, request_id}` 段路径回告。事件面
/// cfg(unix)(fdpass 通道面,Windows 编译单元整体缺席)。
#[cfg(unix)]
pub(crate) const EV_RENDITION_OPEN: &str = "fs.rendition_open";
/// 事件方法名:转码会话取消(V4-1 T13;参数面钉死
/// `{"request_id":u64,"session":u64}`,session = 开启时的 request_id
/// (App 侧会话键)。App 停管线 + 清段文件后回 `{ok, request_id}`;未知
/// session 幂等照成(daemon 侧 cancel 同幂等语义)。事件面 cfg(unix)。
#[cfg(unix)]
pub(crate) const EV_RENDITION_CANCEL: &str = "fs.rendition_cancel";
/// rendition open 应答等待上限(默认 10s,seek/thumb 同窗——App 侧源
/// 解析(SAF 树下钻)的 IO 上界;真管线启动在回执**之后**异步进行,不占
/// 本窗;超窗即 Err → 工厂落 None → open 回 unsupported → 查看端回退
/// 原流+海报)。
#[cfg(unix)]
pub(crate) const RENDITION_BRIDGE_TIMEOUT: Duration = Duration::from_secs(10);
/// rendition 等待窗的测试注入缝(`MTDSS_TEST_RENDITION_TIMEOUT_MS`,构造
/// 期一次读定;e2e 用例注入小值,不真等 10s。家族前缀:
/// MTDSS_TEST_SEEK/THUMB_TIMEOUT_MS 同形)。非法值回默认。
#[cfg(unix)]
fn rendition_bridge_timeout() -> Duration {
    std::env::var("MTDSS_TEST_RENDITION_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(RENDITION_BRIDGE_TIMEOUT, Duration::from_millis)
}
/// 事件方法名:收件箱终件在场查询(F7 修复;参数面钉死
/// `{"request_id":u64,"rel":str,"size":u64}`)。记录面只证明「曾收完」,在场与否由 App 查
/// MediaStore 真实行回答(fdpass `0x04 dest_query`);**P4a 起 id 计数器与
/// 0x05 发布应答共用**(spec §6.5:单计数单通道无错路)。事件面 cfg 无关
/// (查询不触 fd,Windows host 单测与正式面同一路径)。
pub(crate) const EV_QUERY_DEST: &str = "fs.query_dest";
/// query_dest 的应答等待上限(默认 3s):对账路径的在场查询无用户交互面
/// (纯 MediaStore 行查询),须显著快于发布的 30s IO 窗。
pub(crate) const QUERY_DEST_TIMEOUT: Duration = Duration::from_secs(3);
/// 超时常量的测试注入缝(MTDSS_TEST_* 家族口径):
/// `MTDSS_TEST_QUERY_DEST_TIMEOUT_MS` = 毫秒值。
fn query_dest_timeout() -> Duration {
    std::env::var("MTDSS_TEST_QUERY_DEST_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(QUERY_DEST_TIMEOUT, Duration::from_millis)
}
/// 事件方法名:收件发布请求(P4a,spec §3.2;参数面钉死
/// `{"request_id":u64,"rel":str,"staging_path":str,"size":u64}`——rel =
/// 记录 final_rel,发布名与 0x04 键同源,§6.4)。daemon finalize 成功后经
/// 发布协调器广播,App 执行 MediaStore 发布后经 fdpass `0x05
/// publish_result` 回话。
pub(crate) const EV_PUBLISH: &str = "fs.publish";
/// 事件方法名:目录行公开区建目录请求(V3-3 返工波 4 X6 修复轮;参数面
/// `{"request_id":u64,"rel":str}`,rel 尾 `/` = 目录行)。InboxDestIo
/// 收含空目录传输时广播,App 于**公开收件箱**建目录(Android=SAF
/// createDirectory 逐段于发布树;iOS=Documents/MTDSS 下 create_dir_all)
/// 后经 fdpass `0x05 publish_result` 回话——应答通道与 fs.publish 共用
/// (§6.5 单计数单通道);**不经暂存/发布管线**(目录无 .part/无记录,
/// 旧实现落私有暂存区永不发布、永不清理,评审 Important)。
pub(crate) const EV_ENSURE_DIR: &str = "fs.ensure_dir";
/// 建目录应答等待上限:SAF createDirectory / FileManager createDirectory
/// 毫秒级操作,预算只覆盖进程调度与 SAF 树逐段查询链路;显著小于发布的
/// 30s IO 窗(无拷贝字节)。
const ENSURE_DIR_TIMEOUT: Duration = Duration::from_secs(10);
/// 建目录超时的测试注入缝(同 [`query_dest_timeout`] 口径):
/// `MTDSS_TEST_ENSURE_DIR_TIMEOUT_MS` = 毫秒值。
fn ensure_dir_timeout() -> Duration {
    std::env::var("MTDSS_TEST_ENSURE_DIR_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(ENSURE_DIR_TIMEOUT, Duration::from_millis)
}
/// 发布应答等待上限的**基值**:App 侧 insert+流拷贝+揭开 的 IO 上界
/// (大文件拷贝,远长于 0x04 的 3s 纯查询窗);超窗即「保存失败」收口,
/// 暂存保留待重试(§4)。正式超时按尺寸在基值上加算
/// ([`publish_timeout_for_size`],终审 I-1)。
pub(crate) const PUBLISH_TIMEOUT: Duration = Duration::from_secs(30);
/// 发布超时的尺寸附加基数:每 10MB 加 1s(终审 I-1 缓解)。30s 固定墙钟
/// 对多 GB 拷贝必超时——文件实际在场、0x05 迟到被拒收,republish 缺省
/// overwrite 重拷再超时的永久「保存失败」环。MIX 3 级媒体拷贝实测吞吐
/// ~100-200MB/s,每 10MB 1s 预留 ≥10 倍余量(1GB≈+100s≈130s,4GB≈430s);
/// 小文件仍走 30s 基值口径。
const PUBLISH_TIMEOUT_PER_10MB: u64 = 10 * 1024 * 1024;

/// 发布应答等待上限的尺寸感知基线(纯函数,单测钉下界):
/// `PUBLISH_TIMEOUT + size/10MB` 秒。
fn publish_timeout_for_size(size: u64) -> Duration {
    PUBLISH_TIMEOUT + Duration::from_secs(size / PUBLISH_TIMEOUT_PER_10MB)
}

/// 发布超时的测试注入缝(同 [`query_dest_timeout`] 口径):
/// `MTDSS_TEST_PUBLISH_TIMEOUT_MS` = 毫秒值,语义保持**整体覆盖**(含
/// 尺寸附加项:注入即恒定,不随 size 放大);None = 无注入,逐文件按
/// 尺寸感知基线计算。构造期一次读定([`DestQueries`] 持有)。
fn publish_timeout_override() -> Option<Duration> {
    std::env::var("MTDSS_TEST_PUBLISH_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis)
}
/// 持久层进度回写最小间隔(节流,spec §4.1):进度两两落盘间隔不得小于它;
/// 状态翻转与 FileDone 不受限(即时落盘)。窗口内崩溃至多回退到上个检查点
/// 的进度,续传由对账兜底,无数据损坏。与 1s 事件节流分开:落盘成本
/// (临时件+fsync+rename)高一个量级,5s 足够中断面新鲜。
const STORE_WRITE_MIN_GAP: Duration = Duration::from_secs(5);

/// 是否终态(粘滞:落定后任何再翻转无操作)。
/// 终态平均速度(2026-12-03 field 二修:分母改为「仅传输时长」)。
/// 旧口径 bytes_done/(finished-created) 含排队/打洞/扫描全等待——
/// 均速被稀释显示偏慢(用户实机:传输中几百 KB/s,完成后显示仅几 MB/s
/// 且远低于实际吞吐)。新口径:分母取 first_byte_ms(首字节到达)到
/// finished 的时长;first_byte 缺席(零字节卡)回退旧口径。
pub(crate) fn rec_avg_bps(r: &TaskRec) -> Option<u64> {
    let finished = r.finished_ms?;
    let start = r.first_byte_ms.unwrap_or(r.created_ms);
    let bps = (finished > start).then(|| r.bytes_done * 1000 / (finished - start));
    // 诊断(field:均速口径验证——首次字节/建卡/终态三时刻 + 结果)
    tracing::debug!(
        id = %r.id,
        bytes = r.bytes_done,
        created_ms = r.created_ms,
        first_byte_ms = ?r.first_byte_ms,
        finished_ms = finished,
        avg_bps = ?bps,
        "终态均速诊断"
    );
    bps
}

fn is_terminal_state(s: &str) -> bool {
    matches!(s, "done" | "failed" | "cancelled")
}

/// download dir 的收件箱哨兵放行(v2-P3 T6;iOS 对齐 2026-11-26):移动端
/// 家族 = android + ios(收件箱是移动端目的地形态,与 lib.rs `inbox_publish`
/// 同门——iOS 接收侧哨兵路由早通,RPC 预检门漏了对齐:快捷目录/混合页
/// 远端下载恒「dir 非法」,field r48 #2 根因);桌面恒 false——防串台守卫
/// (契约 golden transfer.start.download-inbox 钉死桌面拒收形态)。纯函数
/// + cfg! 注入,宿主单测覆盖双臂,调用点无 cfg 分叉。
fn inbox_dir_ok(dir: &str) -> bool {
    inbox_sentinel_dir_ok(cfg!(any(target_os = "android", target_os = "ios")), dir)
}

/// 纯判定:移动端家族且 dir = 收件箱哨兵字面(大小写敏感,路径形不收)。
fn inbox_sentinel_dir_ok(mobile: bool, dir: &str) -> bool {
    mobile && dir == mtdss_core::transport::intake::INBOX_SENTINEL
}

/// 毒锁恢复取锁(M4a-2):std Mutex 在持锁 panic 后永久 PoisonError,旧
/// `.lock().unwrap()` 会把一次 panic 放大成该锁所有后续使用方全部 panic
/// (守护进程连锁崩)。此处 Err(poisoned) → `into_inner()` 取回数据照常
/// 读写——毒化只说明持锁段被打断,数据结构本身未坏(本模块临界区均为
/// 毫秒级简单字段改写)。jobs.rs 定义,flow.rs(SendTracker)复用。
pub(crate) fn lock_ok<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// id 排序键(snapshot 与 transfer.list 持久+live 合并后的统一排序共用):
/// 裸数字 id 即数字本身;命名空间 id(`<dev>:<seq>`)取末段冒号后的序号
/// ——两型同一排序面。解析失败的畸形 id 排末尾(防御,不 panic)。
pub(crate) fn job_seq(id: &str) -> u64 {
    id.rsplit(':')
        .next()
        .unwrap_or(id)
        .parse::<u64>()
        .unwrap_or(u64::MAX)
}

/// 当前时刻的 epoch 毫秒(任务记录时间戳;时钟异常回退取 0,尽力而为)。
fn epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 任务代表名(两端同源,V3-1 §6):单文件=本名(末段);单目录=顶层目录
/// 名(末段,尾随分隔符先剥);多项=「首项名 等 N 项」(N=输入条目数,
/// ≥2 项起才带后缀)。末段统一按双分隔符取(本地/远端/bridge rel 三型
/// 路径同权);剥后无末段的病态输入(全分隔符)回退空串——UI 对空名回退
/// 显示 id,无害。小纯函数,单测钉死三形态。发起端建卡时算好写
/// TaskRec.name,并随 ConnectRequest/OrchestrateRequest `display_name`
/// 下发;接收端非空取之,空回退现状——两端同名。
pub(crate) fn representative_name(first: &str, total: usize) -> String {
    // 末段:尾随分隔符剥净(单目录输入 `C:\x\备份\` 同样取「备份」)后按
    // 双分隔符取末段;全分隔符等病态输入末段为空串——UI 对空名回退显示
    // id,无害。
    let base = first.trim_end_matches(['/', '\\']);
    let base = base.rsplit(['/', '\\']).next().unwrap_or(base);
    // 多项(≥2 项起)补「等 N 项」后缀,N = 输入条目数
    if total >= 2 {
        format!("{base} 等 {total} 项")
    } else {
        base.to_string()
    }
}

/// 策略上限校验(全局约束:合计 ≤2048 条、单条 ≤4096 字节);upload/
/// download 起作业与 ctrl copy/move RPC(api.rs)共用同一校验面。
pub(crate) fn check_policy_limits(policy: &TransferPolicy) -> Result<(), String> {
    if policy.skip.len() + policy.overwrite.len() > POLICY_MAX_ENTRIES {
        return Err(format!(
            "策略超限:skip+overwrite 合计 {} 条 > 上限 {POLICY_MAX_ENTRIES}",
            policy.skip.len() + policy.overwrite.len()
        ));
    }
    for e in policy.skip.iter().chain(policy.overwrite.iter()) {
        if e.len() > POLICY_MAX_ENTRY_BYTES {
            return Err(format!(
                "策略条目超长: {} 字节 > 上限 {POLICY_MAX_ENTRY_BYTES}",
                e.len()
            ));
        }
    }
    Ok(())
}

// ---------- 清除(transfer.clear,spec §5.2) ----------

/// 清除错误(transfer.clear,spec §5.2):离线可重试,其余业务失败。
#[derive(Debug)]
pub(crate) enum ClearErr {
    /// 对端离线(upload/remote_copy 的残留清理无法送达):任务保留可重试。
    PeerOffline(String),
    /// 其余失败(不存在/done 拒清/对端错误/本地面失败):任务同样保留。
    Other(String),
}

impl ClearErr {
    /// RPC 码位映射(收口处,api 层照此翻 RpcError):离线 3(与 CtrlErr
    /// 同用「设备离线」既有码位),其余 1。
    pub(crate) fn rpc(&self) -> (i64, String) {
        const RPC_PEER_OFFLINE: i64 = 3;
        match self {
            ClearErr::PeerOffline(m) => (RPC_PEER_OFFLINE, m.clone()),
            ClearErr::Other(m) => (1, m.clone()),
        }
    }
}

// ---------- 注册表 ----------

/// 非终态作业计数面(Task 13,托盘 tooltip 数据源):原子计数 + watch 广播。
/// 建队 +1(JobCore::new)、终态落定 -1(transition 终态分支;终态粘滞保证
/// 不重复扣)。watch 供托盘线程同步轮询(与 login watch 同一样板)。
struct CountWatch {
    tx: tokio::sync::watch::Sender<usize>,
    n: std::sync::atomic::AtomicUsize,
}

impl CountWatch {
    fn new() -> Self {
        Self {
            tx: watch::channel(0).0,
            n: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// 增减计数并广播(+1 建队 / -1 终态;无接收者时静默丢弃)。增减与
    /// 建队/终态严格配对,不会下溢。
    fn bump(&self, d: isize) {
        let n = if d >= 0 {
            self.n.fetch_add(d as usize, Ordering::Relaxed) + d as usize
        } else {
            self.n.fetch_sub((-d) as usize, Ordering::Relaxed) - (-d) as usize
        };
        let _ = self.tx.send(n);
    }
}

/// 传输作业注册表:id 单调分配(u64 计数,字符串对外),map 持全部作业
/// ——内存面不驱逐终态(持久层即历史面,见模块文档持久层节;唯一例外 [`Jobs::evict_terminal`]:清除/重发摘记录时同步摘终态条
/// 目);历史行的可见性由 transfer.list 的持久+live 合并承载。
/// 键空间(Task 7 修复):upload/local_copy/incoming 用裸数字自增 id;
/// **download 用 `<本机 device_id>:<序号>` 命名空间**——下载 id 会经
/// orchestrate 回显进源端注册表并复用为 bind 键,嵌操作端 id 后与源端
/// 自增面/其他操作端永不撞号(评审 Critical#1)。
pub(crate) struct Jobs {
    next_id: AtomicU64,
    map: Mutex<HashMap<String, JobHandle>>,
    /// 非终态作业计数 watch(Task 13):托盘 tooltip「N 个传输中」。
    count: Arc<CountWatch>,
    /// bridge 源解析器(v2-P3 T4):upload 驱动(逐文件 request_source)
    /// 与 fdpass 服务端(0x01 交付)两方共用。
    sources: Arc<SourceResolver>,
    /// 收件目的地查询/发布解析器(P4a):InboxDestIo 的 final_state 在场
    /// 查询(0x04)、发布协调器(0x05)与 fdpass 服务端三方共用——统一
    /// id 计数器 + 查询通道(spec §6.5;v2-P3 的 DestResolver/0x02 通道已
    /// 随收件 fd 桥退役)。
    queries: Arc<DestQueries>,
    /// seek 源桥(V4-1 T8):preview 读面(fs.request_seek)与 fdpass
    /// 服务端(0x0D 交付)两方共用;单实例单计数器(fdpass 通道纪律,
    /// 见 SeekBridge 注)。
    seek: Arc<SeekBridge>,
    /// 缩略图桥(V4-1 T9):thumb 引擎面(fs.request_thumb)与 fdpass
    /// 服务端(0x0B 交付)两方共用;单实例单计数器(fdpass 通道纪律,
    /// 见 ThumbBridge 注)。
    thumb: Arc<ThumbBridge>,
    /// 转码控制桥(V4-1 T13):rendition 工厂缝(fs.rendition_open/cancel)
    /// 与 fdpass 服务端(0x0C 交付)两方共用;单实例单计数器(fdpass 通道
    /// 纪律,见 RenditionBridge 注)。读取面全 unix 门(工厂装配/fdpass
    /// 分派),Windows 编译单元仅构造(占位桥)。
    #[cfg_attr(not(unix), allow(dead_code))]
    rendition: Arc<RenditionBridge>,
    /// 同作业接收轮串行锁表(V3-6 接收轮并发化):键 = (job_id, from)。
    /// hub.fallback_lock 同款房风——缺失即建,取 Arc 即放(锁表短临界
    /// 区),锁本体由接收轮任务以 tokio Mutex 跨 await 持有;表项不回收
    /// (会话级键量 = 来件作业量,无界之忧不存在)。消费方
    /// [`Jobs::recv_round_lock`],语义注记见彼处。
    round_locks: std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

/// 注册表条目:核心状态(快照/事件/唤醒)+ 控制面(暂停门/取消 watch/
/// 驱动任务)+ 接收轮槽位(Task 7)。
struct JobHandle {
    core: Arc<JobCore>,
    pause: Arc<PauseGate>,
    cancel_tx: watch::Sender<bool>,
    /// 驱动任务句柄:cancel 取走并 abort(取走即注册表不再持任务面,
    /// 不复活);自然结束后留在槽内(abort 对已完成任务是 no-op)。
    task: Mutex<Option<JoinHandle<()>>>,
    /// resident 接收轮双向句柄槽位(Task 7 接线;cancel/pause 已直达)。
    round: Mutex<Option<RoundHandle>>,
}

/// resident 接收轮与作业的双向句柄(Task 7 download 侧接线;签名钉死)。
pub(crate) struct RoundHandle {
    /// 该轮的取消开关(resident loop 在轮内 select 它)。
    pub cancel: watch::Sender<bool>,
    /// 该轮的暂停门(接收主循环挂起,发送端被 QUIC 流控背压)。
    pub pause: Arc<PauseGate>,
    /// 进度回调(RecvProgress → 注册表):resident loop 装配进 RecvCtl,
    /// 注册表经 [`Jobs::track_recv`] 聚合。
    pub progress: Arc<dyn Fn(&RecvProgress<'_>) + Send + Sync>,
}

/// `bind_incoming` 结果(终审修复):三分支让 resident loop 区分「未命中
/// 降级匿名卡」与「终态拒绝弃轮」——旧 bool 面把两者压成同一值,取消后
/// 在途的来件会被降级匿名卡照常收下(已取消下载的数据落地)。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BindOutcome {
    /// 占槽成功;作业级暂停门现值已抄进轮门(轮装配前的暂停不丢)。
    Bound,
    /// 作业存在、种类相符但已终态:该轮取消 watch 已被驱动,调用方弃轮。
    RefusedTerminal,
    /// 无此作业或种类不符(降级匿名卡)。
    Miss,
}

/// 作业快照(transfer.list 的数据源;字段钉死,Task 7/8/11/12 消费)。
pub(crate) struct JobSnap {
    pub id: String,
    pub kind: &'static str,
    /// 显示名(首项末段名;UI 任务名列,spec §7.2)。
    pub name: String,
    pub state: String,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub speed_bps: u64,
    /// 策略 skip 命中数(M4b 移交债①,local_copy 驱动回填;各 kind 缺省
    /// 0——传输面 skip 文件按 FileDone 计入 done,不重复计数)。
    pub skipped: u64,
    /// 中继兜底标记(v2-P1c T5):传输走了服务端中继即 true(兜底生效恰
    /// 一次回填;直连恒 false)。
    pub relay: bool,
    pub src: String,
    pub dst: String,
    pub error: Option<String>,
    /// 建卡时刻(epoch 毫秒;2026-11-16 抽屉「最新在上」真序键——job_seq
    /// 跨命名空间不可比,重启加载历史时收件卡水位计数恒压发起端序号)。
    /// session 卡(无持久记录)None → list 排序按最新置尾、UI 反转置顶。
    pub created_ms: Option<u64>,
    /// 传输相位(2026-12-03 field B:running 态细分,UI 可区分「准备中」
    /// vs「传输中」)。false = 排队/打洞/扫描(无字节流);true = 字节
    /// 在途。终态恒 true(到达终态前必有字节,零字节卡 false 无感)。
    pub transferring: bool,
}

/// 驱动起步前的作业静态面(构造期一次定形:预扫计数与展示字段)。
struct JobMeta {
    files_total: u64,
    bytes_total: u64,
    /// rel → 字节(FileDone 无总量信息时补齐 done=total,让 skip 文件也
    /// 计满字节;来源 = 预扫 local_tree_rels)。
    rel_sizes: HashMap<String, u64>,
    /// 预扫 rel 全集(v2-P2 Task 4:建卡落盘的重发原料,重发时 diff
    /// 「消失的文件」;download/remote_copy 预扫不可为,建卡为空,待
    /// Task 8 job_query 回填)。
    rels: Vec<String>,
    /// 显示名(首项末段名)。
    name: String,
    src: String,
    dst: String,
    /// 来源端作业 id(spec §7-3 重试轮幂等键):ConnectRequest 的 job_id
    /// (发送端自身裸数字作业 id);与 `src`(来源设备)双键查重——重试
    /// 轮命中非终态 incoming 卡即复用([`Jobs::find_live_incoming`]),不再
    /// 叠卡。空 = legacy/未知(查询恒不命中,行为同现状)。仅 incoming 建
    /// 卡路径写入,其余 kind 恒空。
    src_job: String,
}

/// 发布相位(P4a,spec §6.1):收件箱轮 Ok 落定后、发布协调器驱动的
/// 「保存中→发布确认→终态」状态面。与 `round_ok` 同锁改写
/// ([`JobCore::mark_round_publishing`]:两读之间不出现「轮已落定而发布
/// 未开窗」的假 NotApplicable 窗)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PublishPhase {
    /// 未涉及发布(桌面轮/收件箱轮无待发布件):终态合成不受发布门约束,
    /// 既有行为零变化。
    NotApplicable,
    /// 协调器在途(任务态 `publishing` = 保存中):done 合成等待发布落定,
    /// download 的 10s 宽限只作用于网络相、不得侵入本窗(§6.1)。
    Pending,
    /// 已落定:全发布成功(true,done 合成放行)/有失败(false——协调器
    /// 已直接落 failed「保存失败(N 项)」,卡片终态粘滞)。
    Settled(bool),
}

/// 单作业可变状态(锁内持改;进度回调/控制面/驱动收尾三方共用此锁,
/// 所有操作毫秒级,无长阻塞)。
struct JobMut {
    state: String,
    /// 已完整落盘的 rel(发送侧 FileDone;skip 文件接收端也回 FileDone)。
    done: HashSet<String>,
    /// rel → (done, total):done 跨轮取最大值(与 SendTracker 同口径)。
    file_bytes: HashMap<String, (u64, u64)>,
    /// 速度采样 (ms since started, 累计字节)。
    samples: Vec<(u64, u64)>,
    /// 进度显示面下限(续传种子,v3p6 Task 11,spec §7-4「续传进度语义」):
    /// 重试轮新建卡从同键前代卡的中断断面播种(store 断面 + 进程内前代卡
    /// 逐文件移植,见 [`Jobs::failed_incoming_progress`] 与
    /// [`JobCore::seed_progress`])——「失败/重启 → 新卡」不再从 0 起显,
    /// 卡片/事件/UI 三面同取 max(种子, 本卡实计),跨轮累计口径。种子只
    /// 托显示面,不改账面(file_bytes/done 仍由引擎事件逐步填;引擎 Resume
    /// 初值即已收字节,事件短暂低于种子——落盘位图滞后事件面 ≤2s 的窗—
    /// 时显示面被下限托住,跨轮序列单调不回落)。
    landed_base: u64,
    files_done_base: u64,
    /// 总量下限(R4k):download 起卡只有路径无尺寸,meta.bytes_total 恒
    /// 0(快照恒 0 → 进度条恒空的根因)。发起侧已知精确总量时(粘贴
    /// claim 的大小表)经 [`JobCore::seed_total_floor`] 回填,快照取
    /// max(meta, floor)——meta 不可变纪律不破(与 landed_base 同面)。
    total_floor: u64,
    /// 策略 skip 命中数(M4b 移交债①;local_copy 驱动终局前一次性回填)。
    skipped: u64,
    /// 中继兜底标记(v2-P1c T5;兜底生效即置位,直连恒 false)。
    relay: bool,
    started: Instant,
    /// 首字节到达 epoch 毫秒(2026-12-03 field:终态均速分母改仅传输时长;
    /// None = 尚无字节流 = 排队/打洞/扫描期)。
    first_byte_ms: Option<u64>,
    last_progress_emit: Option<Instant>,
    /// 持久层进度回写的上次时刻(≥5s 节流,spec §4.1;FileDone 与状态
    /// 翻转不受此窗约束)。
    last_store_write: Option<Instant>,
    /// 下载绑定轮的 Ok 落定标记(Task 8):轮成功不再直接落 done——混合
    /// 后果(源端 partial 预检 missing)的终因只在源端作业态里,先落
    /// done 会被终态粘滞吞掉 failed 映射。轮只记落定事实,终局由
    /// download 驱动按源端态合流收口。
    round_ok: bool,
    /// 发布相位(P4a,收件箱轮专属;见 [`PublishPhase`])。
    publish: PublishPhase,
    error: Option<String>,
}

/// 单作业核心:静态标识 + 可变状态 + 终态唤醒 + 事件出口。
struct JobCore {
    id: String,
    kind: &'static str,
    meta: JobMeta,
    m: Mutex<JobMut>,
    /// 终态长轮询唤醒(transfer.wait);翻转通知用 notify_waiters。
    notify: Notify,
    /// 事件广播出口(与 daemon 全事件面同一 channel)。
    events: tokio::sync::broadcast::Sender<EventFrame>,
    /// 非终态计数面(Task 13):建队 +1(new)/终态 -1(transition),与
    /// 注册表共享同一 CountWatch。
    count: Arc<CountWatch>,
    /// 任务记录持久层句柄(v2-P2 Task 4;v3p6 §5.1-4 扩面):Some = 建卡/
    /// 翻转/进度即时或节流镜像进 store(upload/download/remote_copy/匿名
    /// incoming——v3p6 起匿名卡也持久,接收端历史面);None = 不持久化
    /// (编排回显/local_copy——记录只在发起端/本机面,spec §2)。
    store: Option<Arc<TaskStore>>,
}

impl JobCore {
    /// 建队(queued):计数 +1(托盘「N 个传输中」面);不在此发事件——
    /// 调用方在建队原子段内发首帧。建卡落盘不在 new 内:调用方(三个
    /// 网络建卡点)持全字段参数面,建队原子段后自行 upsert 全字段。
    fn new(
        id: String,
        kind: &'static str,
        meta: JobMeta,
        events: tokio::sync::broadcast::Sender<EventFrame>,
        count: Arc<CountWatch>,
        store: Option<Arc<TaskStore>>,
    ) -> Self {
        count.bump(1);
        Self {
            id,
            kind,
            meta,
            m: Mutex::new(JobMut {
                state: "queued".into(),
                done: HashSet::new(),
                file_bytes: HashMap::new(),
                samples: Vec::new(),
                skipped: 0,
                relay: false,
                started: Instant::now(),
                first_byte_ms: None,
                last_progress_emit: None,
                last_store_write: None,
                landed_base: 0,
                files_done_base: 0,
                total_floor: 0,
                round_ok: false,
                publish: PublishPhase::NotApplicable,
                error: None,
            }),
            notify: Notify::new(),
            events,
            count,
            store,
        }
    }

    /// 锁内快照投影。bytes_done/files_done 取 max(种子下限, 本卡实计)——
    /// 续传种子卡的显示面跨轮累计(spec §7-4);无种子卡两下限恒 0,投影
    /// 与实计恒等(发起端卡零变化)。
    fn snap_locked(&self, m: &JobMut) -> JobSnap {
        let bytes_done: u64 = m
            .file_bytes
            .values()
            .map(|(d, _)| *d)
            .sum::<u64>()
            .max(m.landed_base);
        JobSnap {
            id: self.id.clone(),
            kind: self.kind,
            name: self.meta.name.clone(),
            state: m.state.clone(),
            files_done: m.files_done_base.max(m.done.len() as u64),
            files_total: self.meta.files_total,
            bytes_done,
            bytes_total: self.meta.bytes_total.max(m.total_floor),
            speed_bps: crate::ops::ema_speed(&m.samples, SPEED_WINDOW_MS),
            skipped: m.skipped,
            relay: m.relay,
            src: self.meta.src.clone(),
            dst: self.meta.dst.clone(),
            error: m.error.clone(),
            created_ms: self.store.as_ref().and_then(|s| s.get(&self.id)).map(|r| r.created_ms),
            transferring: m.first_byte_ms.is_some(),
        }
    }

    /// 事件帧(进度与翻转共用同一字段面;error 为 null 或字符串)。name
    /// 为任务代表名(V3-1 §6):UI 恒显 name,不再从路径拼。r51 #2b:src/
    /// dst **随帧携带**(此前仅 transfer.list 种子帧带——会话内 live 建行
    /// 的 UI 行端点恒空,收端收起条「… → …」占位/方向列设备名缺失根因;
    /// 加字段向后兼容,旧 UI 忽略)。
    fn emit_locked(&self, m: &JobMut, avg_bps: Option<u64>) {
        let snap = self.snap_locked(m);
        let _ = self.events.send(EventFrame {
            method: EV_TRANSFER.into(),
            params: json!({
                "id": snap.id,
                "kind": snap.kind,
                "name": snap.name,
                "state": snap.state,
                "files_done": snap.files_done,
                "files_total": snap.files_total,
                "bytes_done": snap.bytes_done,
                "bytes_total": snap.bytes_total,
                "speed_bps": snap.speed_bps,
                // 传输相位(2026-12-03 field B:running 态细分——false =
                // 排队/打洞/扫描,UI 显「准备中」;true = 字节在途,UI 显
                // 「传输中」)。旧端忽略此字段零影响(向后兼容)。
                "transferring": snap.transferring,
                // 终态帧携带全程平均速度(2026-11-16 用户裁定:完成后
                // 仍可见均速):live 会话不依赖 list 重拉;非终态帧恒缺席,
                // UI 保留前值
                "speed_avg_bps": avg_bps,
                "skipped": snap.skipped,
                "relay": snap.relay,
                // r51 #2b:端点随帧(方向列/收起条设备名解析的 live 数据源)
                "src": snap.src,
                "dst": snap.dst,
                "error": snap.error,
            }),
        });
    }

    /// 状态翻转。终态粘滞(已终态 → 无操作);非终态同态翻转幂等无事件。
    /// 终态落定:置状态 + 事件即发 + 持久层即时落盘 + 计数 -1(托盘
    /// 「N 个传输中」面)+ notify_waiters(唤醒全部 wait 长轮询)。非终态
    /// 翻转同样即时落盘(spec §4.1 状态翻转即持久,不进进度节流窗)。
    fn transition(&self, new_state: &str, error: Option<String>) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return; // 终态粘滞:cancel/完成竞速,先到者胜
        }
        if is_terminal_state(new_state) {
            m.state = new_state.to_string();
            m.error = error;
            // 先落盘再发帧(2026-11-16):finished_ms 就位后从记录取全程
            // 均速随终态帧下发(store None 的 session 卡 avg=None 照发)
            self.store_sync(&m); // 终态即时落盘(state/error/finished_ms)
            let avg = self
                .store
                .as_ref()
                .and_then(|s| s.get(&self.id))
                .and_then(|r| rec_avg_bps(&r));
            self.emit_locked(&m, avg);
            drop(m);
            self.count.bump(-1); // 终态粘滞保证只扣一次
            self.notify.notify_waiters();
            return;
        }
        if m.state == new_state {
            return;
        }
        m.state = new_state.to_string();
        self.emit_locked(&m, None);
        self.store_sync(&m); // running/paused 翻转即时落盘
    }

    /// 作业面镜像进持久层(store None = 不持久化:local_copy/编排回显的
    /// 被动建卡,spec §2 记录只在发起端)。读改写:建卡点已落全字段,此处
    /// 只翻状态/进度/终因面;记录缺席(tasks.json 损坏恢复后从空开始)时
    /// 以快照面补一张最小卡——参数面(重发原料)已不可考,留空,面板可见
    /// 即可。
    fn store_sync(&self, m: &JobMut) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let snap = self.snap_locked(m);
        let mut rec = store.get(&self.id).unwrap_or_else(|| TaskRec {
            id: self.id.clone(),
            kind: self.kind.into(),
            name: self.meta.name.clone(),
            ..Default::default()
        });
        rec.state = snap.state;
        rec.error = snap.error;
        rec.files_done = snap.files_done;
        rec.files_total = snap.files_total;
        rec.bytes_done = snap.bytes_done;
        rec.bytes_total = snap.bytes_total;
        // 首字节到达时刻落 TaskRec(2026-12-03 field:终态均速分母原料)
        rec.first_byte_ms = m.first_byte_ms;
        if is_terminal_state(&rec.state) {
            rec.finished_ms.get_or_insert_with(epoch_ms);
        }
        store.upsert(&rec);
    }

    /// 驱动起步翻转 running;用户在 queued 期已暂停 → 保持 paused(门在
    /// 流内生效,不制造「状态 running 实际挂死」的假象;resume 后由
    /// transition("running") 对齐)。
    fn begin_running(&self, gate_paused: bool) {
        if gate_paused {
            let m = lock_ok(&self.m);
            if m.state == "paused" {
                return; // 保持暂停态(非终态,无需事件)
            }
        }
        self.transition("running", None);
    }

    /// 暂停/恢复的可见状态翻转(门已由调用方先行翻转)。
    fn transition_paused(&self, paused: bool) {
        self.transition(if paused { "paused" } else { "running" }, None);
    }

    /// 终态落定(done/failed;cancel 走注册表的 mark_cancelled 同一通道)。
    fn finish(&self, state: &str, error: Option<String>) {
        self.transition(state, error);
    }

    /// 发送进度回调(SendProgress → 聚合计数 + 速度采样 + 节流事件)。
    /// 在发送引擎上下文同步调用:只做毫秒级锁内聚合与非阻塞广播。
    fn track_send(&self, p: &SendProgress<'_>) {
        match p {
            SendProgress::FileBegin { .. } => {
                // 调度决策事件(引擎波次计划点):不进聚合计数/事件帧,
                // 进度面口径不变(FileDone/Bytes 两臂同前)
            }
            SendProgress::FileDone { rel } => self.track_common(Some(rel), None),
            SendProgress::Bytes { rel, done, total } => {
                self.track_common(None, Some((rel, *done, *total)))
            }
        }
    }

    /// 接收进度回调(RecvProgress → 同一聚合通道,Task 7 download/匿名
    /// 来件面):与 SendProgress 同形(FileDone{rel}/Bytes{rel,done,total}),
    /// 注册表侧单一聚合实现,两侧驱动各一行适配——不重复记账数学。
    fn track_recv(&self, p: &RecvProgress<'_>) {
        match p {
            RecvProgress::FileDone { rel } => self.track_common(Some(rel), None),
            RecvProgress::Bytes { rel, done, total } => {
                self.track_common(None, Some((rel, *done, *total)))
            }
        }
    }

    /// 进度聚合共用体:done 集合 + per-rel 字节(done 跨轮取最大,与
    /// SendTracker 同口径)+ 速度采样(单调时刻 + 累计字节,窗口/容量双重
    /// 裁剪)+ 节流事件(首条即发,其后 ≥1s;终态帧不在此路径)。
    fn track_common(&self, file_done: Option<&str>, bytes: Option<(&str, u64, u64)>) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return; // 驱动收尾/取消后迟到的回调:丢弃
        }
        match (file_done, bytes) {
            (Some(rel), _) => {
                // 目录行(§15.3,rel 尾 '/')不计 files_done:卡片文件数与
                // prescan files_total 同口径(只数数据文件),目录行的建目
                // 录事实由终态与磁盘面表达,不进进度计数
                if rel.ends_with('/') {
                    return;
                }
                m.done.insert(rel.to_string());
                // FileDone 不带总量:用预扫 size 补齐(skip 文件无 Bytes 回调,
                // 否则 bytes_done 永远缺它一份)
                let total = m
                    .file_bytes
                    .get(rel)
                    .map(|(_, t)| *t)
                    .or_else(|| self.meta.rel_sizes.get(rel).copied())
                    .unwrap_or(0);
                m.file_bytes.insert(rel.to_string(), (total, total));
            }
            (None, Some((rel, done, total))) => {
                let e = m.file_bytes.entry(rel.to_string()).or_insert((0, total));
                if done > e.0 {
                    e.0 = done;
                }
                e.1 = total;
            }
            (None, None) => return,
        }
        // 速度采样:单调时刻 + 累计字节;窗口/容量双重裁剪
        let ms = m.started.elapsed().as_millis() as u64;
        let bytes_now: u64 = m.file_bytes.values().map(|(d, _)| *d).sum();
        // 首字节到达时刻(2026-12-03 field:终态均速分母改仅传输时长)——
        // 首条进度事件即记 epoch;JobMut 的 first_byte_ms 持有,store_sync
        // 时落 TaskRec。
        if m.first_byte_ms.is_none() {
            m.first_byte_ms = Some(epoch_ms());
        }
        m.samples.push((ms, bytes_now));
        let last_ms = m.samples[m.samples.len() - 1].0;
        m.samples.retain(|(t, _)| last_ms.saturating_sub(*t) <= SPEED_WINDOW_MS);
        if m.samples.len() > SPEED_SAMPLE_CAP {
            let drop_n = m.samples.len() - SPEED_SAMPLE_CAP;
            m.samples.drain(..drop_n);
        }
        // 节流:首条即发(快传也有最早反馈),其后 ≥1s;终态帧不在此路径
        let due = m
            .last_progress_emit
            .map(|t| t.elapsed() >= PROGRESS_EVENT_MIN_GAP)
            .unwrap_or(true);
        if due {
            m.last_progress_emit = Some(Instant::now());
            self.emit_locked(&m, None);
        }
        // 持久层进度回写(spec §4.1「≥5s 或 FileDone」):首条即写,其后
        // 窗口内跳过;FileDone 恒写(文件粒度是中断面最后已知值的最小有
        // 意义单位)。状态翻转的落盘走 transition,此处只镜像进度面。
        let store_due = file_done.is_some()
            || m.last_store_write
                .map(|t| t.elapsed() >= STORE_WRITE_MIN_GAP)
                .unwrap_or(true);
        if store_due {
            m.last_store_write = Some(Instant::now());
            self.store_sync(&m);
        }
    }

    /// 续传种子入账(register_incoming 建卡即调,v3p6 Task 11,spec §7-4):
    /// `rel_seed` = 进程内前代失败卡的逐文件断面移植(rel → (done, total),
    /// 精确账面——本轮 Skip 文件的字节与文件数由此延续,终值不欠账);
    /// `bytes_floor`/`files_floor` = store 断面(跨进程重启形态,前代逐文
    /// 件面已死)的显示面下限。种子只托显示面/补账面,不碰状态与节流窗;
    /// 终态(迟到种子)丢弃。调用方建卡后立即 emit,种子值随首帧出门。
    fn seed_progress(
        &self,
        rel_seed: HashMap<String, (u64, u64)>,
        done_seed: HashSet<String>,
        bytes_floor: u64,
        files_floor: u64,
    ) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return;
        }
        for (rel, (done, total)) in rel_seed {
            let e = m.file_bytes.entry(rel).or_insert((done, total));
            e.0 = e.0.max(done);
            e.1 = e.1.max(total);
        }
        let n_done = done_seed.len() as u64;
        m.done.extend(done_seed);
        m.landed_base = m.landed_base.max(bytes_floor);
        m.files_done_base = m.files_done_base.max(files_floor).max(n_done);
    }

    /// 本地复制完成面:全部文件 rel 一次性记满 done/bytes(复用 track 通道
    /// 的计数口径——fs 层无逐字节进度,作业卡以预扫计数呈现终值)。不在此
    /// 发事件:调用方随后 finish,终态帧自带终值。
    fn mark_all_done(&self) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return;
        }
        for (rel, size) in &self.meta.rel_sizes {
            m.done.insert(rel.clone());
            m.file_bytes.insert(rel.clone(), (*size, *size));
        }
    }

    /// 策略 skip 命中数回填(M4b 移交债①):local_copy 驱动在终局前一次
    /// 性写入,终态帧(与 transfer.list 快照)自带终值。已终态(取消竞速
    /// 先到)不回写——粘滞语义下迟到账目无消费者。
    fn record_skipped(&self, n: u64) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return;
        }
        m.skipped = n;
    }

    /// 重发显示下限(smoke 票⑤ 收口,2026-11-18):重新发起把旧记录的
    /// 断点字节/件数作为**显示面下限**种进新卡——清单扫描期(重新哈希,
    /// 大文件数十秒)新卡不再从 0% 起示而即显断点位;扫描后引擎首帧
    /// (发送侧 Resume 种子,同「对端已收」口径)经 max 无跳变衔接。
    /// 只托显示(landed_base/files_done_base,与 seed_progress 同面),
    /// 不碰状态/速度采样;已终态丢弃;种子值随本方法事件帧出门。
    fn seed_reinitiate_floor(&self, bytes: u64, files: u64) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return;
        }
        m.landed_base = m.landed_base.max(bytes);
        m.files_done_base = m.files_done_base.max(files);
        self.emit_locked(&m, None);
    }

    /// 总量下限回填(R4k 进度条根修):仅当回填值更大才生效(幂等向上,
    /// 不与清单/其他回填打架)+ 即发一帧(UI 立即拿到分母)。终态不回填
    /// (迟到种子无消费面)。
    fn seed_total_floor(&self, bytes_total: u64) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) || bytes_total <= m.total_floor {
            return;
        }
        m.total_floor = bytes_total;
        self.emit_locked(&m, None);
    }

    /// 中继兜底标记(v2-P1c T5):置位 + 事件即发(卡片/事件面 relay=true,
    /// 终态帧与快照自带)。已终态(兜底生效与收尾的竞速尾)或已置位
    /// (幂等)不重发——迟到标记无消费者。
    fn mark_relay(&self) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) || m.relay {
            return;
        }
        m.relay = true;
        self.emit_locked(&m, None);
    }

    /// rels 回填(v2-P2 Task 8,spec §4.1):download/remote_copy 的操作端
    /// 驱动在 job_query 轮询拿到源端回带的 rel 集(源端 upload 驱动从预扫
    /// 全集回填)非空时写回 store,作重发 diff 的「全集」原料。只改 rels
    /// 一字段的读改写:与进度回写(store_sync)同一把 store 锁串行,交错
    /// 窗至多回退一个进度检查点/一个回填(均无害)。记录缺席(tasks.json
    /// 损坏恢复后)静默忽略;store=None(被动面)不持久化,同空转。
    fn backfill_rels(&self, rels: &[String]) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let Some(mut rec) = store.get(&self.id) else {
            return;
        };
        rec.rels = rels.to_vec();
        store.upsert(&rec);
    }

    /// 当前快照。
    fn snap(&self) -> JobSnap {
        let m = lock_ok(&self.m);
        self.snap_locked(&m)
    }

    fn is_terminal(&self) -> bool {
        is_terminal_state(&lock_ok(&self.m).state)
    }

    /// 下载绑定轮的 Ok 落定标记(Task 8):置位即返回,不改可见状态——
    /// 终局由 download 驱动按源端作业态合流收口(见
    /// [`Jobs::round_complete`] 与 `download_wait_terminal`)。已终态
    /// (取消竞速,轮死前迟到的落定)幂等忽略。
    fn mark_round_ok(&self) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return;
        }
        m.round_ok = true;
    }

    /// 轮 Ok 落定标记的读取(download 驱动收口判定用)。
    fn round_ok(&self) -> bool {
        lock_ok(&self.m).round_ok
    }

    /// 轮 Ok 落定 + 发布开窗(P4a,收件箱轮专属,常驻循环经
    /// [`Jobs::begin_publish`] 调用):`round_ok` 与 `publish=Pending` **同
    /// 锁原子落定**——download 驱动两侧分开读时不出现「轮已落定而发布
    /// 未开窗」的假 NotApplicable 窗(该窗会把未发布的文件合成 done,
    /// §2 发布时序诚实即死于此);随后翻可见态 `publishing`(保存中,§3.3
    /// ——非终态,重启沿既有语义映射 interrupted)。false = 已终态(取消
    /// 竞速),调用方不得再起协调器。
    fn mark_round_publishing(&self) -> bool {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return false;
        }
        m.round_ok = true;
        m.publish = PublishPhase::Pending;
        drop(m);
        self.transition("publishing", None);
        true
    }

    /// 发布落定(协调器收尾):Settled(ok)。已终态(取消/失败竞速先到)
    /// 幂等忽略——落定事实无消费者。
    fn settle_publish(&self, ok: bool) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return;
        }
        m.publish = PublishPhase::Settled(ok);
    }

    /// 发布相位读取(download 驱动 done 合成的发布门,§6.1)。
    fn publish_phase(&self) -> PublishPhase {
        lock_ok(&self.m).publish
    }

    /// 网络相起跑的轮落定面重置(P4a T2 fix,评审 Important#1;混合重发
    /// 驱动 [`inbox_republish_driver`] 的相位切换点调用):相位一
    /// (republish)经 [`JobCore::mark_round_publishing`] 置过
    /// `round_ok=true`、settle 置过 `publish=Settled(true)`——两值描述的
    /// 是**相位一**的落定事实,若原样带进相位二,`download_wait_terminal`
    /// 的 done 合成门会被陈旧值短路:源端作业翻 done 与 B 侧轮落定
    /// (begin_publish→mark_round_publishing 重开 Pending 窗)之间有常态
    /// 序窗(~ms 级),窗内轮询见「round_ok 真 + Settled(true)」即合成
    /// done——而真轮随后落定时 [`Jobs::begin_publish`] 的
    /// mark_round_publishing 因终态粘滞返回 false,**缺件的发布协调器永
    /// 不 spawn**,文件滞留暂存(done 拒重发、清除残留面随记录走——滞留
    /// 至未来同内容重发)。重置后 done 合成重新要求**本相**的轮落定;publish
    /// 相位不必动——其消费门在 round_ok 之后,真轮落定必经
    /// mark_round_publishing 重开 Pending 窗,NotApplicable/Settled(true)
    /// 只会在「本相真值」语境下被读到。已终态(取消竞速)幂等忽略——驱
    /// 动将即返,重置无消费方。首发 download 免疫:round_ok 起步 false,
    /// 本重置是纯混合重发相位切换面的收口。
    fn reset_round_gate_for_network(&self) {
        let mut m = lock_ok(&self.m);
        if is_terminal_state(&m.state) {
            return;
        }
        m.round_ok = false;
    }
}

impl Jobs {
    /// 构造并自持久层**播种 id 计数器**(v2-P2 Task 4 评审 Important;
    /// v3p6 §5.1-4 改播种源):jobs 内存面每次会话从 1 重数,而 tasks.json
    /// 跨会话持有同命名空间的记录——不播种,新会话的第 N 个作业会按 id
    /// 静默覆盖上一会话的第 N 条持久历史(upsert 按 id 覆盖语义是 Task 6
    /// 翻新所依,故在计数器侧根治,不在 store 侧加存在性检查)。种子 =
    /// 持久层水位([`TaskStore::incoming_watermark`]:load 已折叠「持久
    /// 计数字段 ∪ 记录推导」取大,upsert 随写前推——比记录推导更单调,
    /// 已被上限退役/清除的 id 事实由字段留住,计数域不回退),地板 1
    /// (空 store 保住既有「新 home 从 1 起数」的断言面)。本端 store 只
    /// 含本机铸造的 id,水位即「本机 id 域」的上界事实。
    pub(crate) fn new(
        store: &TaskStore,
        events: tokio::sync::broadcast::Sender<EventFrame>,
        home: &std::path::Path,
    ) -> Self {
        let seed = store.incoming_watermark().max(1);
        Self {
            next_id: AtomicU64::new(seed),
            map: Mutex::new(HashMap::new()),
            count: Arc::new(CountWatch::new()),
            sources: Arc::new(SourceResolver::new(events.clone())),
            queries: Arc::new(DestQueries::new(events.clone())),
            seek: Arc::new(SeekBridge::new(events.clone())),
            thumb: Arc::new(ThumbBridge::new(events.clone(), home.to_path_buf())),
            rendition: Arc::new(RenditionBridge::new(events)),
            round_locks: std::sync::Mutex::new(HashMap::new()),
        }
    }

    /// 同作业接收轮串行锁(V3-6 接收轮并发化):接收轮任务以
    /// (job_id, from) 双键取锁、跨整轮持有——重试轮与在途轮对同一张卡
    /// 排队(旧串行循环天然具备的互斥,并发化后显式恢复);跨作业/跨
    /// 设备不互斥(spec §3 并发本意)。必要性:intake 的 .part/记录按
    /// rel 共键,同卡两轮并发会互相抢 rename/记录(reinitiate e2e 实测
    /// rename 竞速 os error 2 → 三轮全败)。键取**原始请求面**(job_id
    /// 与来源设备),不经重绑解析——绑定/重绑段在锁内执行,两轮对同
    /// 一张卡的收敛(建卡/重绑)同样被串行化。
    pub(crate) fn recv_round_lock(
        &self,
        job_id: &str,
        from: &str,
    ) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.round_locks.lock().unwrap();
        locks
            .entry(format!("{job_id}\u{0}{from}"))
            .or_default()
            .clone()
    }

    /// bridge 源解析器句柄(upload 驱动逐文件 request_source;fdpass 服务
    /// 端 0x01 交付;Daemon::start 的 fdpass 装配与驱动两侧共用)。
    pub(crate) fn source_resolver(&self) -> &Arc<SourceResolver> {
        &self.sources
    }

    /// 收件目的地查询/发布解析器句柄(P4a):收件箱轮(InboxDestIo 的
    /// final_state 在场查询)、发布协调器(fs.publish / 0x05 应答)与
    /// fdpass 服务端(0x04/0x05 交付)三方共用,全进程单实例。
    pub(crate) fn dest_queries(&self) -> &Arc<DestQueries> {
        &self.queries
    }

    /// seek 源桥句柄(V4-1 T8):preview 读面(fs.request_seek)与 fdpass
    /// 服务端(0x0D 交付)两方共用,全进程单实例。
    pub(crate) fn seek_bridge(&self) -> &Arc<SeekBridge> {
        &self.seek
    }

    /// 缩略图桥句柄(V4-1 T9):thumb 引擎面(fs.request_thumb)与 fdpass
    /// 服务端(0x0B 交付)两方共用,全进程单实例。
    pub(crate) fn thumb_bridge(&self) -> &Arc<ThumbBridge> {
        &self.thumb
    }

    /// 转码控制桥句柄(V4-1 T13):rendition 工厂缝(fs.rendition_open/
    /// cancel,Android 工厂后端)与 fdpass 服务端(0x0C 交付)两方共用,
    /// 全进程单实例。消费面全 unix 门(Windows 占位不装配)。
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn rendition_bridge(&self) -> &Arc<RenditionBridge> {
        &self.rendition
    }

    /// 非终态作业计数 watch 接收端(Task 13):托盘线程同步轮询「N 个
    /// 传输中」,与 login watch 同一样板。消费者(托盘)与单测各自存活:
    /// 托盘桌面三平台(V4-3 T3 起),单测双平台——any(windows,
    /// target_os = "linux", target_os = "macos", test) 门住,其余目标正式
    /// 构建不编译(否则 dead_code)。
    #[cfg(any(
        windows,
        target_os = "linux",
        target_os = "macos",
        test
    ))]
    pub(crate) fn count_rx(&self) -> watch::Receiver<usize> {
        self.count.tx.subscribe()
    }

    /// 非终态作业数(M4b Task 10):原子读 CountWatch 计数。paused 计入
    /// ——暂停不是终态(D12:无独立 stalled 态,stalled 即 running);
    /// 更新器空闲门(Task 11)据此在有传输(含已暂停)时拒绝 apply。
    // Task 11 的消费点(update.rs 空闲门)仅在 Windows 装配;非 Windows
    // 侧唯一消费者是本模块单测,按平台保留 allow 防 ubuntu CI dead_code。
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn active_count(&self) -> usize {
        self.count.n.load(Ordering::Relaxed)
    }

    /// 注册表插入路径(常态无驱逐:持久层即历史面,内存面全保留;唯一的
    /// 摘除出口见 [`Jobs::evict_terminal`])。upload/download/remote_copy/
    /// local_copy/incoming 各建队点与测试装配共用。
    fn insert_job(&self, id: String, h: JobHandle) {
        lock_ok(&self.map).insert(id, h);
    }

    /// 终态作业条目的注册表摘除(终审修复#2):清除成功删记录 / 重发摘旧
    /// 翻新时调用——持久记录已不在,其终态 live 行失去消费面(此前幽灵至
    /// 重启,行上按钮还全报「任务不存在」)。安全面:仅摘终态条目——驱动
    /// 已收尾(计数已在终态翻转时扣减,摘除不再动计数),done/failed 的
    /// JoinHandle 是自然完成面、cancelled 的 abort 已在 cancel 时发出,丢
    /// 弃句柄无复活面;wait 长轮询 waiter 手持 Arc<JobCore> 不受影响。终
    /// 态检查是防误用的防御面:live 态条目本就不该走到这里(clear 有 live
    /// 拒清门,reinitiate 仅 failed/interrupted 可达),真走进来即不动。
    fn evict_terminal(&self, id: &str) {
        let mut map = lock_ok(&self.map);
        if map.get(id).is_some_and(|h| h.core.is_terminal()) {
            map.remove(id);
        }
    }

    /// 起一个 upload 作业(自动 id;download 编排的回显入口走
    /// [`Jobs::accept_orchestration`] → [`Jobs::start_upload_internal`])。
    ///
    /// 校验(超限/非法即 Err → RPC code 1):files 非空;dir 合法(Task 1
    /// 绝对形态口径,不接受空 = 本 RPC 显式携带定向目录,与遗留 send 的
    /// 可缺省语义分开);策略上限(全局约束:合计 ≤2048 条、单条 ≤4096
    /// 字节)。预扫为空(输入缺失/全符号链接)同样 Err——作业化传输有
    /// 同步反馈面,不把注定失败的编排放进异步驱动。
    pub(crate) async fn start_upload(
        &self,
        state: &Arc<DaemonState>,
        files: Vec<PathBuf>,
        to: &str,
        dir: &str,
        policy: TransferPolicy,
        cut_src: bool,
    ) -> Result<String, String> {
        self.start_upload_internal(
            state,
            None,
            UploadSource::Paths(files),
            to,
            dir,
            policy,
            cut_src,
            Some(state.tasks()),
            &[],
            "",
        )
        .await
    }

    /// 起一个 bridge 形态的 upload 作业(transfer.start `source:"bridge"`,
    /// v2-P3 T4):与路径形态共用驱动与终态面,差别仅在源表——预扫无盘面
    /// (items 自带 {ref,rel,size,mtime} 元数据:计数/rels/rel_sizes 直构
    /// 自声明值),驱动起步经 [`SourceResolver`] 逐文件 request_source
    /// 解析 fd(懒解析:transfer.start 只建卡,不触 fd)。taskstore
    /// src_paths 落 `bridge://{ref}` 串——P2 重发/清除语义原样承袭:
    /// bridge 引用不可当路径预扫,reinitiate 按「源已不存在」优雅失败
    /// (记录保留,spec 裁定 6)。cut 恒 false 由 Android UI 保证(spec
    /// §5.2 裁定④);引擎侧 bridge 形态的 cut 收尾为 no-op(不 panic)。
    ///
    /// 校验(Err → RPC code 1):**条目数 ≤ [`MAX_BRIDGE_ITEMS`]**
    /// (入口即拒,先于其余校验——防 fd 峰值击穿 Android 软限,见常量
    /// 文档);items 非空;条目 ref 非空、rel 合法
    /// (`validate_rel_path`:拒保留首段(`.mtdss`/`photo-serve`)/反斜杠/
    /// 盘符,与清单校验同口径)且不重复;dir 合法;策略上限;已登录。size/mtime 为 App
    /// 声明值,仅进计数/记录面(清单 size 以 fd 的 fstat 为准,声明值
    /// 偏差不破传输、只影响进度显示)。
    pub(crate) async fn start_upload_bridge(
        &self,
        state: &Arc<DaemonState>,
        items: Vec<BridgeItem>,
        to: &str,
        dir: &str,
        policy: TransferPolicy,
        cut_src: bool,
    ) -> Result<String, String> {
        // 条目数护栏(评审 Important#1,先于一切校验立即拒——超限单必
        // 然 EMFILE,后续校验/建卡全是无效功;依据见 MAX_BRIDGE_ITEMS)
        if items.len() > MAX_BRIDGE_ITEMS {
            return Err(format!(
                "桥接条目过多({} 项,上限 {MAX_BRIDGE_ITEMS}):请分批发送",
                items.len()
            ));
        }
        self.start_upload_internal(
            state,
            None,
            UploadSource::Bridge(items),
            to,
            dir,
            policy,
            cut_src,
            Some(state.tasks()),
            &[],
            "",
        )
        .await
    }

    /// start_upload/start_upload_bridge 的内部本体:`explicit_id` 为
    /// Some 时采用外部作业 id(download 编排的回显,Task 7),已存在即
    /// Err(操作端重试换新 id,不撞);None 走单调计数分配。`store` 为发起端持久层句柄(建卡即
    /// 落盘,v2-P2 Task 4);编排回显([`Jobs::accept_orchestration`],被动
    /// 收件面)传 None——记录只在发起端,spec §2。`display_name` 为编排
    /// 下发的任务代表名(V3-1 §6,非空 = 采纳为代表名,空 = 按代表名规则
    /// 自算——旧端回退现状);发起端建卡传空串。`old_rels` 非空 = 重发
    /// 部分预检模式(v2-P2 Task 6 [`Jobs::reinitiate`]):顶层已消失的输入
    /// 收进 missing 不再整单 Err,在的文件照常驱动,消失项按 old_rels 差
    /// 集推流前尽力清理对端残留;空 = 普通首发,既有口径不动。
    #[allow(clippy::too_many_arguments)] // 内部本体吃下 start_upload/start_upload_bridge 与编排回显两侧的参数面
    async fn start_upload_internal(
        &self,
        state: &Arc<DaemonState>,
        explicit_id: Option<String>,
        source: UploadSource,
        to: &str,
        dir: &str,
        policy: TransferPolicy,
        cut_src: bool,
        store: Option<Arc<TaskStore>>,
        old_rels: &[String],
        display_name: &str,
    ) -> Result<String, String> {
        // 空表检查先行(与泛化前同序:files 缺失先于 dir 校验报错)
        match &source {
            UploadSource::Paths(files) if files.is_empty() => {
                return Err("files 不能为空".into());
            }
            UploadSource::Bridge(items) if items.is_empty() => {
                return Err("items 不能为空".into());
            }
            UploadSource::Mixed { paths, photo, serve }
                if paths.is_empty() && photo.items.is_empty() && serve.items.is_empty() =>
            {
                return Err("files 不能为空".into());
            }
            _ => {}
        }
        // 授权根守卫(v2-P5 T2,spec §3「授权目录集」的发送源正身):send
        // 读取的本机源路径必须落在授权集内(iOS 形态注入:收件箱 + 信任
        // 目录);未配置(桌面默认)直通,行为不变。编排回显与重发都汇入
        // 本体,一并收口。先于 dir/策略/登录检查 fail-fast;Bridge 源是
        // ref 句柄(无本机路径面),不涉守卫;照片虚拟路径(R7)不涉守卫
        // ——桥可用性即授权(App 只在照片权限授予时应答)。
        let is_photo_input = |p: &Path| crate::photo::photo_vpath(&p.to_string_lossy()).is_some();
        match &source {
            UploadSource::Paths(files) => {
                for f in files {
                    if !is_photo_input(f) {
                        state.guard().check(f)?;
                    }
                }
            }
            UploadSource::Mixed { paths, .. } => {
                for f in paths {
                    state.guard().check(f)?;
                }
            }
            UploadSource::Bridge(_) => {}
        }
        // dir 属于**接收设备**(upload 目标/编排回显 target_dir),平台未知
        // ——平台无关绝对形态预检(公网跨平台:Windows↔Linux 互通),真
        // 合法性由接收端落地时按其自身平台判定(非法 warn+回退默认目录)。
        if !crate::flow::remote_absolute_form(dir) {
            return Err(format!("dir 非法(须为绝对路径,Windows 或 Unix 形态): {dir}"));
        }
        check_policy_limits(&policy)?;
        if state.session().is_none() {
            return Err("未登录,请先 login.verify".into());
        }
        // 照片虚拟输入分区 + 解析(R7 Ruling P):`/照片图库` 前缀输入经
        // 0x06 列表/stat 解析(PhotoItem:清单 rel + photo_id 导出凭据),
        // 真路径照旧走 fs 预扫——两类可混单(Mixed)。解析在登录/策略检查
        // 之后(桥往返有应答窗,失败面不该前置放大)。服务桥虚拟输入分区
        // (V3-4 §4.1)同层:bridge vpath(对端下载安卓 SAF 内容的编排回显)
        // 再分一档,经 fs.serve_list 解析(ServeItem:清单 rel + root/sub
        // 导出寻址)。
        let source = match source {
            UploadSource::Paths(files) => {
                let mut real = Vec::new();
                let mut photo_inputs: Vec<(String, String)> = Vec::new();
                for f in files {
                    match crate::photo::photo_vpath(&f.to_string_lossy()) {
                        Some(sub) => photo_inputs.push((f.to_string_lossy().into_owned(), sub)),
                        None => real.push(f),
                    }
                }
                let guard = state.guard();
                let mut plain = Vec::with_capacity(real.len());
                let mut serve_inputs: Vec<(String, crate::roots::BridgeHit)> = Vec::new();
                for f in real {
                    let raw = f.to_string_lossy().into_owned();
                    match guard.bridge_route(&raw) {
                        Some(hit) => serve_inputs.push((raw, hit)),
                        None => plain.push(f),
                    }
                }
                if photo_inputs.is_empty() && serve_inputs.is_empty() {
                    UploadSource::Paths(plain)
                } else {
                    let partial = !old_rels.is_empty();
                    let photo = if photo_inputs.is_empty() {
                        PhotoInputs::default()
                    } else {
                        resolve_photo_inputs(state, &photo_inputs, partial).await?
                    };
                    let serve = if serve_inputs.is_empty() {
                        ServeInputs::default()
                    } else {
                        resolve_serve_inputs(state, serve_inputs, partial).await?
                    };
                    UploadSource::Mixed {
                        paths: plain,
                        photo,
                        serve,
                    }
                }
            }
            other => other,
        };
        // 源形态分支(v2-P3 T4):预扫 + 建卡元数据 + src_paths 序列化。
        // - Paths:全树 rel 预扫(只读元数据;整树元数据遍历是阻塞调用,
        //   落线程池,直跑占死 async worker,与 ctrl 面同一收口纪律)。重发
        //   路径(old_rels 非空)同池顺带做部分预检:顶层已消失的输入收进
        //   missing(存在性 stat 也是阻塞面,同池做),驱动面只带在的文件;
        //   全缺失 → present 空,沿「无可传内容」既有规则拒绝发起(§15.3
        //   起「空」按预扫 rel 全集计,空目录不再是拒绝理由——目录行合法)。
        //   dropped = old_rels − 新预扫 rels:推流前让对端清
        //   `.mtdss` 残留(spec §5.3/§5.1;尽力而为,目录 rel 幂等跳过)。
        // - Bridge:无盘面——计数/rels/rel_sizes 直构自条目声明值;ref/rel
        //   合法性与 rel 重复在入口收口(路径形态的同类检查分散在
        //   collect_items 与清单校验,bridge 无树可走,建卡前即拒);
        //   missing/dropped 恒空(bridge 无重发编排入口——bridge 记录的
        //   reinitiate 走 Paths 臂的「源已不存在」优雅失败)。
        // 驱动面源表与建卡面各取所需:驱动带 present(部分预检滤后)或
        // 原条目;src_paths 建卡取原始全列表(翻新原料不缩水)。
        let (meta, driver_source, src_paths, missing, dropped): (
            JobMeta,
            UploadSource,
            Vec<String>,
            Vec<String>,
            Vec<String>,
        ) = match source {
            UploadSource::Paths(files) => {
                let partial_mode = !old_rels.is_empty();
                let (present_files, rels, missing) = prescan_paths(files.clone(), partial_mode).await?;
                let mut rel_sizes = HashMap::new();
                let mut files_total = 0u64;
                let mut bytes_total = 0u64;
                for (rel, is_dir, size) in &rels {
                    if !is_dir {
                        files_total += 1;
                        bytes_total += *size;
                        rel_sizes.insert(rel.clone(), *size);
                    }
                }
                // 「无可传内容」收窄为「预扫 rel 全集为空」(§15.3:空目录是
                // 合法传输项——目录行进了 rels,纯目录传输照常建卡发起;
                // files_total=0 仅表示零数据字节,不再构成拒绝理由)
                if rels.is_empty() {
                    return Err("无可传内容(输入缺失或全为符号链接)".into());
                }
                let src = files
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(", ");
                let meta = JobMeta {
                    files_total,
                    bytes_total,
                    rel_sizes,
                    // 预扫 rel 全集(含目录项:重发 diff 的「全集」口径,清理面
                    // 对目录 rel 天然幂等跳过)
                    rels: rels.iter().map(|(rel, _, _)| rel.clone()).collect(),
                    // 代表名:编排携名(非空)采纳,空(发起端/旧端)按规则
                    // 自算——两端同名,V3-1 §6
                    name: if display_name.is_empty() {
                        representative_name(&files[0].to_string_lossy(), files.len())
                    } else {
                        display_name.to_string()
                    },
                    src,
                    dst: format!("{to}:{dir}"),
                    src_job: String::new(),
                };
                let dropped: Vec<String> = if old_rels.is_empty() {
                    Vec::new()
                } else {
                    let fresh: HashSet<&str> = rels.iter().map(|(r, _, _)| r.as_str()).collect();
                    old_rels
                        .iter()
                        .filter(|r| !fresh.contains(&r.as_str()))
                        .cloned()
                        .collect()
                };
                (
                    meta,
                    // 驱动面只带在的文件(部分预检筛除已消失项)
                    UploadSource::Paths(present_files),
                    files
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                    missing,
                    dropped,
                )
            }
            UploadSource::Mixed { paths, photo, serve } => {
                // 真路径半边照旧 fs 预扫(阻塞池);照片/服务桥半边的
                // rels/missing 已随分区解析产出,直接合并(meta 全集口径 =
                // 三半并集)。
                let partial_mode = !old_rels.is_empty();
                let (present_files, mut rels, mut missing) = if paths.is_empty() {
                    (Vec::new(), Vec::new(), Vec::new())
                } else {
                    prescan_paths(paths.clone(), partial_mode).await?
                };
                rels.extend(photo.rels.iter().cloned());
                rels.extend(serve.rels.iter().cloned());
                missing.extend(photo.missing.iter().cloned());
                missing.extend(serve.missing.iter().cloned());
                let mut rel_sizes = HashMap::new();
                let mut files_total = 0u64;
                let mut bytes_total = 0u64;
                for (rel, is_dir, size) in &rels {
                    if !is_dir {
                        files_total += 1;
                        bytes_total += *size;
                        rel_sizes.insert(rel.clone(), *size);
                    }
                }
                // 同 Paths 臂(§15.3):rels 非空即可建卡,纯目录半边合法
                if rels.is_empty() {
                    return Err("无可传内容(输入缺失、相册为空、服务目录为空或照片已不存在)".into());
                }
                let mut src_inputs: Vec<String> = paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                src_inputs.extend(photo.items.iter().map(|it| it.vpath.clone()));
                src_inputs.extend(serve.items.iter().map(|it| it.vpath.clone()));
                let first = src_inputs.first().cloned().unwrap_or_default();
                let meta = JobMeta {
                    files_total,
                    bytes_total,
                    rel_sizes,
                    rels: rels.iter().map(|(rel, _, _)| rel.clone()).collect(),
                    // 代表名:编排携名采纳 / 规则自算(同 Paths 臂注)
                    name: if display_name.is_empty() {
                        representative_name(&first, src_inputs.len())
                    } else {
                        display_name.to_string()
                    },
                    src: src_inputs.join(", "),
                    dst: format!("{to}:{dir}"),
                    src_job: String::new(),
                };
                let dropped: Vec<String> = if old_rels.is_empty() {
                    Vec::new()
                } else {
                    let fresh: HashSet<&str> = rels.iter().map(|(r, _, _)| r.as_str()).collect();
                    old_rels
                        .iter()
                        .filter(|r| !fresh.contains(&r.as_str()))
                        .cloned()
                        .collect()
                };
                (
                    meta,
                    // 驱动面:在的真路径 + 照片项(0x07 导出)+ 服务项(0x09
                    // 导出)——虚拟半边逐件导出在驱动内
                    UploadSource::Mixed {
                        paths: present_files,
                        photo,
                        serve,
                    },
                    src_inputs,
                    missing,
                    dropped,
                )
            }
            UploadSource::Bridge(items) => {
                let mut seen = HashSet::with_capacity(items.len());
                for it in &items {
                    if it.r#ref.is_empty() {
                        return Err(format!("条目 ref 不能为空: {}", it.rel));
                    }
                    if !mtdss_core::protocol::manifest::validate_rel_path(&it.rel) {
                        return Err(format!("条目 rel 非法: {}", it.rel));
                    }
                    if !seen.insert(it.rel.clone()) {
                        return Err(format!("重复 rel: {}", it.rel));
                    }
                }
                let mut rel_sizes = HashMap::with_capacity(items.len());
                let mut bytes_total = 0u64;
                for it in &items {
                    bytes_total += it.size;
                    rel_sizes.insert(it.rel.clone(), it.size);
                }
                let meta = JobMeta {
                    files_total: items.len() as u64,
                    bytes_total,
                    rel_sizes,
                    // rel 全集 = 条目声明面(清除/重发 diff 的原料,同路径形态)
                    rels: items.iter().map(|i| i.rel.clone()).collect(),
                    // 代表名:编排携名采纳 / 规则自算(同 Paths 臂注)
                    name: if display_name.is_empty() {
                        representative_name(&items[0].rel, items.len())
                    } else {
                        display_name.to_string()
                    },
                    src: items
                        .iter()
                        .map(|i| format!("bridge://{}", i.r#ref))
                        .collect::<Vec<_>>()
                        .join(", "),
                    dst: format!("{to}:{dir}"),
                    src_job: String::new(),
                };
                // src_paths 序列化:bridge 条目 → `bridge://{ref}` 串(P2
                // 重发/清除语义原样承袭;rel 独立在 rec.rels 面)
                let src_paths = items
                    .iter()
                    .map(|i| format!("bridge://{}", i.r#ref))
                    .collect();
                (
                    meta,
                    UploadSource::Bridge(items),
                    src_paths,
                    Vec::new(),
                    Vec::new(),
                )
            }
        };

        let id = match explicit_id {
            Some(id) => {
                if lock_ok(&self.map).contains_key(&id) {
                    return Err(format!("任务 id 已存在,拒绝编排回显: {id}"));
                }
                // 计数器前推(评审 Critical#1a):外部 id 若为纯数字且 ≥ 自增
                // 面计数器,立即把计数器推到它之上——否则后续自增 mint 会
                // 造出同号作业,注册表插入静默覆盖回显条目(驱动 JoinHandle
                // 丢失、作业孤儿化)。命名空间 id(现役操作端形态)不含纯数
                // 字,天然不撞;此守卫兜住旧版/异常的纯数字回显。
                if let Ok(n) = id.parse::<u64>() {
                    self.next_id.fetch_max(n.saturating_add(1), Ordering::Relaxed);
                }
                id
            }
            None => self.next_id.fetch_add(1, Ordering::Relaxed).to_string(),
        };
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let pause = PauseGate::new();
        let core = Arc::new(JobCore::new(
            id.clone(),
            "upload",
            meta,
            state.events(),
            self.count.clone(),
            store.clone(),
        ));
        // 建队原子段:首帧事件(queued)在插入注册表前发出——job_id 尚未
        // 返回给调用方,不存在「外部已见事件却查无此业」的窗口。
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        // 建卡即落盘(v2-P2 Task 4,spec §4.1):queued 全字段入 store。
        // 先于驱动起步,窗口内崩溃至多回退为 interrupted(无损);编排
        // 回显(被动收件)store=None 不持久化——记录只在发起端。
        if let Some(store) = store.as_ref() {
            store.upsert(&TaskRec {
                id: id.clone(),
                kind: "upload".into(),
                name: core.meta.name.clone(),
                from_dev: state.self_device_id().unwrap_or_default(),
                to_dev: to.to_string(),
                src_paths,
                target_dir: dir.to_string(),
                policy_skip: policy.skip.clone(),
                policy_overwrite: policy.overwrite.clone(),
                cut: cut_src,
                rels: core.meta.rels.clone(),
                files_total: core.meta.files_total,
                bytes_total: core.meta.bytes_total,
                state: "queued".into(),
                created_ms: epoch_ms(),
                ..Default::default()
            });
        }
        // spawn 至插入之间无 await 点:spawn 不会立即执行,插入先于驱动
        // 首步,transfer.cancel 不存在找不到条目的竞窗。驱动包监督网(supervise_
        // driver):panic 意外退出 → failed 收口,JoinHandle 语义不变。块内
        // shadow:借用形参(&state/&to/&dir)先定形为 owned,core/pause 另
        // 克隆给驱动任务,块外原绑定留给 JobHandle。
        let driver = {
            let state = state.clone();
            let core = core.clone();
            let pause = pause.clone();
            let to = to.to_string();
            let dir = dir.to_string();
            tokio::spawn(supervise_driver(
                core.clone(),
                async move {
                    upload_driver(
                        state,
                        core,
                        UploadJob {
                            // 驱动面源表 = present(部分预检滤后)或 bridge 原条目;
                            // src_paths 建卡取原参数全列表(翻新原料不缩水)
                            source: driver_source,
                            to,
                            dir,
                            policy,
                            cut_src,
                            missing,
                            dropped,
                        },
                        pause,
                        cancel_rx,
                    )
                    .await
                },
            ))
        };
        self.insert_job(
            id.clone(),
            JobHandle {
                core,
                pause,
                cancel_tx,
                task: Mutex::new(Some(driver)),
                round: Mutex::new(None),
            },
        );
        Ok(id)
    }

    /// 接受跨设备编排(ctrl `orchestrate` 响应分支,Task 7):在**源端**
    /// 起一个 upload 作业,回显操作端预先注册的 job_id(ConnectRequest 随
    /// 之携带,操作端 resident loop 据 id 绑定路由)。现役操作端 id 带
    /// 操作端命名空间(`opDev:seq`,见 `start_download`),与源端自身自增
    /// 键空间天然隔离;旧版纯数字 id 仍按原样回显(存在即拒 + 计数器前
    /// 推兜底,见 `start_upload_internal`)。`display_name` 为操作端编排
    /// 下发的任务代表名(V3-1 §6):非空 = 回显卡采纳(两端同名),空
    /// (旧端编排)回退现状 = 按代表名规则自算。校验:job_id 非空(空 id 无法
    /// 回绑)、to_device 非空、id 未被占用;其余校验(路径存在性/目录形
    /// 态/策略上限/登录)沿用 start_upload 的同步反馈面,失败文案经
    /// OrchestrateResponse.detail 回给操作端落 failed。`old_rels` 非空 =
    /// 重发编排(v2-P2 Task 8,reinitiate download/remote_copy 的源端半边):
    /// partial 预检模式(顶层已消失项收进 missing,dropped 由本端驱动推流
    /// 前统一清接收端残留);空 = 普通首发。
    #[allow(clippy::too_many_arguments)] // 编排回显面参数齐平 OrchestrateRequest 契约形态(重发侧多 old_rels 一位)
    pub(crate) async fn accept_orchestration(
        &self,
        state: &Arc<DaemonState>,
        job_id: &str,
        to_device: &str,
        paths: &[String],
        target_dir: &str,
        policy: TransferPolicy,
        old_rels: &[String],
        display_name: &str,
    ) -> Result<(), String> {
        if job_id.is_empty() {
            return Err("orchestrate 缺 job_id(无法回绑)".into());
        }
        if to_device.is_empty() {
            return Err("orchestrate 缺 to_device".into());
        }
        let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        // cut 恒 false:download/remote_copy 的剪切收尾在操作端(成功后对
        // 源端 ctrl delete),源端 upload 驱动不动源。store=None:编排回显
        // 是**被动收件面**(spec §2 记录只在发起端)——源端不建持久记录。
        self.start_upload_internal(
            state,
            Some(job_id.to_string()),
            UploadSource::Paths(files),
            to_device,
            target_dir,
            policy,
            false,
            None,
            old_rels,
            display_name,
        )
        .await?;
        Ok(())
    }

    /// 重新发起(重发,v2-P2 Task 6/8 + P4a T2 收件箱重发分区):持久记录
    /// 校验 → 摘旧记录 → 以原参数加新 job_id 翻新建卡重发。**不自动复活**:
    /// 一次调用一次驱动;对端离线照普通作业退避口径(可注入预算),耗尽标
    /// 失败。
    ///
    /// 校验:记录存在;kind ∈ {upload,download,remote_copy};state ∈
    /// {failed,interrupted}(已完成不开,running/paused/queued 拒——单测
    /// `reinitiate_rejects_done_and_running` 钉死)。**P4a T2 收件箱放行
    /// 面**(spec §6.3 裁定 3):download + target_dir=收件箱哨兵的记录先
    /// 预扫暂存分区([`crate::inbox_dest::republish_partition`]),分区为
    /// **republish-only(缺失集空、staged 非空)时 cancelled 亦放行**——
    /// republish 资格=暂存记录 done,**不限任务显示态**(数据在本地,拒发
    /// 布即无理;P2 的「cancelled 拒重发」约束的是**网络重发**,本地发布
    /// 经「重新发起」入口分流,语义注释钉 spec §6.3);混合/纯网络分区仍
    /// 沿 P2 门(cancelled 拒——网络相不得因发布分流而复活)。
    ///
    /// **幂等门(评审 carry)**:`store.get` 返回克隆,并发 reinitiate 可能
    /// 双双过校验门 → `remove` 的命中返回值是唯一原子裁决:未命中 = 已被
    /// 并发重发摘走,按存在性报错,不造第二个并行驱动(单测
    /// `reinitiate_concurrent_calls_mint_exactly_one_job` 钉死)。
    ///
    /// 翻新换 id:旧记录 `store.remove` 后新 id 由自增面铸造——注册表无驱
    /// 逐,同号再插入会静默覆盖旧条目(驱动 JoinHandle 丢失);计数器播种
    /// /回显前推保证新 id 高于全部历史 id(单测
    /// `reinitiate_upload_survives_stale_peer_job_id` 钉死)。记录面以新 id
    /// 重新建卡(原 src_paths 等参数原样携带,upload 的 rels 换新预扫集;
    /// download/remote_copy 建卡 rels 空,待重发轮 job_query 回填——
    /// **收件箱重发例外:rels 原样携带**,分区语义见
    /// [`Jobs::start_download_republish`])。
    ///
    /// 记录面两守(终审修复):摘旧成功即同步逐出该 id 的终态 live 行(行
    /// 随记录走,不再幽灵至重启,见 [`Jobs::evict_terminal`]);起动失败(全
    /// 源消失「无可传内容」/未登录等)原记录回插——记录不自动删除(spec
    /// 裁定 6;单测 `reinitiate_all_sources_missing_keeps_record` 钉死)。
    ///
    /// 四类分臂:
    /// - **upload**(T6):本地 partial 预检,`old_rels = rec.rels`,已消失
    ///   项收进 missing、dropped 推流前尽力清对端残留。
    /// - **download 非收件箱 / remote_copy**(T8):重发编排——orchestrate
    ///   携 `old_rels = rec.rels` 给源端,源端以同一 partial 机制预检,
    ///   dropped 由**源端**在推流前统一清接收端残留(spec §5.1);rec.rels
    ///   空(尚未回填)= 退化重发,行为正确只是残留清理面窄。
    /// - **download 收件箱**(P4a T2,spec §6.3):**重发分区**——预扫暂存
    ///   记录:done 未发布件 → staged(纯本地 republish 分支,免登录/免
    ///   对端,直接驱动协调器重发 fs.publish);缺失件 → missing(走既有
    ///   网络分支);done 已发布件 → 无动作面(网络相经 0x04 在场查询
    ///   Skip 维持)。**同一新 job** 翻新承载两相
    ///   ([`Jobs::start_download_republish`]);分区保证 staged 件永不进
    ///   接收集——引擎 Full 截断与 unique_target 改名 "(1)" 均无从触及。
    pub(crate) async fn reinitiate(
        &self,
        state: &Arc<DaemonState>,
        id: &str,
    ) -> Result<String, String> {
        let rec = state
            .tasks()
            .get(id)
            .ok_or_else(|| format!("任务不存在,无法重新发起: {id}"))?;
        if !matches!(rec.kind.as_str(), "upload" | "download" | "remote_copy") {
            return Err(format!("任务种类不可重新发起: {}", rec.kind));
        }
        // 收件箱 download 记录的重发分区(P4a T2,spec §6.3):预扫私有暂存
        // 记录(阻塞 fs 面,落线程池)——done 未发布且终件在场 → staged;
        // 无记录/未完成/终件缺失 → missing;已发布 → 无动作面。分区先于
        // 资格门:republish-only 的 cancelled 放行需要分区结果(见函数文
        // 档);非收件箱记录零开销直过(分区两集恒空)。
        let inbox = rec.kind == "download"
            && rec.target_dir == mtdss_core::transport::intake::INBOX_SENTINEL;
        let (staged, missing): (Vec<crate::inbox_dest::PublishItem>, Vec<String>) = if inbox {
            let staging = state.inbox_staging();
            let rels = rec.rels.clone();
            tokio::task::spawn_blocking(move || {
                crate::inbox_dest::republish_partition(&staging, &rels)
            })
            .await
            .map_err(|e| format!("重发分区扫描任务收尾失败: {e}"))?
        } else {
            (Vec::new(), Vec::new())
        };
        // 缺失集空且 staged 非空 = 纯本地重发布(网络相不起,免登录/免对端)
        let republish_only = inbox && !staged.is_empty() && missing.is_empty();
        if !matches!(rec.state.as_str(), "failed" | "interrupted")
            && !(republish_only && rec.state == "cancelled")
        {
            return Err(format!(
                "任务不可重新发起(仅失败/中断可重发,当前 {}): {id}",
                rec.state
            ));
        }
        // 幂等门:remove 命中=false = 并发重发已摘走记录,存在性报错(见
        // 上方文档;get→remove 之间的窗口由 TaskStore 锁内原子裁决收口)
        if !state.tasks().remove(id) {
            return Err(format!("任务不存在,无法重新发起: {id}"));
        }
        // 摘旧成功 → 终态 live 行同步逐出(终审修复#2:行随记录走,不再
        // 幽灵至重启;驱动已终态,安全面见 evict_terminal)
        self.evict_terminal(id);
        let policy = TransferPolicy {
            skip: rec.policy_skip.clone(),
            overwrite: rec.policy_overwrite.clone(),
        };
        // 四类分臂起动重发;起动失败(全源消失「无可传内容」/未登录等)→
        // 原记录回插(终审修复#1:记录不自动删除,spec 裁定 6——否则记录
        // 无声蒸发,对端 .mtdss 残留也失去清除入口),保持 failed/interrupted
        // 等用户重试。
        let started = match rec.kind.as_str() {
            // bridge 形态的记录(src_paths 为 `bridge://{ref}` 串)同样落
            // 此臂:引用不可当路径预扫 → partial 预检全 missing →
            // 「无可传内容」Err,原记录回插保留——P2 重发语义原样承袭
            // (优雅失败,不 panic;实机语义见计划 T10「分享件重发=源已
            // 不存在」)
            "upload" => {
                let files: Vec<PathBuf> = rec.src_paths.iter().map(PathBuf::from).collect();
                self.start_upload_internal(
                    state,
                    None,
                    UploadSource::Paths(files),
                    &rec.to_dev,
                    &rec.target_dir,
                    policy,
                    rec.cut,
                    Some(state.tasks()),
                    &rec.rels,
                    "",
                )
                .await
            }
            // 收件箱 download(P4a T2):重发分区翻新——同一新 job 承载
            // republish 相(staged 集纯本地重发布,先于网络相落定)+ 网络
            // 相(缺失集走既有编排);dir 沿记录哨兵原值(重放信任原判,
            // 见 starter 文档)。
            "download" if inbox => {
                self.start_download_republish(state, &rec, staged, republish_only)
            }
            // download/remote_copy 重发 = 翻新 + 原参数 + old_rels=rec.rels
            // 重发编排:start_download/start_remote_copy 同步建卡并 spawn
            // 驱动,驱动 orchestrate 携旧 rel 集,源端 partial 预检 + dropped
            // 统一清接收端残留(spec §5.1)。
            "download" => self.start_download(
                state,
                &rec.from_dev,
                rec.src_paths.clone(),
                &rec.target_dir,
                policy,
                rec.cut,
                &rec.rels,
            ),
            "remote_copy" => self.start_remote_copy(
                state,
                &rec.from_dev,
                rec.src_paths.clone(),
                &rec.to_dev,
                &rec.target_dir,
                policy,
                rec.cut,
                &rec.rels,
            ),
            _ => unreachable!("上方 matches 已收口种类"),
        };
        // 重发显示下限(smoke 票⑤):旧记录断点先托新卡(扫描期即显断点
        // 位;与引擎 Resume 种子同口径 max 衔接)——三网络臂统一,republish
        // 纯本地臂不经此(无扫描窗)。
        let (old_bytes, old_files) = (rec.bytes_done, rec.files_done);
        match started {
            Ok(new_id) => {
                if !republish_only {
                    state.jobs().reinitiate_floor(&new_id, old_bytes, old_files);
                }
                Ok(new_id)
            }
            Err(e) => {
                state.tasks().upsert(&rec);
                Err(e)
            }
        }
    }

    /// 清除一条任务记录并回收其残留面(transfer.clear,spec §5.2「各清各
    /// 的」;api 层码位映射见 [`ClearErr::rpc`]):
    ///
    /// - **记录存在性在 store 判定**:不在 store 的 id(不存在/已被并发
    ///   清除或翻新)清除即报不存在。
    /// - **终态均可清**(v2-P5 T5b,Ruling K:原「done 拒清」与 spec
    ///   「清除已完成」正面冲突,引擎侧放开;proto 不动)——done/failed/
    ///   interrupted/cancelled 走同一清除路径:记录从 transfer.list 摘除
    ///   前先尽力回收残留面。残留回收与终态种类同规则(见下),不再区分
    ///   done 与其余终态。
    /// - **live 态拒清**(queued/running/paused/publishing,评审 Important):
    ///   进行中清除会搅在途传输面,且驱动回写会重建记录(清除效果不持
    ///   久)——请先取消或等待终态;门在空 rels 短路之前(download 当期
    ///   rels 恒空,位置错了会被绕过)。
    /// - **rels 为空** → 直接删记录(无可清面;download 的 rels 待 Task 8
    ///   job_query 回填,当期建卡为空,清除走此退化路径)。
    /// - **download** → 本地残留清理(目标目录 `.mtdss` 记录与 `.part`;
    ///   收件箱记录 P4a 起清私有暂存区 `{home}/inbox-staging`——记录 +
    ///   `.part` + 未发布暂存终件,经 `inbox_dest::cleanup_inbox`;
    ///   恒可执行,不依赖对端在线)→ 删记录。
    /// - **upload/remote_copy(含 cancelled/done 终态)** → 对端
    ///   `cleanup_outbox(dir, rels)` 回执 Ok 才删本地记录;对端离线 →
    ///   [`ClearErr::PeerOffline`],任务保留可重试(done 的对端残留通常
    ///   已在收妥时消费,回执 cleaned=0 照常 Ok)。
    ///
    /// 删除成功的每条路径,该 id 的终态 live 条目同步逐出注册表(终审修复
    /// #2:行随记录走,不再幽灵至重启;见 [`Jobs::evict_terminal`] 的安全
    /// 面)。live 态作业被拒清门挡住,不经任何删除路径;失败/保留路径不清
    /// live 面(行留着,按钮可重试清除)。
    pub(crate) async fn clear(&self, state: &Arc<DaemonState>, id: &str) -> Result<(), ClearErr> {
        let rec = state
            .tasks()
            .get(id)
            .ok_or_else(|| ClearErr::Other(format!("任务不存在,无法清除: {id}")))?;
        if matches!(rec.state.as_str(), "queued" | "running" | "paused" | "publishing") {
            // live 态拒清(spec §5.2 可用性矩阵:进行中只有暂停·取消):进行
            // 中清除会搅在途传输面(upload 臂在对端仍接收时删其 `.mtdss`/
            // `.part`,publishing 臂在协调器发布中途删暂存件与记录),且
            // store.remove 后驱动进度/终态回写经 store_sync 重建记录——Ok
            // 而清除效果不持久。位置在空 rels 短路**之前**:download 当期
            // rels 恒空,门放短路之后会被绕过;Task 8 回填 rels 后运行中
            // download 的清除会真删在途接收文件,危害只增不减。
            return Err(ClearErr::Other(format!(
                "任务进行中,请先取消或等待结束: {id}"
            )));
        }
        if rec.rels.is_empty() {
            // 无可清面(含 download 待回填的退化路径):直接删记录,不触网络
            state.tasks().remove(id);
            self.evict_terminal(id);
            return Ok(());
        }
        match rec.kind.as_str() {
            "download" => {
                // 本地残留清理(阻塞 fs 面,落线程池,与 ctrl 面同一收口
                // 纪律):普通记录清目标目录 `.mtdss`;收件箱记录(P4a,
                // target_dir == INBOX_SENTINEL)的残留面在私有暂存区
                // `{home}/inbox-staging(记录 + `.part` + 已落定未发布的
                // 暂存终件)——经 inbox_dest 的 cleanup_inbox 一并回收
                // (含 InboxDestIo 的构造面)。恒可执行,不依赖对端在线。
                let rels = rec.rels.clone();
                let cleaned = if rec.target_dir
                    == mtdss_core::transport::intake::INBOX_SENTINEL
                {
                    let staging = state.inbox_staging();
                    let queries = self.dest_queries().clone();
                    tokio::task::spawn_blocking(move || {
                        crate::inbox_dest::cleanup_inbox(&staging, &rels, &queries)
                    })
                    .await
                    .map_err(|e| ClearErr::Other(format!("清理任务收尾失败: {e}")))?
                } else {
                    let dir = PathBuf::from(&rec.target_dir);
                    tokio::task::spawn_blocking(move || {
                        mtdss_core::transport::intake::cleanup_rels(
                            &mtdss_core::transport::intake::FsDestIo::new(&dir),
                            &rels,
                        )
                    })
                    .await
                    .map_err(|e| ClearErr::Other(format!("清理任务收尾失败: {e}")))?
                };
                tracing::debug!(job = %id, cleaned, "download 清除:本地残留已清");
                state.tasks().remove(id);
                self.evict_terminal(id);
                Ok(())
            }
            // upload/remote_copy 同臂:残留在接收端,对端清完回执 Ok 才删
            // 本地记录;离线可重试,其余对端/本地失败同样保留(仅 Ok 删)。
            "upload" | "remote_copy" => {
                match state
                    .ctrl()
                    .cleanup_outbox(state, &rec.to_dev, &rec.target_dir, &rec.rels)
                    .await
                {
                    Ok(cleaned) => {
                        tracing::debug!(job = %id, cleaned, "清除:对端残留已清");
                        state.tasks().remove(id);
                        self.evict_terminal(id);
                        Ok(())
                    }
                    Err(CtrlErr::PeerOffline(m)) => Err(ClearErr::PeerOffline(m)),
                    Err(e) => {
                        let (_, msg) = e.rpc();
                        Err(ClearErr::Other(msg))
                    }
                }
            }
            other => Err(ClearErr::Other(format!(
                "任务种类不可清除(无残留面语义): {other}"
            ))),
        }
    }

    /// 起一个 download 作业(Task 7):注册 queued 卡 → spawn 驱动(orchestrate
    /// → 轮进度经绑定路由 → job_query 周期探测源端终局)→ spawn 取消通知哨
    /// (cancelled 终态后 best-effort 通知源端停驱动重试;独立任务不受驱动
    /// abort 影响)。`old_rels` 非空 = 重发编排(v2-P2 Task 8):orchestrate
    /// 携旧 rel 集,源端 partial 预检 + dropped 由源端统一清本端残留。
    ///
    /// 校验:device 不得是本机(本机复制请用 local_copy,api 层已拒,此处
    /// 兜底);paths 非空;dir 合法(本机落盘目录,Task 1 绝对形态口径);
    /// 策略上限;须已登录(orchestrate 经 ctrl 打洞需要会话)。计数面:数
    /// 据在远端,预扫不可为——files/bytes 总数恒 0(未知),RecvProgress
    /// 逐步填 done/bytes。
    #[allow(clippy::too_many_arguments)] // 构造面吃下首发与重发编排两侧的参数面(重发侧多 old_rels 一位)
    pub(crate) fn start_download(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        paths: Vec<String>,
        dir: &str,
        policy: TransferPolicy,
        cut: bool,
        old_rels: &[String],
    ) -> Result<String, String> {
        if state.self_device_id().as_deref() == Some(device) {
            return Err("下载源设备不能是本机(本机复制请用 local_copy)".into());
        }
        if paths.is_empty() {
            return Err("paths 不能为空".into());
        }
        // v2-P3 T6 收件箱哨兵:移动端(android+ios,2026-11-26 对齐)download
        // 的 dir 允许 INBOX_SENTINEL
        // (目的地 = 收件箱,ConnectRequest 定向哨兵,接收端 resident loop
        // 哨兵路由接 InboxDestIo——P4a 私有暂存 {home}/inbox-staging);桌面
        // (Windows/Linux host)不接受,「dir 非法」既有文案即防串台守卫
        // (契约 golden transfer.start.download-inbox 钉死该形态)。桌面
        // 判定路径零变化(cfg! 恒 false)。
        if !crate::flow::absolute_form(dir) && !inbox_dir_ok(dir) {
            return Err(format!("dir 非法(须为绝对路径,Task 1 口径): {dir}"));
        }
        check_policy_limits(&policy)?;
        if state.session().is_none() {
            return Err("未登录,请先 login.verify".into());
        }
        let src = format!("{device}:{}", paths.join(", "));
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            // 数据在远端,预扫不可为:空集待 Task 8 job_query 回填
            rels: Vec::new(),
            name: representative_name(&paths[0], paths.len()),
            src,
            dst: dir.to_string(),
            src_job: String::new(),
        };

        // id 命名空间(Task 7 修复:评审 Critical#1):`<本机 device_id>:<序号>`。
        // 下载 id 会经 orchestrate 回显进**源端**注册表,并与操作端 resident
        // loop 的 bind 键复用——裸数字 id 与源端自身作业计数同键空间:
        // ① 源端既有任意作业(一笔 legacy send 即可)即撞号回绝编排;
        // ② 两台操作端并发同名序号互相污染。嵌入操作端 id 后,回显键只可能
        // 命中「本机接受过的该操作端编排」,自增面(纯数字)永不与之相撞。
        let id = match state.self_device_id() {
            Some(dev) => format!("{}:{}", dev, self.next_id.fetch_add(1, Ordering::Relaxed)),
            None => return Err("未登录,请先 login.verify".into()),
        };
        // 取消面:驱动内不 select 取消 watch(registry.cancel 的 abort 直接
        // 杀任务,orchestrate/轮询的每个 await 点即时生效),rx 仅留通道
        // 完整性;真正的远端止步由取消通知哨承担。
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        let pause = PauseGate::new();
        let core = Arc::new(JobCore::new(
            id.clone(),
            "download",
            meta,
            state.events(),
            self.count.clone(),
            Some(state.tasks()),
        ));
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        // 建卡即落盘(v2-P2 Task 4,发起端 = 本机操作端;rels 待 Task 8
        // job_query 回填,建卡为空)。
        state.tasks().upsert(&TaskRec {
            id: id.clone(),
            kind: "download".into(),
            name: core.meta.name.clone(),
            from_dev: device.to_string(),
            to_dev: state.self_device_id().unwrap_or_default(),
            src_paths: paths.clone(),
            target_dir: dir.to_string(),
            policy_skip: policy.skip.clone(),
            policy_overwrite: policy.overwrite.clone(),
            cut,
            state: "queued".into(),
            created_ms: epoch_ms(),
            ..Default::default()
        });
        // 块内 shadow 同 upload:借用形参定形 owned,块外原绑定留给
        // JobHandle 与取消哨(watchman 还要用 device)。
        let driver = {
            let state = state.clone();
            let core = core.clone();
            let pause = pause.clone();
            let src_device = device.to_string();
            let dir = dir.to_string();
            let job = DownloadJob {
                src_device,
                paths,
                dir,
                policy,
                cut,
                old_rels: old_rels.to_vec(),
            };
            tokio::spawn(supervise_driver(
                core.clone(),
                async move {
                    download_driver(state, core, job, pause).await
                },
            ))
        };
        // 取消通知哨:独立任务等本地终态,cancelled 即通知源端停驱动重试
        // (abort 杀不到;done/failed 自然退出)。哨无 JoinHandle 追踪——
        // 作业终态即自灭,生命周期有界。
        let watchman_state = state.clone();
        let watchman_id = id.clone();
        let watchman_device = device.to_string();
        tokio::spawn(async move {
            // Err = 无此作业(spawn 与注册表插入竞窗的早到情形——
            // 旧失败快照口径同样即刻返回,通知面无变化)
            let Ok(fin) = watchman_state.jobs().wait(&watchman_id).await else {
                return;
            };
            if fin.state != "cancelled" {
                return;
            }
            // best-effort:连接失败静默——源端驱动反正因收端断链失败,重试
            // 预算耗尽自然终态;cancel_job 只是让重试更早止步
            if let Err(e) = watchman_state
                .ctrl()
                .cancel_job(&watchman_state, &watchman_device, &watchman_id)
                .await
            {
                tracing::debug!(job = %watchman_id, detail = %e.rpc().1, "通知源端取消失败(忽略)")
            }
        });
        self.insert_job(
            id.clone(),
            JobHandle {
                core,
                pause,
                cancel_tx,
                task: Mutex::new(Some(driver)),
                round: Mutex::new(None),
            },
        );
        Ok(id)
    }

    /// 起一个收件箱 download 重发的翻新作业(P4a T2,reinitiate 专用入口,
    /// spec §6.3):**同一新 job** 同承两相——republish 相(对 staged 集直
    /// 接驱动发布协调器,免登录/免对端)与网络相(缺失集走既有 download
    /// 编排分支,[`download_network_phase`])。与 [`Jobs::start_download`]
    /// 的差异面:
    /// - **dir 沿记录原值(收件箱哨兵)不重验**:首发 start 已按平台验证过
    ///   (桌面 transfer.start 的哨兵拒收面由契约 golden
    ///   `transfer.start.download-inbox` 钉死,不受影响)——重放持久记录
    ///   信任原判;host e2e 由此可跑通 download 驱动的发布门合成(T1 拓扑
    ///   注的空窗由本入口补上);
    /// - **登录门按相收紧**:网络相须已登录(orchestrate 经 ctrl 打洞需要
    ///   会话;同步拒,记录回插由 reinitiate 收口);republish-only 纯本
    ///   地无此门(spec §6.3 免登录);
    /// - **记录 rels 原样携带**(分区语义,非 P2 的建卡空集):发布再失败
    ///   的重发记录可再分区,不退化为无 rel 集的空面;
    /// - **取消通知哨仅网络相装配**:纯本地无对端可通知(cancel_job 反而
    ///   违反免对端语义)。
    ///
    /// 校验:策略上限(防御性,首发已验);id 命名空间沿 download 口径
    /// (`<本机 device_id>:<序号>`;免登录态回退记录 to_dev——download 记录
    /// 的目标端即本机)。
    fn start_download_republish(
        &self,
        state: &Arc<DaemonState>,
        rec: &TaskRec,
        staged: Vec<crate::inbox_dest::PublishItem>,
        republish_only: bool,
    ) -> Result<String, String> {
        if !republish_only && state.session().is_none() {
            return Err("未登录,请先 login.verify".into());
        }
        let policy = TransferPolicy {
            skip: rec.policy_skip.clone(),
            overwrite: rec.policy_overwrite.clone(),
        };
        check_policy_limits(&policy)?;
        // id 命名空间:登录态取本机 device_id;免登录的纯本地重发布回退记录
        // to_dev(download 记录的目标端 = 首发时的本机 id,同 home 同身份)。
        let me = state
            .self_device_id()
            .unwrap_or_else(|| rec.to_dev.clone());
        let id = format!("{}:{}", me, self.next_id.fetch_add(1, Ordering::Relaxed));
        let src = format!("{}:{}", rec.from_dev, rec.src_paths.join(", "));
        let meta = JobMeta {
            // 计数面同 download 口径:数据/发布集无预扫面,RecvProgress 与
            // 发布协调器不产 Files/Bytes 事件——files/bytes 恒 0(未知)。
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: representative_name(
                rec.src_paths
                    .first()
                    .map(String::as_str)
                    .unwrap_or_default(),
                rec.src_paths.len(),
            ),
            src,
            dst: rec.target_dir.clone(),
            src_job: String::new(),
        };
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        let pause = PauseGate::new();
        let core = Arc::new(JobCore::new(
            id.clone(),
            "download",
            meta,
            state.events(),
            self.count.clone(),
            Some(state.tasks()),
        ));
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        // 建卡即落盘(v2-P2 Task 4 口径):rels 携带分区语义全集(见函数
        // 文档——后续重发可再分区;网络相的 job_query 回填非空时覆盖为源
        // 端新全集,等价或更新)。
        state.tasks().upsert(&TaskRec {
            id: id.clone(),
            kind: "download".into(),
            name: core.meta.name.clone(),
            from_dev: rec.from_dev.clone(),
            to_dev: me,
            src_paths: rec.src_paths.clone(),
            target_dir: rec.target_dir.clone(),
            policy_skip: policy.skip.clone(),
            policy_overwrite: policy.overwrite.clone(),
            cut: rec.cut,
            rels: rec.rels.clone(),
            state: "queued".into(),
            created_ms: epoch_ms(),
            ..Default::default()
        });
        let driver = {
            let state = state.clone();
            let core = core.clone();
            let pause = pause.clone();
            let job = InboxRepubJob {
                staged,
                republish_only,
                net: DownloadJob {
                    src_device: rec.from_dev.clone(),
                    paths: rec.src_paths.clone(),
                    dir: rec.target_dir.clone(),
                    policy,
                    cut: rec.cut,
                    // 网络相编排携旧 rel 全集(与既有 download 重发同口径:
                    // 源端 partial 预检 + dropped 统一清本端残留)。
                    old_rels: rec.rels.clone(),
                },
            };
            tokio::spawn(supervise_driver(core.clone(), async move {
                inbox_republish_driver(state, core, job, pause).await
            }))
        };
        // 取消通知哨仅网络相(纯本地无对端面;哨语义同 start_download)。
        if !republish_only {
            let watchman_state = state.clone();
            let watchman_id = id.clone();
            let watchman_device = rec.from_dev.clone();
            tokio::spawn(async move {
                let Ok(fin) = watchman_state.jobs().wait(&watchman_id).await else {
                    return;
                };
                if fin.state != "cancelled" {
                    return;
                }
                if let Err(e) = watchman_state
                    .ctrl()
                    .cancel_job(&watchman_state, &watchman_device, &watchman_id)
                    .await
                {
                    tracing::debug!(job = %watchman_id, detail = %e.rpc().1, "通知源端取消失败(忽略)")
                }
            });
        }
        self.insert_job(
            id.clone(),
            JobHandle {
                core,
                pause,
                cancel_tx,
                task: Mutex::new(Some(driver)),
                round: Mutex::new(None),
            },
        );
        Ok(id)
    }

    /// 起一个 remote_copy 作业(Task 8 A→B 编排):操作端 X 让 **from 设备**
    /// 把 paths 直传给 to 设备的 dir(数据不经 X 落地)。预扫(from 端逐源
    /// stat × to 端目标目录 list)在驱动内;编排/cancel_job/job_query/cut
    /// 收尾的 ctrl 对端都是 from。终局:本端卡片 1.5s 轮询 from 端
    /// job_query 即时映射(done 无宽限窗,见模块文档);done 且 cut → 对
    /// from 端 ctrl delete 源路径(回收优先,尽力而为)。
    ///
    /// 校验:from/to 都不得是本机(from=本机属 upload 面、to=本机属
    /// download 面,各有作业型,此处显式指路);from == to 拒(同机复制走
    /// ctrl copy 面,编排自发自收只会困死在自拨守卫上);paths 非空;dir
    /// 合法(to 设备视角绝对形态);策略上限;须已登录(id 命名空间要用)。
    /// 计数面:数据在远端两端之间,预扫不可为——files/bytes 总数恒 0(未
    /// 知)。id 命名空间沿 Task 7 修复口径(`<本机 device_id>:<序号>`,评审
    /// Critical#1):回显进 from 端注册表后,与 from 端自增面/其他操作端
    /// 永不撞号。`old_rels` 非空 = 重发编排(v2-P2 Task 8):orchestrate 携
    /// 旧 rel 集,from 端 partial 预检 + dropped 由 from 端统一清 to 端
    /// 残留(spec §5.1)。
    #[allow(clippy::too_many_arguments)] // 编排面参数齐平 IPC 契约形态(from/paths/to/dir/policy/cut)+ 重发侧 old_rels 一位
    pub(crate) fn start_remote_copy(
        &self,
        state: &Arc<DaemonState>,
        from: &str,
        paths: Vec<String>,
        to: &str,
        dir: &str,
        policy: TransferPolicy,
        cut: bool,
        old_rels: &[String],
    ) -> Result<String, String> {
        let me = state
            .self_device_id()
            .ok_or_else(|| "未登录,请先 login.verify".to_string())?;
        if from == me {
            return Err("源设备不能是本机(本机→设备请用 upload)".into());
        }
        if to == me {
            return Err("目标设备不能是本机(设备→本机请用 download)".into());
        }
        if from == to {
            return Err("源与目标不得是同一台设备(同机复制请用 copy 面)".into());
        }
        if paths.is_empty() {
            return Err("paths 不能为空".into());
        }
        // dir 属于目标设备(to),平台未知——平台无关绝对形态预检(见
        // start_upload_internal 同注)。
        if !crate::flow::remote_absolute_form(dir) {
            return Err(format!("dir 非法(须为绝对路径,Windows 或 Unix 形态): {dir}"));
        }
        check_policy_limits(&policy)?;
        let src = format!("{from}:{}", paths.join(", "));
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            // 数据在远端两端之间,预扫不可为:空集待 Task 8 job_query 回填
            rels: Vec::new(),
            name: representative_name(&paths[0], paths.len()),
            src,
            dst: format!("{to}:{dir}"),
            src_job: String::new(),
        };

        let id = format!("{}:{}", me, self.next_id.fetch_add(1, Ordering::Relaxed));
        // 取消面:驱动内不 select 取消 watch(registry.cancel 的 abort 直接
        // 杀任务,预扫/orchestrate/轮询的每个 await 点即时生效);远端止步
        // 由取消通知哨承担。
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        let pause = PauseGate::new();
        let core = Arc::new(JobCore::new(
            id.clone(),
            "remote_copy",
            meta,
            state.events(),
            self.count.clone(),
            Some(state.tasks()),
        ));
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        // 建卡即落盘(v2-P2 Task 4,发起端 = 本机操作端 X;rels 待 Task 8
        // job_query 回填,建卡为空)。
        state.tasks().upsert(&TaskRec {
            id: id.clone(),
            kind: "remote_copy".into(),
            name: core.meta.name.clone(),
            from_dev: from.to_string(),
            to_dev: to.to_string(),
            src_paths: paths.clone(),
            target_dir: dir.to_string(),
            policy_skip: policy.skip.clone(),
            policy_overwrite: policy.overwrite.clone(),
            cut,
            state: "queued".into(),
            created_ms: epoch_ms(),
            ..Default::default()
        });
        // 块内 shadow 同 upload(块外 from 还要给取消哨)。
        let driver = {
            let state = state.clone();
            let core = core.clone();
            let pause = pause.clone();
            let from_dev = from.to_string();
            let to_dev = to.to_string();
            let dir = dir.to_string();
            let job = RemoteCopyJob {
                from: from_dev,
                paths,
                to: to_dev,
                dir,
                policy,
                cut,
                old_rels: old_rels.to_vec(),
            };
            tokio::spawn(supervise_driver(
                core.clone(),
                async move {
                    remote_copy_driver(state, core, job, pause).await
                },
            ))
        };
        // 取消通知哨(同 download):本地 cancelled 终态后 best-effort 通知
        // from 端停驱动重试(abort 杀不到;done/failed 自然退出,生命周期
        // 有界)。连接失败静默——from 端驱动因操作端不再轮询也不影响数据面,
        // cancel_job 只是让它更早止步。
        let watchman_state = state.clone();
        let watchman_id = id.clone();
        let watchman_from = from.to_string();
        tokio::spawn(async move {
            // Err 口径同 download 哨(spawn/插入竞窗早到即刻返回)
            let Ok(fin) = watchman_state.jobs().wait(&watchman_id).await else {
                return;
            };
            if fin.state != "cancelled" {
                return;
            }
            if let Err(e) = watchman_state
                .ctrl()
                .cancel_job(&watchman_state, &watchman_from, &watchman_id)
                .await
            {
                tracing::debug!(job = %watchman_id, detail = %e.rpc().1, "通知源端取消失败(忽略)")
            }
        });
        self.insert_job(
            id.clone(),
            JobHandle {
                core,
                pause,
                cancel_tx,
                task: Mutex::new(Some(driver)),
                round: Mutex::new(None),
            },
        );
        Ok(id)
    }

    /// 起一个 local_copy 作业(Task 7;M4b 移交债①收策略):本机复制/移动
    /// (spawn_blocking 跑 core fs 策略版 `copy_paths_with`/`move_entries_
    /// with`,与传输面同一匹配口径)。纯本地操作**不要求登录**;校验:
    /// paths 非空、dir 存在且为目录、dir 合法(绝对形态)、策略上限(与
    /// upload/download/remote_copy 同一收口——api 层 policy_from_params 已
    /// 校验,此处兜底保持「语义校验在 jobs 注册表收口」纪律)、预扫非空
    /// (同步反馈面)。
    pub(crate) async fn start_local_copy(
        &self,
        state: &Arc<DaemonState>,
        paths: Vec<PathBuf>,
        dir: &str,
        cut: bool,
        policy: TransferPolicy,
    ) -> Result<String, String> {
        if paths.is_empty() {
            return Err("paths 不能为空".into());
        }
        // dir 属于**接收设备**(与 upload 同口径:平台未知,平台无关绝对
        // 形态 + 收件箱哨兵放行——快速发送远端臂/mixed 远端组恒发哨兵,
        // 2026-11-16 前用严格 absolute_form 把哨兵拒成「dir 非法」,转发
        // 根本没发出去;真合法性由接收端落地判定,同 upload 注释)
        if !crate::flow::remote_absolute_form(dir) {
            return Err(format!("dir 非法(须为绝对路径,Task 1 口径): {dir}"));
        }
        check_policy_limits(&policy)?;
        // 目录存在性检查 + 预扫:全树 rel(只读元数据)——files/bytes 总数
        // 与完成补齐表(都是阻塞调用,落线程池,直跑占死 async worker;
        // 目录缺失的业务文案原样保留)
        let scan_paths = paths.clone();
        let scan_dir = dir.to_string();
        let rels = tokio::task::spawn_blocking(move || -> Result<Vec<(String, bool, u64)>, String> {
            if !std::path::Path::new(&scan_dir).is_dir() {
                return Err(format!("目标目录不存在或不是目录: {scan_dir}"));
            }
            Ok(crate::ops::local_tree_rels(&scan_paths))
        })
        .await
        .map_err(|e| format!("扫描任务失败: {e}"))??;
        let mut rel_sizes = HashMap::new();
        let mut files_total = 0u64;
        let mut bytes_total = 0u64;
        for (rel, is_dir, size) in &rels {
            if !is_dir {
                files_total += 1;
                bytes_total += *size;
                rel_sizes.insert(rel.clone(), *size);
            }
        }
        // §15.3:空目录是合法复制项(copy_tree 原生建空目录)——「无可复制
        // 内容」收窄为预扫 rel 全集为空(输入缺失/全为符号链接)
        if rels.is_empty() {
            return Err("无可复制内容(输入缺失或全为符号链接)".into());
        }
        let src = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(", ");
        let meta = JobMeta {
            files_total,
            bytes_total,
            rel_sizes,
            rels: rels.iter().map(|(rel, _, _)| rel.clone()).collect(),
            name: representative_name(&paths[0].to_string_lossy(), paths.len()),
            src,
            dst: dir.to_string(),
            src_job: String::new(),
        };

        let id = self.next_id.fetch_add(1, Ordering::Relaxed).to_string();
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        let pause = PauseGate::new();
        // store=None:本机复制无远端面,不入持久层(spec §2,会话级)。
        let core = Arc::new(JobCore::new(
            id.clone(),
            "local_copy",
            meta,
            state.events(),
            self.count.clone(),
            None,
        ));
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        // 块内 shadow 同 upload(dir 为借用形参,先定形 owned)。
        let driver = {
            let core = core.clone();
            let pause = pause.clone();
            let dir = dir.to_string();
            tokio::spawn(supervise_driver(
                core.clone(),
                async move {
                    local_copy_driver(
                        core,
                        LocalCopyJob {
                            paths,
                            dir,
                            cut,
                            policy,
                        },
                        pause,
                    )
                    .await
                },
            ))
        };
        self.insert_job(
            id.clone(),
            JobHandle {
                core,
                pause,
                cancel_tx,
                task: Mutex::new(Some(driver)),
                round: Mutex::new(None),
            },
        );
        Ok(id)
    }

    /// 注册匿名 incoming 卡(Task 7,常驻接收循环调用):ConnectRequest 不
    /// 带 job_id(legacy send / 对端无任务面)→ 建 kind="incoming" 卡并绑定
    /// 轮,让每笔传输都有可见卡片。`display_name` 为来件携带的任务代表名
    /// (V3-1 §6):非空 = 采纳为卡名(PC「接收乱名」收敛——旧名=来源设备
    /// id 串);空(旧端来件,接收端无输入清单无法自算代表名)回退设备
    /// 目录快照的对端设备名(登录名;快照缺席/无名退来源设备 id 兜底,
    /// V3-6 §6-6「分享任务名数字」双保险)。计数面同 download
    /// (远端数据,总数未知,RecvProgress 逐步填)。`src_job` 为来件
    /// ConnectRequest 携带的发送端作业 id(spec §7-3):非空 = 记入卡面供
    /// 重试轮幂等查重([`Jobs::find_live_incoming`] 双键复用——命中时调用
    /// 方根本不走本构造,首笔卡名一经定形,重试轮不覆写);空 = legacy 来
    /// 件(恒新卡)。本函数自身不做查重:命中与否由调用方先查后建。
    ///
    /// 持久化(v3p6 §5.1-4,spec §2「记录只在发起端」扩面):建卡即全字段
    /// 落盘(store=Some)——daemon 重启丢失收件历史的实机票收口;终态经
    /// transition→store_sync 写穿,重启非终态标「中断」(与发起端记录同
    /// 语义)。src_job 入记录(v3p6 Task 11):重启后的续传轮按同键回查
    /// 前代中断断面做进度种子([`TaskStore::incoming_progress_seed`])。
    /// 恢复面无 live 卡,重试轮查重恒不命中,重试 = 新卡(重启前轮已死,
    /// 语义自洽)——新卡经种子承前代断面,显示面不回 0。
    ///
    /// 进度种子(v3p6 Task 11,spec §7-4「续传进度语义」):非空 src_job
    /// 时查两路前代断面——进程内 failed 卡逐文件精确移植
    /// ([`Jobs::failed_incoming_progress`])与 store 中断/失败断面聚合下限
    /// (跨进程形态),见 [`JobCore::seed_progress`];显示面跨轮累计,新卡
    /// 不从 0 起显。空 src_job(legacy)无键可查,不播种(重试 = 新传输
    /// 观感,与「恒新卡」现状一致)。
    pub(crate) fn register_incoming(
        &self,
        state: &Arc<DaemonState>,
        from: &str,
        dir: &Path,
        display_name: &str,
        src_job: &str,
    ) -> String {
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            // 被动收件无预扫面:显示名取来件代表名(V3-1 §6,非空采纳——
            // PC「接收乱名/ID 串」收敛);缺省(旧端来件)回退设备目录快照
            // 的对端**设备名**(登录名,人类可读;快照缺席/无名退来源设备
            // id 兜底——V3-6 §6-6「分享任务名数字」双保险,空名卡不再显
            // 32 hex id 串)
            name: if display_name.is_empty() {
                state.peer_device_name(from).unwrap_or_else(|| from.to_string())
            } else {
                display_name.to_string()
            },
            src: from.to_string(),
            dst: dir.to_string_lossy().into_owned(),
            src_job: src_job.to_string(),
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed).to_string();
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        let pause = PauseGate::new();
        let core = Arc::new(JobCore::new(
            id.clone(),
            "incoming",
            meta,
            state.events(),
            self.count.clone(),
            Some(state.tasks()),
        ));
        // 续传种子(spec §7-4):进程内前代逐文件断面 + store 断面下限,
        // 先于首帧 emit——种子值随建卡帧出门,卡片从出生即累计口径。
        if !src_job.is_empty() {
            let rel_seed = self.failed_incoming_progress(src_job, from);
            let store_seed = state.tasks().incoming_progress_seed(from, src_job);
            if rel_seed.is_some() || store_seed.is_some() {
                let (fb, done) = rel_seed.unwrap_or_default();
                let (bf, ff) = store_seed.unwrap_or((0, 0));
                core.seed_progress(fb, done, bf, ff);
            }
        }
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        // 建卡即落盘(v3p6 §5.1-4,与 upload/download 建卡点同口径):
        // queued 全字段入 store;被动收件无预扫/原料面(src_paths/rels 空,
        // 总数 0 由 RecvProgress 逐步填)。窗口内崩溃至多回退为 interrupted
        // (无损);计数水位随同一次 upsert 前推落盘(见 TaskStore::upsert)。
        state.tasks().upsert(&TaskRec {
            id: id.clone(),
            kind: "incoming".into(),
            name: core.meta.name.clone(),
            from_dev: from.to_string(),
            to_dev: core.meta.dst.clone(),
            src_paths: Vec::new(),
            target_dir: core.meta.dst.clone(),
            // 续传种子同键面(Task 11):src_job 入记录,重启后的续传轮
            // 按同键回查本记录的断面做新卡进度种子
            src_job: src_job.to_string(),
            state: "queued".into(),
            created_ms: epoch_ms(),
            ..Default::default()
        });
        // 无驱动任务:轮的收口(resident loop)即作业收口;cancel/暂停经
        // round 槽位直达该轮。
        self.insert_job(
            id.clone(),
            JobHandle {
                core,
                pause,
                cancel_tx,
                task: Mutex::new(None),
                round: Mutex::new(None),
            },
        );
        id
    }

    /// 接收进度路由(Task 7):RecvProgress → 绑定作业的聚合通道。作业不
    /// 存在(迟到/防御)静默忽略——进度回调只做毫秒级账,不报错。
    pub(crate) fn track_recv(&self, job_id: &str, p: &RecvProgress<'_>) {
        let core = lock_ok(&self.map).get(job_id).map(|h| h.core.clone());
        if let Some(core) = core {
            core.track_recv(p);
        }
    }

    /// 轮终局收口(Task 7,常驻接收循环调用):**匿名来件卡**的 done/failed
    /// 经 transition 落定(终态粘滞使与 cancel 的竞速无害)。**下载绑定轮
    /// 的 Ok 不走此面**(Task 8):混合后果(源端 partial 预检 missing)的
    /// 终因只在源端作业态里,先落 done 会被终态粘滞吞掉 failed 映射——
    /// 调用方改走 [`Jobs::round_complete`],failed 臂(轮失败保持 running
    /// 等源端重试)不变。作业不存在 → false(调用方忽略)。
    pub(crate) fn finish_incoming(&self, job_id: &str, state: &str, error: Option<String>) -> bool {
        let core = lock_ok(&self.map).get(job_id).map(|h| h.core.clone());
        match core {
            Some(core) => {
                core.finish(state, error);
                true
            }
            None => false,
        }
    }

    /// 下载绑定轮的 Ok 落定(Task 8,常驻接收循环调用):只记「本轮已完整
    /// 落定」事实,不改可见状态;终局由 download 驱动轮询源端作业态合流
    /// 收口(源端 done + 轮落定 → done;源端 failed → failed 携源端终因,
    /// spec §5.1 混合后果)。作业不存在/已终态(取消竞速)静默忽略。
    /// **收件箱轮不走此面**(P4a):落定路径非空时改走 [`Jobs::begin_publish`]
    /// (轮落定 + 发布开窗原子化,协调器驱动终态)。
    pub(crate) fn round_complete(&self, job_id: &str) {
        let core = lock_ok(&self.map).get(job_id).map(|h| h.core.clone());
        if let Some(core) = core {
            core.mark_round_ok();
        }
    }

    /// 收件箱轮 Ok 落定的**发布接管**(P4a,常驻接收循环调用;spec §6.1):
    /// 落定路径 → 待发布集(`inbox_dest::publish_backlog`:记录门 done 未
    /// published,final_rel 命中落定集)。非空即原子开窗
    /// ([`JobCore::mark_round_publishing`]:round_ok + 发布 Pending 同锁 +
    /// 翻可见态 publishing/保存中)并 spawn 发布协调器
    /// ([`publish_coordinator`]);空(全 Skip/记录缺席的退化面)沿旧收口
    /// ——绑定 download 卡记 round_ok(终局由驱动合成),匿名卡直接 done。
    /// 作业不存在/已终态(取消竞速)静默忽略:不发布,暂存保留(记录
    /// done 未 published,重发走 republish 分支,§6.3)。
    pub(crate) async fn begin_publish(
        &self,
        state: &Arc<DaemonState>,
        job_id: &str,
        landed: &[PathBuf],
    ) {
        let Some(core) = lock_ok(&self.map).get(job_id).map(|h| h.core.clone()) else {
            return;
        };
        let staging = state.inbox_staging();
        let scan_landed = landed.to_vec();
        let items = match tokio::task::spawn_blocking(move || {
            crate::inbox_dest::publish_backlog(&staging, &scan_landed)
        })
        .await
        {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(%e, job = %job_id, "发布集扫描任务收尾失败,退化旧收口");
                Vec::new()
            }
        };
        if items.is_empty() {
            if core.kind == "download" {
                core.mark_round_ok();
            } else {
                core.finish("done", None);
            }
            return;
        }
        if !core.mark_round_publishing() {
            return; // 取消竞速先到:不开发布窗(终态粘滞)
        }
        let coord_state = state.clone();
        tokio::spawn(supervise_driver(
            core.clone(),
            async move { publish_coordinator(coord_state, core, items).await },
        ));
    }

    /// 中继兜底标记(v2-P1c T5):兜底生效即调恰一次——发送侧经 upload
    /// 驱动的 on_relay 回调、接收侧经常驻接收轮的轮内调用。作业不存在
    /// (迟到/防御)静默忽略——标记只做毫秒级置位,不报错。
    pub(crate) fn mark_relay(&self, id: &str) {
        let core = lock_ok(&self.map).get(id).map(|h| h.core.clone());
        if let Some(core) = core {
            core.mark_relay();
        }
    }

    /// 重发显示下限(smoke 票⑤):reinitiate 三网络臂建卡后即调——旧记录
    /// 断点托新卡显示面(扫描期即显断点位)。作业不存在(极端竞速)静默
    /// 忽略,同 mark_relay 房风。
    pub(crate) fn reinitiate_floor(&self, id: &str, bytes: u64, files: u64) {
        let core = lock_ok(&self.map).get(id).map(|h| h.core.clone());
        if let Some(core) = core {
            core.seed_reinitiate_floor(bytes, files);
        }
    }

    /// download 作业总量回填(R4k 进度条根修,粘贴 claim 面):id 缺失
    /// (已终态退役)静默放过。
    pub(crate) fn seed_total_floor(&self, id: &str, bytes_total: u64) {
        let core = lock_ok(&self.map).get(id).map(|h| h.core.clone());
        if let Some(core) = core {
            core.seed_total_floor(bytes_total);
        }
    }

    /// 全量快照(transfer.list 数据源),按序号升序:排序键见 [`job_seq`]。
    pub(crate) fn snapshot(&self) -> Vec<JobSnap> {
        let map = lock_ok(&self.map);
        let mut out: Vec<(u64, JobSnap)> = map
            .iter()
            .map(|(id, h)| (job_seq(id), h.core.snap()))
            .collect();
        out.sort_by_key(|(n, _)| *n);
        out.into_iter().map(|(_, s)| s).collect()
    }

    /// 作业的预扫 rel 全集(v2-P2 Task 8 job_query 回填面):upload(含编
    /// 排回显)的 meta.rels = 建卡时预扫全集,随 JobQueryResponse.rels 回
    /// 给操作端写回 store;download/remote_copy 的 meta.rels 恒空(操作端
    /// 另有轮询回写 store 面,见 [`JobCore::backfill_rels`])。id 缺失 →
    /// 空集。meta 构造后不可变,只持注册表锁读。
    pub(crate) fn job_rels(&self, id: &str) -> Vec<String> {
        lock_ok(&self.map)
            .get(id)
            .map(|h| h.core.meta.rels.clone())
            .unwrap_or_default()
    }

    /// 暂停/恢复(false = resume):置任务暂停门 + 可见状态翻转;直达绑定的
    /// 接收轮门(Task 7 download 侧)。缺失或已终态 → false(不可暂停)。
    pub(crate) fn set_paused(&self, id: &str, paused: bool) -> bool {
        let core = {
            let map = lock_ok(&self.map);
            let Some(h) = map.get(id) else {
                return false;
            };
            if h.core.is_terminal() {
                return false;
            }
            // remote_copy 无本机数据面(暂停门没有消费方):放行只会翻转可见
            // 状态而 A→B 直传照跑——「状态 paused 实际在传」的假象比拒绝更
            // 糟,按不可暂停拒(false 面,与缺失/终态同一反馈;RPC 文案合并
            // 是接受的粗粒度)。
            if h.core.kind == "remote_copy" {
                return false;
            }
            h.pause.set(paused);
            if let Some(r) = lock_ok(&h.round).as_ref() {
                r.pause.set(paused); // 接收轮同门:双侧一起挂起/放开
            }
            h.core.clone()
        };
        core.transition_paused(paused);
        true
    }

    /// 取消:置 watch + 终态落定 cancelled + abort 驱动任务(语义见模块
    /// 文档;绑定接收轮若有,取消一并直达)。缺失或已终态 → false。
    pub(crate) fn cancel(&self, id: &str) -> bool {
        // 延迟初始化 + 块内赋值:JoinHandle 是 owned 值,块尾临时守卫不外泄
        let task: Option<JoinHandle<()>>;
        {
            let map = lock_ok(&self.map);
            let Some(h) = map.get(id) else {
                return false;
            };
            if h.core.is_terminal() {
                return false;
            }
            // 同一临界区内完成观察面三连:流内取消 watch、终态落定+事件、
            // 接收轮取消直达——abort 放到锁外(杀任务是纯同步快操作,但
            // 保持锁内零副作用原则)
            let _ = h.cancel_tx.send(true);
            if let Some(r) = lock_ok(&h.round).as_ref() {
                let _ = r.cancel.send(true);
            }
            h.core.transition("cancelled", None);
            task = lock_ok(&h.task).take();
        }
        if let Some(task) = task {
            task.abort(); // 连 run_send_with 重试循环一并杀,不复活
        }
        true
    }

    /// 终态长轮询(notify 唤醒)。不存在 id → 立即 `Err`(报文
    /// 「作业不存在: <id>」),绝不长轮询(M4a-1 的防御面,由「合成
    /// failed 快照」改为显式报错;内存面常态无驱逐,不存在 = id 打错或行
    /// 已被清除/翻新逐出,见 [`Jobs::evict_terminal`])。
    /// 已入轮的 waiter 手持 JobCore Arc,作业面随后无论如何变化都能等到
    /// 其终态。
    pub(crate) async fn wait(&self, id: &str) -> Result<JobSnap, String> {
        let Some(core) = lock_ok(&self.map).get(id).map(|h| h.core.clone()) else {
            return Err(format!("作业不存在: {id}"));
        };
        loop {
            // enable 先于查终态:Notified 的登记序闭合「翻转与登记竞速」的
            // 漏唤醒窗口(见 tokio Notify 文档的循环用法)
            let notified = core.notify.notified();
            tokio::pin!(notified);
            let _ = notified.as_mut().enable();
            let snap = core.snap();
            if is_terminal_state(&snap.state) {
                return Ok(snap);
            }
            notified.await;
        }
    }

    /// resident 接收轮绑定(轮自卡接线;Task 7 接线 + 终审修复三分支):
    /// job_id 存在**且为可绑定的来件作业**(download = 操作端预注册的
    /// 下载卡;incoming = 常驻循环刚注册的匿名卡——**第二轮**自卡接线
    /// 即经本入口)**且非终态**即占槽。重复绑定后写者胜(下载轮代际更替
    /// 重绑的自然覆盖)。ConnectRequest 的**首绑**不走本入口(裸数字
    /// job_id 与匿名卡撞号面,见 [`bind_connect`])。
    ///
    /// 绑定纪律(终审 Important#1):
    /// - **暂停种子**:绑定即把作业级暂停门现值抄进轮门。暂停可能落在轮
    ///   装配前(orchestrate/打洞/重试间隙——轮尚未绑定,作业级门无消费
    ///   方,下载驱动只读它一次 `begin_running`);不抄即静默丢失:新轮
    ///   全新门 = 全速传输 + 卡片 paused、bytes_done 可见爬升的假态。
    /// - **终态拒绝**:已终态(典型 = 取消后仍在途的 ConnectRequest)不
    ///   占槽,并驱动该轮取消 watch 让轮死亡——已取消下载的数据不得落地;
    ///   返回 [`BindOutcome::RefusedTerminal`] 让调用方弃轮(不得降级匿名
    ///   卡,降级数据照样落地)。
    pub(crate) fn bind_incoming(&self, job_id: &str, round: RoundHandle) -> BindOutcome {
        let map = lock_ok(&self.map);
        match map.get(job_id) {
            Some(h) if matches!(h.core.kind, "download" | "incoming") => {
                if h.core.is_terminal() {
                    // 取消/完成/失败后的迟到绑定:驱动轮取消 watch(消费方
                    // 在传输 select 处),数据不落地
                    let _ = round.cancel.send(true);
                    return BindOutcome::RefusedTerminal;
                }
                if h.pause.paused() {
                    round.pause.set(true); // 暂停种子:作业级门 → 轮门
                }
                *lock_ok(&h.round) = Some(round);
                BindOutcome::Bound
            }
            _ => BindOutcome::Miss,
        }
    }

    /// ConnectRequest 的**首绑**(v2-P3 T6 与 [`bind_incoming`] 拆分):
    /// 仅 **download** 卡是绑定目标(操作端预注册的下载卡——进度/取消
    /// 经它路由)。**incoming 卡命中一律 [`BindOutcome::Miss`]**:
    /// ConnectRequest 携带的 job_id 对 upload 传输是**发送端自身**的
    /// 作业 id(裸数字),与本端匿名卡的裸数字自增面天然同键空间——
    /// 首绑若沿用全种类匹配,upload 重试轮会撞上一张已终态匿名卡被整体
    /// 拒收(RefusedTerminal),单轮网络失败后该 upload 永远无法重试
    /// 落地(收件箱 e2e 的重试轮实测踩中;incoming 命中 = id 撞号,
    /// 新传输与旧卡无关,按未命中走新匿名卡)。download 命中语义与
    /// [`bind_incoming`] 完全一致:终态拒收并驱动轮取消、暂停种子、占槽。
    pub(crate) fn bind_connect(&self, job_id: &str, round: RoundHandle) -> BindOutcome {
        let map = lock_ok(&self.map);
        match map.get(job_id) {
            Some(h) if h.core.kind == "download" => {
                if h.core.is_terminal() {
                    let _ = round.cancel.send(true);
                    return BindOutcome::RefusedTerminal;
                }
                if h.pause.paused() {
                    round.pause.set(true); // 暂停种子:作业级门 → 轮门
                }
                *lock_ok(&h.round) = Some(round);
                BindOutcome::Bound
            }
            _ => BindOutcome::Miss,
        }
    }

    /// 重试轮来件幂等查重(spec §7-3,V3-5 §E 实机场「重试轮重复来件卡」):
    /// `(meta.src_job, meta.src)` 双键命中**非终态 incoming 卡** → 返回其
    /// job_id(flow.rs 的 bind_connect Miss 分支复用该卡重绑轮,不再叠新
    /// 卡)。双键缺一不可:src_job 是发送端自身裸数字作业 id(各端自增同
    /// 键空间),单键会跨设备误绑;from(来源设备)把匹配圈定到同一发送
    /// 端。空 src_job(legacy 来件)恒 None——旧端重试轮不查重,行为同现
    /// 状;src_job 空的在途卡同样不被非空键命中。终态卡不命中:完成的传
    /// 输已收口,重试 = 新传输(建新卡)。线性扫注册表(会话级卡量小、
    /// 仅来件 Miss 时一扫,毫秒级账,不设次级索引);多命中取最小序号
    /// (HashMap 序不定,钉死确定性)。
    pub(crate) fn find_live_incoming(&self, src_job: &str, from: &str) -> Option<String> {
        if src_job.is_empty() {
            return None;
        }
        let map = lock_ok(&self.map);
        map.iter()
            .filter(|(_, h)| {
                h.core.kind == "incoming"
                    && !h.core.is_terminal()
                    && h.core.meta.src_job == src_job
                    && h.core.meta.src == from
            })
            .map(|(id, _)| id.clone())
            .min_by_key(|id| job_seq(id))
    }

    /// 进程内前代失败卡的逐文件断面(v3p6 Task 11,spec §7-4):同
    /// (src_job, from) 双键的 **failed** incoming 卡(最新序号)的
    /// (file_bytes, done) 克隆——重试轮新建卡的精确种子(与
    /// [`JobCore::seed_progress`] 对位)。store 断面只有聚合值,逐文件面
    /// 只活在内存:进程内移植让本轮 Skip 文件(前代已收全)的字节/文件数
    /// 在新卡上延续,终值不欠账;跨进程(重启)形态由 store 聚合下限兜底
    /// (显示面单调,终值或欠 Skip 文件的字节——可丢面板数据,可接受)。
    /// 只认 failed:live 非终态卡走 find_live_incoming 重绑(不建新卡,用
    /// 不着种子);done/cancelled 不出种子(完成 = 新传输,取消 = 止步)。
    /// 无命中/空 src_job → None。复杂度豁免同 RoundHandle.progress(断面
    /// 元组的接口契约形态)。
    #[allow(clippy::type_complexity)]
    pub(crate) fn failed_incoming_progress(
        &self,
        src_job: &str,
        from: &str,
    ) -> Option<(HashMap<String, (u64, u64)>, HashSet<String>)> {
        if src_job.is_empty() {
            return None;
        }
        let map = lock_ok(&self.map);
        map.values()
            .filter(|h| {
                h.core.kind == "incoming"
                    && lock_ok(&h.core.m).state.as_str() == "failed"
                    && h.core.meta.src_job == src_job
                    && h.core.meta.src == from
            })
            .max_by_key(|h| job_seq(&h.core.id))
            .map(|h| {
                let m = lock_ok(&h.core.m);
                (m.file_bytes.clone(), m.done.clone())
            })
    }
}

// ---------- bridge 源解析(fs.request_source,v2-P3 T4) ----------

/// bridge 上行的源 fd 解析器(`fs.request_source` 的 daemon 侧执行体;
/// 收件侧查询/发布面(DestQueries,0x04/0x05)沿本模式,但无 fd)。
///
/// 协议(懒解析,逐文件):transfer.start(bridge) 只携带条目元数据
/// {ref,rel,size,mtime};驱动起步对每个条目广播 `fs.request_source
/// {"request_id":u64,"ref":str}` 并登记 oneshot,App 经 fdpass
/// `0x01 source_fd` 回 `{request_id}` + 1 个源 fd(resolve 落定);
/// **无 fd 的 0x01 = App 拒开**(授权被撤等,payload 可带 error 文案,
/// 立即失败不等超时)。等待上限 10s([`REQUEST_SOURCE_TIMEOUT`],测试
/// 注入缝 [`request_source_timeout`]);超时/拒开/通道异常一律
/// 「源不可用」语义上抛;超时请求即从 pending 摘除,迟到的 fd 应答按
/// 未知 request_id 拒(ack ok:false,fd 就地 Drop 关闭,不积陈项)。
///
/// fd 生命周期(评审焦点 #1,懒逐文件):fd 在驱动建表时**逐文件**请求
/// (串行,逐个 request_source,下一件的请求只在上一件 fd 落地后发出);
/// 建表后整表存活至该轮 hash+send 收尾——清单构建与块流重开各自
/// try_clone 出本段副本,原 fd 归驱动源表(重试轮可能重读任意未完成
/// 文件,表元素不可提前释放);表随驱动任务收尾(含失败/取消 abort)
/// Drop,fd 全释放,无逐文件泄漏面。峰值句柄数 = 条目数,T9/T11 实机
/// 大目录验证点。
#[cfg(unix)]
pub(crate) struct SourceResolver {
    /// 事件广播出口(fs.request_source 与作业事件同一 channel,所有已连
    /// IPC 客户端可见——Kotlin App 的订阅面)。
    events: tokio::sync::broadcast::Sender<EventFrame>,
    /// request_id → 等待方(oneshot);超时/交付/拒开即摘除。取消路径
    /// (驱动任务 abort 杀在 resolve 等待上)的残项由迟到的 fd/拒开应答
    /// 经 remove 兜底清理(此时 rx 已随任务死,send 失败 → ack ok:false);
    /// 每次取消至多残留一条,无逐项增长面。
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<SourceFile, String>>>>,
    /// request_id 单调源(跨作业全局:多作业并发时不复用,App 侧免路由)。
    next_request_id: AtomicU64,
    /// 应答等待上限(默认 10s;测试注入小值)。
    timeout: Duration,
}

#[cfg(unix)]
impl SourceResolver {
    pub(crate) fn new(events: tokio::sync::broadcast::Sender<EventFrame>) -> Self {
        Self {
            events,
            pending: Mutex::new(HashMap::new()),
            next_request_id: AtomicU64::new(0),
            timeout: request_source_timeout(),
        }
    }

    /// 逐文件解析:登记 oneshot → 广播请求 → 有界等待。Err 恒为完整
    /// 「源不可用: …」文案(超时/拒开/通道异常),驱动原样落 failed。
    /// 参数名 ref_id(非 `r#ref`:格式串不认原始标识符,见各 format!)
    pub(crate) async fn resolve(&self, ref_id: &str) -> Result<SourceFile, String> {
        let (tx, rx) = oneshot::channel();
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        // 登记先于广播:事件落地即必有等待方,无丢失窗口
        lock_ok(&self.pending).insert(request_id, tx);
        let _ = self.events.send(EventFrame {
            method: EV_REQUEST_SOURCE.into(),
            params: json!({ "request_id": request_id, "ref": ref_id }),
        });
        let outcome = tokio::time::timeout(self.timeout, rx).await;
        // 先摘 pending(超时/异常路径):迟到的 fd/拒开按未知 request_id
        // 拒,pending 表不积陈项(重复 request_id 由单调源杜绝)
        lock_ok(&self.pending).remove(&request_id);
        match outcome {
            // 交付(SourceFile::Fd)或拒开(Err 带 App 文案)
            Ok(Ok(Ok(source))) => Ok(source),
            Ok(Ok(Err(reason))) => Err(format!("源不可用: {reason}(ref={ref_id})")),
            // 等待方通道异常关闭(理论不可达:sender 恒先 send 或随 remove Drop)
            Ok(Err(_)) => Err(format!("源不可用: 应答通道异常关闭(ref={ref_id})")),
            Err(_) => Err(format!(
                "源不可用: 等待 App 应答超时({:?})(ref={ref_id})",
                self.timeout
            )),
        }
    }

    /// fdpass 0x01(+fd)落点:交付给等待方。false = 无此等待方(已超时/
    /// 已交付/跨会话残留),调用方回 ack ok:false,fd 就地 Drop 关闭。
    pub(crate) fn deliver(&self, request_id: u64, fd: OwnedFd) -> bool {
        match lock_ok(&self.pending).remove(&request_id) {
            Some(tx) => tx.send(Ok(SourceFile::Fd(fd))).is_ok(),
            None => false,
        }
    }

    /// fdpass 0x01(无 fd = App 拒开)落点:失败等待方(立即,不等超时)。
    /// false = 无此等待方(调用方回 ack ok:false)。
    pub(crate) fn refuse(&self, request_id: u64, reason: &str) -> bool {
        match lock_ok(&self.pending).remove(&request_id) {
            Some(tx) => tx.send(Err(reason.to_string())).is_ok(),
            None => false,
        }
    }
}

/// Windows 占位:`std::os::fd` 在 Windows 编译单元缺席,fdpass 通道
/// (Unix 域套接字)随之整体不存在——bridge 形态的 resolve 一律
/// 「源不可用」立即收口。IPC 契约面(golden)双平台逐字节一致:
/// transfer.start(bridge) 照常受理建卡(校验/计数同为声明值面),驱动
/// 起步即失败,与「无 App 应答超时」同语义、仅更快。
#[cfg(not(unix))]
pub(crate) struct SourceResolver;

#[cfg(not(unix))]
impl SourceResolver {
    pub(crate) fn new(events: tokio::sync::broadcast::Sender<EventFrame>) -> Self {
        // 事件出口在 Windows 无 fd 消费面;保留参数形与 unix 实现齐平,
        // 构造面单点(DaemonState::load 一处)
        let _ = events;
        Self
    }

    pub(crate) async fn resolve(&self, ref_id: &str) -> Result<SourceFile, String> {
        Err(format!("源不可用: 本平台无 fd 通道(ref={ref_id})"))
    }
}

// ---------- seek 源桥(fs.request_seek,V4-1 T8)----------

/// 可 seek fd 源桥(`fs.request_seek` 的 daemon 侧执行体;预览读面 T8 的
/// 手机源原语——沿 [`SourceResolver`] 同一纪律:登记先于广播、id 单调、
/// 超时即摘,迟到的 fd/拒开按未知 request_id 拒(ack ok:false,fd 就地
/// Drop 关闭,不积陈项))。
///
/// 协议:preview 读面(bridge vpath / 照片 vpath)先试本桥——广播
/// `fs.request_seek {"request_id","path"}`(path = 完整 vpath,App 按
/// `/照片图库` 前缀分流 MediaStore/SAF 两源),App 经 fdpass `0x0D
/// seek_fd` 回 `{request_id}` + 1 个**可 seek 只读 fd**;**无 fd 的 0x0D =
/// App 拒开/不可开**(payload 可带 error 词面)。等待上限 10s
/// ([`SEEK_SOURCE_TIMEOUT`],测试注入缝 [`seek_source_timeout`]);超时/
/// 拒开/通道异常一律 Err → 读面落既有「导出再读」回退(T3 ExportFileSource
/// 轨,勿重写)。**seekable 探测不在本桥**(fd 管道流的拒测归
/// [`crate::preview::source::FsFileSource::from_seek_fd`] 落点,同落回退)
/// ——本桥只管「要 fd、交付 fd」。
///
/// 快失败:无 IPC 客户端连着(receiver_count = 0)时 open 立即 Err——
/// 无人应答是确定事实,不烧等待窗(PhotoBridge::export 同口径;旧对端
/// 兼容:daemon/App 同 APK 同船,「连着但不识事件」只在测试台,由注入
/// 短窗覆盖)。
///
/// fd 生命周期:交付即 [`std::fs::File::from`] 收编(one-shot 等待面,
/// 读面源手柄活到生产任务终了;迟到/拒收的 fd 就地 Drop,无泄漏面)。
#[cfg(unix)]
pub(crate) struct SeekBridge {
    /// 事件广播出口(fs.request_seek 与作业事件同一 channel,所有已连
    /// IPC 客户端可见——Kotlin App 的订阅面)。
    events: tokio::sync::broadcast::Sender<EventFrame>,
    /// request_id → 等待方(oneshot);超时/交付/拒开即摘除。取消路径
    /// (读面 abort 杀在 open 等待上)的残项由迟到应答经 remove 兜底
    /// 清理(rx 已随任务死,send 失败 → ack ok:false);每次取消至多残留
    /// 一条,无逐项增长面。
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<std::fs::File, String>>>>,
    /// request_id 单调源(桥内独立计数器——seek 通道单实例,App 侧免路由;
    /// 与 0x01/照片/服务桥的空间各自独立,ack 不携 kind 撞不出错路)。
    next_request_id: AtomicU64,
    /// 应答等待上限(默认 10s;测试注入小值)。
    timeout: Duration,
}

#[cfg(unix)]
impl SeekBridge {
    pub(crate) fn new(events: tokio::sync::broadcast::Sender<EventFrame>) -> Self {
        Self::with_timeout(events, seek_source_timeout())
    }

    /// 注入窗构造(单测面;正式面走 [`Self::new`])。
    pub(crate) fn with_timeout(
        events: tokio::sync::broadcast::Sender<EventFrame>,
        timeout: Duration,
    ) -> Self {
        Self {
            events,
            pending: Mutex::new(HashMap::new()),
            next_request_id: AtomicU64::new(0),
            timeout,
        }
    }

    /// 逐源解析:登记 oneshot → 广播请求 → 有界等待。Err = 桥不可用
    /// (无订阅)/超时/拒开(App 词面透传)——调用方原样落导出回退。
    pub(crate) async fn open(&self, path: &str) -> std::io::Result<std::fs::File> {
        // 快失败:无订阅 = 无人应答是确定事实(PhotoBridge::export 同口径)
        if self.events.receiver_count() == 0 {
            return Err(std::io::Error::other("seek 源桥不可用(应用未连接)"));
        }
        let (tx, rx) = oneshot::channel();
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        // 登记先于广播:事件落地即必有等待方,无丢失窗口
        lock_ok(&self.pending).insert(request_id, tx);
        let _ = self.events.send(EventFrame {
            method: EV_REQUEST_SEEK.into(),
            params: json!({ "request_id": request_id, "path": path }),
        });
        let outcome = tokio::time::timeout(self.timeout, rx).await;
        // 先摘 pending(超时/异常路径):迟到的 fd/拒开按未知 request_id
        // 拒,pending 表不积陈项(重复 request_id 由单调源杜绝)
        lock_ok(&self.pending).remove(&request_id);
        match outcome {
            // 交付(fd 收编为 File)或拒开(Err 带 App 词面)
            Ok(Ok(Ok(file))) => Ok(file),
            Ok(Ok(Err(reason))) => Err(std::io::Error::other(format!("App 拒开 seek 源({reason})"))),
            // 等待方通道异常关闭(理论不可达:sender 恒先 send 或随 remove Drop)
            Ok(Err(_)) => Err(std::io::Error::other("seek 源应答通道异常关闭")),
            Err(_) => Err(std::io::Error::other(format!(
                "等待 App seek 应答超时({:?})(旧 App 或 App 未运行)",
                self.timeout
            ))),
        }
    }

    /// fdpass 0x0D(+fd)落点:交付给等待方(fd 即收编为 File)。false =
    /// 无此等待方(已超时/已交付/跨会话残留),调用方回 ack ok:false,fd
    /// 就地 Drop 关闭。
    pub(crate) fn deliver(&self, request_id: u64, fd: OwnedFd) -> bool {
        match lock_ok(&self.pending).remove(&request_id) {
            Some(tx) => tx.send(Ok(std::fs::File::from(fd))).is_ok(),
            None => false,
        }
    }

    /// fdpass 0x0D(无 fd = App 拒开/不可开)落点:失败等待方(立即,不
    /// 等超时)。false = 无此等待方(调用方回 ack ok:false)。
    pub(crate) fn refuse(&self, request_id: u64, reason: &str) -> bool {
        match lock_ok(&self.pending).remove(&request_id) {
            Some(tx) => tx.send(Err(reason.to_string())).is_ok(),
            None => false,
        }
    }
}

/// Windows 占位(镜像 [`SourceResolver`] 占位面):fdpass 通道在 Windows
/// 编译单元整体缺席,seek 桥一律立即「不可用」——读面 open_source/导出
/// 回退照常(桌面行为与泛化前逐字节一致)。
#[cfg(not(unix))]
pub(crate) struct SeekBridge;

#[cfg(not(unix))]
impl SeekBridge {
    pub(crate) fn new(events: tokio::sync::broadcast::Sender<EventFrame>) -> Self {
        let _ = events;
        Self
    }

    pub(crate) async fn open(&self, _path: &str) -> std::io::Result<std::fs::File> {
        Err(std::io::Error::other("seek 源桥不可用(本平台无 fd 通道)"))
    }
}

// ---------- 缩略图桥(fs.request_thumb,V4-1 T9)----------

/// 缩略图应答形:引擎可读的 JPEG 临时件路径(0x0B 回包解析面;Err 携 App
/// 词面/桥异常词面)。
#[cfg(unix)]
/// field r26f fix3: JPEG bytes inline (replaces temp-file path).
type ThumbReply = Result<Vec<u8>, String>;

/// 缩略图桥(`fs.request_thumb` 的 daemon 侧执行体;V4-1 T9——thumb 引擎
/// 面的安卓源生成后端:App 侧 MediaMetadataRetriever 视频抽帧 /
/// BitmapFactory 图片解码含 HEIC 出 JPEG,daemon 读字节入源端缓存。
/// 沿 [`SeekBridge`]/照片桥同一纪律:登记先于广播、id 单调、超时即摘,
/// 迟到的应答按未知 request_id 拒(ack ok:false);**无订阅快失败**
/// (receiver_count = 0 = App 必然不在,立即 Err,不烧等待窗)。
///
/// 协议:thumb 引擎面(桥 vpath / 照片 vpath 两臂,preview::thumb)广播
/// `fs.request_thumb {"request_id","path","w"}`,App 生成 JPEG 落自有临时
/// 目录 `{home}/thumb-serve/` 后经 fdpass `0x0B thumb_data` 回
/// `{ok, path, request_id}`;无 path 的拒答形 = App 不可解/拒。等待上限
/// 10s([`THUMB_BRIDGE_TIMEOUT`],测试注入缝 [`thumb_bridge_timeout`]);
/// 超时/拒/通道异常一律 Err → 引擎面落既有回退(桥 vpath = 导出件回退
/// T7 轨;照片 vpath = 照片导出件回退 T8 导轨,勿重写)。**回传路径的
/// 前缀校验/读字节/入缓存/清理归引擎面**(preview::thumb),本桥只管
/// 「要图、交付路径」。
///
/// fd 生命周期:无 fd 帧(0x0B 契约恒无 fd——字节走临时件)。
#[cfg(unix)]
pub(crate) struct ThumbBridge {
    /// 事件广播出口(fs.request_thumb 与作业事件同一 channel,所有已连
    /// IPC 客户端可见——Kotlin App 的订阅面)。
    events: tokio::sync::broadcast::Sender<EventFrame>,
    /// request_id → 等待方(oneshot);超时/交付/拒答即摘除。迟到的应答
    /// 按未知 request_id 拒(ack ok:false),pending 表不积陈项。
    pending: Mutex<HashMap<u64, oneshot::Sender<ThumbReply>>>,
    /// request_id 单调源(桥内独立计数器——thumb 通道单实例,App 侧免
    /// 路由;与源/查询/照片/服务/seek 桥的空间各自独立)。
    next_request_id: AtomicU64,
    /// 应答等待上限(默认 10s;测试注入小值)。
    timeout: Duration,
    /// daemon home(legacy path 臂的 thumb-serve 前缀锚;field 修:r26f
    /// 内联化时误撤前缀检查与读后 unlink,补回)。
    home: std::path::PathBuf,
}

#[cfg(unix)]
impl ThumbBridge {
    pub(crate) fn new(
        events: tokio::sync::broadcast::Sender<EventFrame>,
        home: std::path::PathBuf,
    ) -> Self {
        Self::with_timeout(events, thumb_bridge_timeout(), home)
    }

    /// 注入窗构造(单测面;正式面走 [`Self::new`])。
    pub(crate) fn with_timeout(
        events: tokio::sync::broadcast::Sender<EventFrame>,
        timeout: Duration,
        home: std::path::PathBuf,
    ) -> Self {
        Self {
            events,
            pending: Mutex::new(HashMap::new()),
            next_request_id: AtomicU64::new(0),
            timeout,
            home,
        }
    }

    /// 逐请求解析:登记 oneshot → 广播 → 有界等待。Err = 桥不可用(无
    /// 订阅)/超时/拒答(App 词面透传)——调用方原样落回退。
    pub(crate) async fn open(&self, path: &str, w: u32) -> Result<Vec<u8>, String> {
        // 快失败:无订阅 = 无人应答是确定事实(SeekBridge/照片桥同口径)
        if self.events.receiver_count() == 0 {
            return Err("缩略图桥不可用(应用未连接)".into());
        }
        let (tx, rx) = oneshot::channel();
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        // 登记先于广播:事件落地即必有等待方,无丢失窗口
        lock_ok(&self.pending).insert(request_id, tx);
        let _ = self.events.send(EventFrame {
            method: EV_REQUEST_THUMB.into(),
            params: json!({ "request_id": request_id, "path": path, "w": w }),
        });
        let outcome = tokio::time::timeout(self.timeout, rx).await;
        // 先摘 pending(超时/异常路径):迟到的应答按未知 request_id 拒,
        // pending 表不积陈项(重复 request_id 由单调源杜绝)
        lock_ok(&self.pending).remove(&request_id);
        match outcome {
            // 交付(App 词面 Err 透传)
            Ok(Ok(Ok(path))) => Ok(path),
            Ok(Ok(Err(reason))) => Err(reason),
            // 等待方通道异常关闭(理论不可达:sender 恒先 send 或随 remove Drop)
            Ok(Err(_)) => Err("缩略图桥应答通道异常关闭".into()),
            Err(_) => Err(format!(
                "等待 App 缩略图应答超时({:?};应用未运行或生成未回)",
                self.timeout
            )),
        }
    }

    /// fdpass 0x0B 落点(FdBridgeHandler 分派):解析 payload 交付等待方。
    /// false = 无此等待方(已超时/已应答),调用方回 ack ok:false。
    pub(crate) fn deliver(&self, request_id: u64, payload: Value) -> bool {
        let parsed = parse_thumb_reply(&payload, &self.home);
        match lock_ok(&self.pending).remove(&request_id) {
            Some(tx) => tx.send(parsed).is_ok(),
            None => false,
        }
    }
}

/// 0x0B 应答解析:`{ok, path, request_id}`(ok:false + error = App 拒答,
/// 词面透传;畸形 = 桥异常词面)。坏形不炸桥——Err 交付等待方,读面落
/// 既有回退(缩略图缺位只是降级)。
#[cfg(unix)]
fn parse_thumb_reply(payload: &Value, home: &std::path::Path) -> ThumbReply {
    let ok = payload
        .get("ok")
        .and_then(Value::as_bool)
        .ok_or_else(|| "thumb_data 应答缺 ok 字段".to_string())?;
    if !ok {
        let err = payload
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("App 无法生成缩略图");
        return Err(format!("App 缩略图失败: {err}"));
    }
    // field r26f fix3: jpeg_b64 inline (base64 -> bytes; no file I/O).
    // Legacy path fallback: if jpeg_b64 absent but path present (old App),
    // read the file for one transition window (same-process = no real window).
    if let Some(b64) = payload.get("jpeg_b64").and_then(Value::as_str) {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| format!("thumb jpeg_b64 解码失败: {e}"))?;
        if bytes.is_empty() {
            return Err("App 缩略图失败: 空 jpeg".into());
        }
        return Ok(bytes);
    }
    let path = payload
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| "thumb_data 应答缺 jpeg_b64/path".to_string())?;
    if path.is_empty() {
        return Err("App 缩略图失败: 空 path".into());
    }
    // field 修(补回 r26f 内联化误撤的两面):前缀 fail-closed + 读毕
    // unlink(引擎清理义务,serve-tmp 三面同构;残留兜底归 App 挂载清扫)
    let p = std::path::Path::new(path);
    if !crate::preview::thumb::path_under_thumb_serve_dir(home, p) {
        return Err(format!("thumb 生成件路径越出临时目录: {path}"));
    }
    let bytes = std::fs::read(p).map_err(|e| format!("thumb 临时件读败: {e}"))?;
    let _ = std::fs::remove_file(p);
    Ok(bytes)
}

/// Windows 占位(镜像 [`SeekBridge`] 占位面):fdpass 通道在 Windows 编译
/// 单元整体缺席,thumb 桥一律立即「不可用」——thumb 引擎面照落既有回退
/// (桌面行为与泛化前逐字节一致)。
#[cfg(not(unix))]
pub(crate) struct ThumbBridge;

#[cfg(not(unix))]
impl ThumbBridge {
    pub(crate) fn new(
        events: tokio::sync::broadcast::Sender<EventFrame>,
        home: std::path::PathBuf,
    ) -> Self {
        let _ = events;
        let _ = home;
        Self
    }

    pub(crate) async fn open(&self, _path: &str, _w: u32) -> Result<Vec<u8>, String> {
        Err("缩略图桥不可用(本平台无 fd 通道)".to_string())
    }
}

// ---------- 转码控制桥(fs.rendition_open/cancel,V4-1 T13)----------

/// 段路径记账键(会话, 段序;index 0 = init 段,T12 段序约定)。
#[cfg(unix)]
type SegKey = (u64, u32);

/// 转码控制桥(`fs.rendition_open`/`fs.rendition_cancel` 的 daemon 侧执行
/// 体;V4-1 T13——源端视频转码的 App 后端原语:Kotlin 侧 MediaCodec 管线
/// 逐段产出 fMP4 段文件落 `{home}/rendition-serve/{session}/`,经本桥把
/// 段路径回告 daemon,引擎按需读已产段(T12 `Transcoder` trait 的
/// 「读已产段」语义;Android 工厂缝 `rendition::bridge_backend` 挂本桥)。
///
/// 协议:open = 登记 oneshot → 广播 `fs.rendition_open
/// {"path","request_id","start_at"}` → 有界等待 0x0C `{ok, request_id}`;
/// **session = open 的 request_id**(App 侧会话键,cancel/段回告按它路由;
/// 单调源杜绝撞号)。cancel = **发后即忘**(同步面:广播
/// `fs.rendition_cancel {"request_id","session"}` 后不等回执——调用方 =
/// [`crate::preview::rendition::Transcoder::cancel`](显式 cancel/空闲回收/
/// daemon 收口三处,其中清扫 ticker 在异步任务上直调,不得阻塞等 App);
/// App 停管线 + 清段文件,回执无等待方照常 ack ok:false(App 记日志即毕)。
/// 段回告 = 0x0C `{index, ok, path, request_id}` 记账 (session,index) →
/// path;管线失败 = 0x0C `{error, ok:false, request_id}` 打失败标记(已产
/// 段照读,新段即 Err)。登记先于广播、id 单调、超时即摘(迟到帧按未知
/// id/session 拒,ack ok:false)——ThumbBridge/SeekBridge 同纪律;**无
/// 订阅快失败**(receiver_count = 0 = App 必然不在,工厂落 None →
/// unsupported → 查看端回退原流)。
///
/// fd 生命周期:0x0C 契约恒无 fd(段字节走临时件,thumb/serve 同轨)。
///
/// 段记账生命周期:cancel(显式/空闲回收/收口三路全经 Transcoder::cancel)
/// 即摘该 session 的段路径与失败标记——会话表(_mgr)与段记账同寿;泄漏
/// 面为「open 后从未 cancel 的孤儿记账」,由「在册会话必被回收」兜底
/// (mgr.open 成功 ⟺ 会话登记;登记 ⟹ 60s 空闲回收或显式 cancel 必至)。
#[cfg(unix)]
pub(crate) struct RenditionBridge {
    /// 事件广播出口(fs.rendition_* 与作业事件同一 channel,所有已连
    /// IPC 客户端可见——Kotlin App 的订阅面)。
    events: tokio::sync::broadcast::Sender<EventFrame>,
    /// open 等待面:request_id → 等待方(oneshot);超时/回执/拒答即摘除。
    pending_open: Mutex<HashMap<u64, oneshot::Sender<Result<u64, String>>>>,
    /// cancel 等待面(测试直驱面用;生产 cancel = 发后即忘不登记,回执
    /// 按「未知 id」拒)。与 open 各一表,ack 不携 kind 的撞号由单调源杜绝。
    pending_cancel: Mutex<HashMap<u64, oneshot::Sender<Result<(), String>>>>,
    /// 段路径记账:(session, index) → App 落盘绝对路径(读面校验前缀后
    /// 才进本表——fail-closed 在 [`Self::deliver`] 收口)。
    segments: Mutex<HashMap<SegKey, std::path::PathBuf>>,
    /// 管线失败标记(session → 词面):0x0C ok:false(open 待答窗外)即打
    /// 标;读面据此对「新段」即 Err(勿烧等待窗),已产段照读。
    failed: Mutex<HashMap<u64, String>>,
    /// 会话完毕面(0x0C eof 形;field 修:转码 EOF 后 App 通知——引擎对
    /// 完毕会话的越界段改答段越界,查看端 playlist 据此封 ENDLIST)。
    completed: Mutex<HashMap<u64, ()>>,
    /// 在册会话表(open **回执受理时**登记,cancel 即摘):0x0C 段/失败帧
    /// 的会话键在册性判据——不在册(已回收/未知)按未知帧拒(ack ok:false),
    /// 段记账/失败标记不积陈项。登记点在 deliver 的回执臂(先于 open()
    /// 返回的后续动作,回执窗内的段回告已在册,无竞窗)。
    live: Mutex<HashMap<u64, ()>>,
    /// request_id 单调源(桥内独立计数器——rendition 通道单实例,App 侧
    /// 免路由;与 0x01/查询/照片/服务/seek/thumb 桥的空间各自独立)。
    next_request_id: AtomicU64,
    /// open 应答等待上限(默认 10s;测试注入小值)。
    timeout: Duration,
}

#[cfg(unix)]
impl RenditionBridge {
    pub(crate) fn new(events: tokio::sync::broadcast::Sender<EventFrame>) -> Self {
        Self {
            events,
            pending_open: Mutex::new(HashMap::new()),
            pending_cancel: Mutex::new(HashMap::new()),
            segments: Mutex::new(HashMap::new()),
            failed: Mutex::new(HashMap::new()),
            completed: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            next_request_id: AtomicU64::new(0),
            timeout: rendition_bridge_timeout(),
        }
    }

    /// 注入窗构造(单测面;正式面走 [`Self::new`]。pub(crate):rendition
    /// 的桥后端用例同窗注入,零真实等待。用例面全 unix 门)。
    #[cfg(test)]
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn with_timeout(
        events: tokio::sync::broadcast::Sender<EventFrame>,
        timeout: Duration,
    ) -> Self {
        let mut bridge = Self::new(events);
        bridge.timeout = timeout;
        bridge
    }

    /// 开转码会话:登记 oneshot → 广播 fs.rendition_open → 有界等待 App
    /// 回执。Ok(session) = App 受理(session = 本次 request_id,调用方即
    /// 以它调 segment_path/cancel);Err = 桥不可用(无订阅)/超时/拒答
    /// (App 词面透传)——工厂落 None → open 回 unsupported。
    /// r29:回执携 duration_ms(App 总时长探针;0 = 未知)——返回
    /// (会话键, 源总时长毫秒)。
    pub(crate) async fn open(&self, path: &str, start_at_ms: u64) -> Result<(u64, u64), String> {
        // 快失败:无订阅 = 无人应答是确定事实(SeekBridge/ThumbBridge 同口径)
        if self.events.receiver_count() == 0 {
            return Err("转码桥不可用(应用未连接)".into());
        }
        let (tx, rx) = oneshot::channel();
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        // 登记先于广播:事件落地即必有等待方,无丢失窗口
        lock_ok(&self.pending_open).insert(request_id, tx);
        let _ = self.events.send(EventFrame {
            method: EV_RENDITION_OPEN.into(),
            params: json!({ "request_id": request_id, "path": path, "start_at": start_at_ms }),
        });
        let outcome = tokio::time::timeout(self.timeout, rx).await;
        // 先摘 pending(超时/异常路径):迟到的回执/段帧按未知 id 拒,表不
        // 积陈项(重复 request_id 由单调源杜绝)
        lock_ok(&self.pending_open).remove(&request_id);
        match outcome {
            Ok(Ok(Ok(duration_ms))) => Ok((request_id, duration_ms)),
            Ok(Ok(Err(reason))) => Err(reason),
            // 等待方通道异常关闭(理论不可达:sender 恒先 send 或随 remove Drop)
            Ok(Err(_)) => Err("转码桥应答通道异常关闭".into()),
            Err(_) => Err(format!(
                "等待 App 转码会话回执超时({:?})(旧 App 或 App 未运行)",
                self.timeout
            )),
        }
    }

    /// 取消会话(**发后即忘**):广播 fs.rendition_cancel(App 停管线 +
    /// 清段文件)+ 摘本桥记账(段路径/失败标记随会话释放)。无回执等待
    /// (同步面,ticker 直调);无订阅照成(App 已死,段文件由挂载清扫兜底)。
    pub(crate) fn cancel(&self, session: u64) {
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        let _ = self.events.send(EventFrame {
            method: EV_RENDITION_CANCEL.into(),
            params: json!({ "request_id": request_id, "session": session }),
        });
        lock_ok(&self.segments).retain(|(s, _), _| *s != session);
        lock_ok(&self.failed).remove(&session);
        lock_ok(&self.live).remove(&session);
        lock_ok(&self.completed).remove(&session);
    }

    /// 段路径查询(读面,「读已产段」):Some = 已回告且在册;None = 未产
    /// (或会话已 cancel 摘账)。
    pub(crate) fn segment_path(&self, session: u64, index: u32) -> Option<std::path::PathBuf> {
        lock_ok(&self.segments).get(&(session, index)).cloned()
    }

    /// 管线失败标记查询(读面):Some(词面) = App 已报管线失败。
    /// 会话是否已自然完毕(0x0C eof;false = 生产中/已回收/未知)。
    pub(crate) fn is_complete(&self, session: u64) -> bool {
        lock_ok(&self.completed).contains_key(&session)
    }

    pub(crate) fn failure(&self, session: u64) -> Option<String> {
        lock_ok(&self.failed).get(&session).cloned()
    }

    /// 在册段记账数(测试面:cancel 摘账断言)。
    #[cfg(test)]
    fn segment_records(&self) -> usize {
        lock_ok(&self.segments).len()
    }

    /// fdpass 0x0C 落点(FdBridgeHandler 分派,按 payload 形路由;返回
    /// false = 无此等待方/会话(调用方回 ack ok:false)):
    /// - `{index, ok:true, path}` → 段回告记账(session = request_id);
    /// - `{ok:true}` → open 回执(pending_open)/cancel 回执(pending_cancel)
    ///   /未知 id 拒;
    /// - `{error, ok:false}` → open 待答窗内 = 拒答(App 词面透传);
    ///   pending_cancel 内 = cancel 拒(透传);其余 = 管线失败标记
    ///   (session = request_id)。
    pub(crate) fn deliver(&self, request_id: u64, payload: &Value) -> bool {
        // field 修(0x0C eof 形):App 管线自然完毕通知——会话在册即记完
        // 毕面(段文件不随本通知清理,挂载清扫兜底;引擎此后对越界段答
        // 段越界而非未就绪)
        if payload.get("eof").and_then(Value::as_bool) == Some(true) {
            if lock_ok(&self.live).contains_key(&request_id) {
                lock_ok(&self.completed).insert(request_id, ());
                true
            } else {
                false
            }
        } else {
            self.deliver_frame(request_id, payload)
        }
    }

    fn deliver_frame(&self, request_id: u64, payload: &Value) -> bool {
        let ok = payload.get("ok").and_then(Value::as_bool);
        let index = payload.get("index").and_then(Value::as_u64);
        let path = payload.get("path").and_then(Value::as_str);
        match (ok, index, path) {
            // 段回告:会话在册才记账 (session, index) → path(index 0 =
            // init 段);不在册(已回收/未知)按未知帧拒(ack ok:false)。
            (Some(true), Some(idx), Some(p)) => {
                if !lock_ok(&self.live).contains_key(&request_id) {
                    return false;
                }
                lock_ok(&self.segments).insert(
                    (request_id, u32::try_from(idx).unwrap_or(u32::MAX)),
                    std::path::PathBuf::from(p),
                );
                true
            }
            // 回执(无 index/path 的 ok:true):open/cancel 等待面各试一表;
            // 双双未知(超时摘除/发后即忘的 cancel 回执)= 拒。
            (Some(true), _, _) => {
                if let Some(tx) = lock_ok(&self.pending_open).remove(&request_id) {
                    // 在册登记随回执落定(先于 open() 返回的后续动作——
                    // 回执窗内的段回告已在册,无竞窗)。r29:回执可携
                    // duration_ms(App 源总时长探针;缺省/旧 App = 0 未知)
                    let duration_ms = payload
                        .get("duration_ms")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    lock_ok(&self.live).insert(request_id, ());
                    tx.send(Ok(duration_ms)).is_ok()
                } else if let Some(tx) = lock_ok(&self.pending_cancel).remove(&request_id) {
                    tx.send(Ok(())).is_ok()
                } else {
                    false
                }
            }
            // 拒答/失败(ok:false,error 词面可选):三路按等待面优先。
            (Some(false), _, _) => {
                let reason = payload
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("App 无法开启转码会话")
                    .to_string();
                if let Some(tx) = lock_ok(&self.pending_open).remove(&request_id) {
                    tx.send(Err(reason)).is_ok()
                } else if let Some(tx) = lock_ok(&self.pending_cancel).remove(&request_id) {
                    tx.send(Err(reason)).is_ok()
                } else if lock_ok(&self.live).contains_key(&request_id) {
                    // open 待答窗外且会话在册 = 管线失败标记(会话键 =
                    // request_id);不在册按未知帧拒(ack ok:false)
                    lock_ok(&self.failed).insert(request_id, reason);
                    true
                } else {
                    false
                }
            }
            // 畸形(缺 ok):按未知帧拒(坏形不炸桥,ack ok:false)。
            _ => false,
        }
    }
}

/// Windows 占位(镜像 [`ThumbBridge`] 占位面):fdpass 通道在 Windows 编译
/// 单元整体缺席,转码桥一律立即「不可用」——Android 工厂缝仅在 unix 门内
/// 装配,桌面 open 回 unsupported(行为与 T12 泛化前逐字节一致)。
#[cfg(not(unix))]
pub(crate) struct RenditionBridge;

#[cfg(not(unix))]
impl RenditionBridge {
    pub(crate) fn new(events: tokio::sync::broadcast::Sender<EventFrame>) -> Self {
        let _ = events;
        Self
    }

    // Windows 编译单元占位:消费面(工厂装配/fdpass 分派)全 unix 门,
    // 本平台仅构造即用不到逐方法——not(unix) 门 allow 沿 DestQueries 口径。
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) async fn open(&self, _path: &str, _start_at_ms: u64) -> Result<u64, String> {
        Err("转码桥不可用(本平台无 fd 通道)".to_string())
    }

    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn cancel(&self, _session: u64) {}

    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn segment_path(&self, _session: u64, _index: u32) -> Option<std::path::PathBuf> {
        None
    }

    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn failure(&self, _session: u64) -> Option<String> {
        None
    }

    #[cfg_attr(not(unix), allow(dead_code))] // 正式面经 FdBridgeHandler(unix 门;用例面亦 unix 门)
    pub(crate) fn deliver(&self, _request_id: u64, _payload: &serde_json::Value) -> bool {
        false
    }
}

// ---------- 收件目的地:在场查询 + 发布协议(P4a;0x02/0x03 已退役) ----------

/// App 在场应答(fdpass 0x04):行在且 size 与请求吻合才算
/// exists(行在而 size 不符 → App 侧折算 exists=false,引擎走 FULL)。
#[derive(Debug, Clone, Copy)]
pub(crate) struct DestPresence {
    pub exists: bool,
    pub size: u64,
}

/// 收件目的地的查询/发布解析器(`fs.query_dest` / `fs.publish` 的 daemon
/// 侧执行体;P4a 起承接 v2-P3 DestResolver 的全部幸存职责——0x02 fd 桥
/// 退役后收件侧再无 fd 交付面)。**cfg 无关**(查询与发布都不触 fd,
/// Windows host 单测与正式面同一路径)。
///
/// 协议(spec §6.5,通道实例纪律改二):0x04 与 0x05 共用**查询通道**与
/// **统一 id 计数器**——App 侧单通道单表,ack 不携 kind 的撞号串扰面
/// (F7 复审 Important A)由「单计数单通道」根治。两等待面:
/// - **在场查询**(0x04):`InboxDestIo::final_state` 广播 `fs.query_dest
///   {"request_id","rel","size"}` 并登记 oneshot,App 查 MediaStore 真实
///   行后回 `{request_id, exists, size}`。等待上限 3s
///   ([`QUERY_DEST_TIMEOUT`])。**失败方向铁律(F7,钉死不动)**:超时/
///   无应答/通道异常 → `None` = 「不在场」保守回答——对账不 Skip、引擎
///   重传。宁可重传,不可假完成。
/// - **发布**(0x05):发布协调器逐文件广播 `fs.publish
///   {"request_id","rel","staging_path","size"}`(rel = 记录 final_rel,
///   §6.4)并登记 oneshot,App 执行 MediaStore 发布后回
///   `{error?, ok, request_id}`(字母序);ok:false 即发布失败(error 可
///   带文案)。等待上限 30s 基值 + size/10MB 逐文件加算(尺寸感知,
///   [`publish_timeout_for_size`],终审 I-1;App 侧 insert+流拷贝+揭开
///   的 IO 上界;超窗「保存失败」收口,暂存保留待重试,§4)。
///   **逐文件独立 request_id、独立超时**(§6.1 多文件并发发布)。
///
/// 登记先于广播、id 单调、超时即摘(迟到应答按未知 request_id 拒,ack
/// ok:false,表不积陈项)——与 SourceResolver 同一纪律。
pub(crate) struct DestQueries {
    /// 事件广播出口(与作业事件同一 channel,所有已连 IPC 客户端可见)。
    events: tokio::sync::broadcast::Sender<EventFrame>,
    /// 在场查询等待面:request_id → 等待方(oneshot)。
    pending: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<DestPresence>>>,
    /// 发布等待面:request_id → 等待方(oneshot;Ok(()) = 发布成功,
    /// Err = App 失败文案)。
    pending_publish: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Result<(), String>>>>,
    /// **统一 id 单调源**(0x04/0x05 共用,§6.5;与 request_source 的空间
    /// 仍独立——两通道实例各异,ack 不携 kind)。
    next_id: AtomicU64,
    /// 在场查询应答等待上限(默认 3s;测试注入小值)。
    query_timeout: Duration,
    /// 建目录应答等待上限(默认 10s;测试注入小值)。
    ensure_dir_timeout: Duration,
    /// 发布超时的测试注入整体覆盖值(None = 无注入,逐文件按
    /// [`publish_timeout_for_size`] 尺寸感知基线)。
    publish_timeout: Option<Duration>,
}

impl DestQueries {
    pub(crate) fn new(events: tokio::sync::broadcast::Sender<EventFrame>) -> Self {
        Self {
            events,
            pending: Mutex::new(HashMap::new()),
            pending_publish: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(0),
            query_timeout: query_dest_timeout(),
            ensure_dir_timeout: ensure_dir_timeout(),
            publish_timeout: publish_timeout_override(),
        }
    }

    /// 在场查询:登记 oneshot → 广播事件 → 有界等待。`None` = 超时/
    /// 无应答/通道异常——**保守视为不在场**(失败方向铁律,见类型文档)。
    pub(crate) async fn query(&self, rel: &str, size: u64) -> Option<DestPresence> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let request_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        // 登记先于广播:事件落地即必有等待方,无丢失窗口
        lock_ok(&self.pending).insert(request_id, tx);
        let _ = self.events.send(EventFrame {
            method: EV_QUERY_DEST.into(),
            params: json!({
                "request_id": request_id,
                "rel": rel,
                "size": size,
            }),
        });
        let outcome = tokio::time::timeout(self.query_timeout, rx).await;
        // 先摘 pending(超时/异常路径):迟到的 0x04 按未知 request_id 拒,
        // 表不积陈项(重复 id 由单调源杜绝)
        lock_ok(&self.pending).remove(&request_id);
        match outcome {
            Ok(Ok(presence)) => Some(presence),
            // 等待方通道异常关闭(理论不可达:sender 恒先 send 或随 remove Drop)
            Ok(Err(_)) | Err(_) => None,
        }
    }

    /// fdpass 0x04 落点:交付等待方。false = 无此等待方(已超时/已应答),
    /// 调用方回 ack ok:false。
    #[cfg_attr(all(not(unix), not(test)), allow(dead_code))] // 正式面经 FdBridgeHandler(unix 门);host 单测直驱
    pub(crate) fn answer(&self, request_id: u64, exists: bool, size: u64) -> bool {
        match lock_ok(&self.pending).remove(&request_id) {
            Some(tx) => tx.send(DestPresence { exists, size }).is_ok(),
            None => false,
        }
    }

    /// 单文件发布:登记 oneshot → 广播 fs.publish → 有界等待(逐文件独立
    /// request_id/独立超时,§6.1)。Err = App 明确回否(ok:false,error
    /// 文案透传)或等待超时/通道异常(文案收口供「保存失败(N 项): …」
    /// 拼装)。staging_path 为暂存终件绝对路径(App 拷贝源)。
    pub(crate) async fn publish(
        &self,
        rel: &str,
        staging_path: &Path,
        size: u64,
    ) -> Result<(), String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let request_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        // 登记先于广播:事件落地即必有等待方,无丢失窗口
        lock_ok(&self.pending_publish).insert(request_id, tx);
        let _ = self.events.send(EventFrame {
            method: EV_PUBLISH.into(),
            params: json!({
                "request_id": request_id,
                "rel": rel,
                "staging_path": staging_path.display().to_string(),
                "size": size,
            }),
        });
        // 尺寸感知超时(终审 I-1):注入覆盖值恒定;正式路径按本件 size
        // 加算(30s 基值 + 每 10MB 1s)。
        let timeout = self
            .publish_timeout
            .unwrap_or_else(|| publish_timeout_for_size(size));
        let outcome = tokio::time::timeout(timeout, rx).await;
        // 先摘 pending_publish(超时/异常路径):迟到的 0x05 按未知
        // request_id 拒,表不积陈项
        lock_ok(&self.pending_publish).remove(&request_id);
        match outcome {
            Ok(Ok(r)) => r,
            // 等待方通道异常关闭(理论不可达:sender 恒先 send 或随 remove Drop)
            Ok(Err(_)) => Err("应答通道异常关闭".to_string()),
            Err(_) => Err(format!("等待 App 发布应答超时({timeout:?})")),
        }
    }

    /// fdpass 0x05 落点:交付发布等待方。false = 无此等待方(已超时/已应
    /// 答),调用方回 ack ok:false。error 文案仅在 ok:false 时有意义
    /// (App 发布失败原因,透传口径同 0x01 拒开)。
    #[cfg_attr(all(not(unix), not(test)), allow(dead_code))] // 正式面经 FdBridgeHandler(unix 门);host 单测直驱
    pub(crate) fn answer_publish(&self, request_id: u64, ok: bool, error: Option<&str>) -> bool {
        let verdict = if ok {
            Ok(())
        } else {
            Err(match error {
                Some(e) => format!("App 发布失败: {e}"),
                None => "App 发布失败".to_string(),
            })
        };
        match lock_ok(&self.pending_publish).remove(&request_id) {
            Some(tx) => tx.send(verdict).is_ok(),
            None => false,
        }
    }

    /// 目录行公开区建目录请求(V3-3 返工波 4 X6 修复轮):登记 oneshot →
    /// 广播 `fs.ensure_dir {request_id, rel}` → 有界等待。**应答复用 0x05
    /// publish_result 通道**(同 pending_publish 等待面/同 id 计数器——目录
    /// 无暂存件,不走 fs.publish 的 staging_path/size 参数;App 侧应答形状
    /// 与发布逐字节一致,ok:false = 建目录失败,error 词面透传)。Err =
    /// App 明确回否或等待超时/通道异常(旧 App 不识 fs.ensure_dir 即超时
    /// ——诚实失败收「保存失败」,绝不假成功:公开区不可达时目录行无处
    /// 落,沉默吞掉即 V3-3 评审 Important 的「暂存无限累积」变体)。
    /// 10s 上界:SAF createDirectory/FileManager createDirectory 毫秒级,
    /// 预算只覆盖进程调度与树查询链路。
    pub(crate) async fn ensure_dir(&self, rel: &str) -> Result<(), String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let request_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        // 登记先于广播(与 query/publish 同纪律):事件落地即必有等待方
        lock_ok(&self.pending_publish).insert(request_id, tx);
        let _ = self.events.send(EventFrame {
            method: EV_ENSURE_DIR.into(),
            params: json!({
                "request_id": request_id,
                "rel": rel,
            }),
        });
        let outcome = tokio::time::timeout(self.ensure_dir_timeout, rx).await;
        // 先摘 pending(超时/异常路径):迟到的 0x05 按未知 request_id 拒
        lock_ok(&self.pending_publish).remove(&request_id);
        match outcome {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("应答通道异常关闭".to_string()),
            Err(_) => Err(format!(
                "等待 App 建目录应答超时({:?})(App 不支持目录行或无应答)",
                self.ensure_dir_timeout
            )),
        }
    }
}
/// bridge 源表解析:逐条目串行 request_source(逐个,下一件的请求只在
/// 上一件 fd 落地后发出)→ `(SourceFile::Fd, rel)` 表(顺序保 items 序,
/// 与清单保序契约对齐)。任一条目失败即整单 Err(「源不可用: …」),
/// 已解析 fd 随半途表 Drop 全释放(无逐文件泄漏面)。
async fn resolve_bridge_sources(
    resolver: &SourceResolver,
    items: &[BridgeItem],
) -> Result<Vec<(SourceFile, String)>, String> {
    let mut sources = Vec::with_capacity(items.len());
    for it in items {
        let source = resolver.resolve(&it.r#ref).await?;
        sources.push((source, it.rel.clone()));
    }
    Ok(sources)
}

/// fdpass 消息的 daemon 分派(v2-P3 T4 落 `0x01 source_fd`;P4a 收件侧
/// 通道纪律改二:0x04/0x05 统一交付 [`DestQueries`],0x02 dest_fd/0x03
/// dest_commit 已随收件 fd 桥退役,值不复用):
/// - `0x01` + 1 fd → 交付 [`SourceResolver`];**无 fd 的 0x01 = App
///   拒开**(payload 可带 error 文案)→ resolve 立即失败;
/// - 未知 request_id(已超时/已交付/跨会话残留)→ ack ok:false,随帧
///   fd 就地 Drop 关闭;
/// - `0x04` dest_query(无 fd,F7 在场查询应答)→ 交付 DestQueries 的
///   查询等待面(final_state 对账的在场证明);字段缺失/随帧带 fd 按
///   未知消息口径 ack ok:false(不断连);
/// - `0x05` publish_result(无 fd,P4a 发布结果应答)→ 交付 DestQueries
///   的发布等待面(ok:false 时 error 文案可选,透传进「保存失败」终因);
///   ok 字段缺失/随帧带 fd 同按未知消息口径 ack ok:false(不断连);
/// - `0x06` photo_list(无 fd,R7 照片列表应答)→ 交付 PhotoBridge 列表
///   等待面(ok:false/畸形按失败交付,引擎按「桥不可用」收口);
/// - `0x07` photo_export(无 fd,R7 照片导出应答)→ 交付 PhotoBridge 导出
///   等待面(ok:false 时 error 文案可选,透传进作业失败终因);
/// - `0x08` serve_list / `0x09` serve_export / `0x0A` serve_delete(无 fd,
///   V3-4 §4.1 服务桥应答)→ 交付 ServeBridge 对应等待面(ok:false 时
///   error 文案可选,透传进「该根不可用」/作业失败终因);
/// - `0x0D` seek_fd(V4-1 T8 可 seek fd 源应答):带 fd → 交付 SeekBridge
///   等待面(fd 即收编);无 fd = App 拒开/不可开 → SeekBridge 失败等待
///   面(error 词面透传,读面落「导出再读」回退);
/// - `0x0B` thumb_data(V4-1 T9 缩略图应答,无 fd):交付 ThumbBridge 等
///   待面(`{ok,path}` 交付 / ok:false + error 词面透传,引擎面落既有回
///   退——缩略图缺位只是降级);随帧带 fd 按未知消息口径 ack ok:false
///   (0x0B 契约恒无 fd);
/// - `0x0C` rendition_data(V4-1 T13 转码控制应答,无 fd):按 payload 形
///   路由交付 RenditionBridge(open/cancel 回执、段路径回告记账、拒答/
///   管线失败标记);随帧带 fd / 缺 request_id 按未知消息口径 ack ok:false
///   (0x0C 契约恒无 fd);
/// - 未知 kind → ack ok:false(防御不断连——App 侧以 ack 判定应答是否
///   被受理)。
#[cfg(unix)]
pub(crate) struct FdBridgeHandler {
    sources: Arc<SourceResolver>,
    queries: Arc<DestQueries>,
    photo: Option<Arc<crate::photo::PhotoBridge>>,
    /// 服务桥(V3-4 §4.1;共享槽——roots.set 运行时建桥,逐消息现读):
    /// 0x08/0x09/0x0A 应答的交付面。None(无 bridge 根注册)按未知消息
    /// ack ok:false。
    serve: Arc<std::sync::RwLock<Option<Arc<crate::serve::ServeBridge>>>>,
    /// seek 源桥(V4-1 T8):0x0D seek_fd 应答的交付面(fd 全进程单实例,
    /// 与 preview 读面共用——[`Jobs::seek_bridge`])。
    seek: Arc<SeekBridge>,
    /// 缩略图桥(V4-1 T9):0x0B thumb_data 应答的交付面(全进程单实例,
    /// 与 thumb 引擎面共用——[`Jobs::thumb_bridge`])。
    thumb: Arc<ThumbBridge>,
    /// 转码控制桥(V4-1 T13):0x0C rendition_data 应答的交付面(全进程
    /// 单实例,与 rendition 工厂缝共用——[`Jobs::rendition_bridge`])。
    rendition: Arc<RenditionBridge>,
}

#[cfg(unix)]
impl FdBridgeHandler {
    /// daemon 装配面(Daemon::start 的 fdpass 监听循环):resolver 句柄
    /// 经 [`Jobs::source_resolver`] / [`Jobs::dest_queries`] /
    /// [`Jobs::seek_bridge`] 取得,全进程单实例共享;photo = 照片桥(R7;
    /// None = photo_serve 关,0x06/0x07 按未知消息 ack ok:false);serve =
    /// 服务桥共享槽(V3-4 §4.1);rendition = 转码控制桥(V4-1 T13,
    /// [`Jobs::rendition_bridge`])。
    pub(crate) fn new(
        sources: Arc<SourceResolver>,
        queries: Arc<DestQueries>,
        photo: Option<Arc<crate::photo::PhotoBridge>>,
        serve: Arc<std::sync::RwLock<Option<Arc<crate::serve::ServeBridge>>>>,
        seek: Arc<SeekBridge>,
        thumb: Arc<ThumbBridge>,
        rendition: Arc<RenditionBridge>,
    ) -> Self {
        Self {
            sources,
            queries,
            photo,
            serve,
            seek,
            thumb,
            rendition,
        }
    }
}

#[cfg(unix)]
impl FdMsgHandler for FdBridgeHandler {
    fn on_msg(&self, msg: FdMsg, reply: FdReply) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let sources = self.sources.clone();
        let queries = self.queries.clone();
        let photo = self.photo.clone();
        let serve = self.serve.read().unwrap().clone();
        let seek = self.seek.clone();
        let thumb = self.thumb.clone();
        let rendition = self.rendition.clone();
        Box::pin(async move {
            let request_id = msg.payload.get("request_id").and_then(Value::as_u64);
            let id_echo = msg.payload.get("request_id").cloned().unwrap_or(Value::Null);
            let ack = |ok: bool, error: Option<&str>| {
                let mut payload = json!({ "request_id": id_echo, "ok": ok });
                if let Some(e) = error {
                    payload["error"] = Value::from(e);
                }
                let _ = reply.send(FdMsg {
                    kind: KIND_ACK,
                    payload,
                    fd: None,
                });
            };
            match (msg.kind, msg.fd, request_id) {
                (KIND_SOURCE_FD, Some(fd), Some(id)) => {
                    if sources.deliver(id, fd) {
                        ack(true, None);
                    } else {
                        ack(false, Some("源请求已结束(超时或已交付)"));
                    }
                }
                // 无 fd 的 0x01 = 拒开(payload 的 error 文案可选)。文案
                // 由 daemon 收口成稳定词面(「App 拒开源(…)」)——任务
                // 失败语的词面是 UI/T10 的呈现契约,不透传 App 侧原始串
                (KIND_SOURCE_FD, None, Some(id)) => {
                    let reason = match msg.payload.get("error").and_then(Value::as_str) {
                        Some(detail) => format!("App 拒开源({detail})"),
                        None => "App 拒开源".to_string(),
                    };
                    if sources.refuse(id, &reason) {
                        ack(true, None);
                    } else {
                        ack(false, Some("源请求已结束(超时或已交付)"));
                    }
                }
                // 0x04 dest_query(F7 在场查询应答,无 fd):交付查询等待面;
                // exists/size 字段缺失按未知消息口径 ack ok:false(不断连)。
                (KIND_DEST_QUERY, None, Some(id)) => match (
                    msg.payload.get("exists").and_then(Value::as_bool),
                    msg.payload.get("size").and_then(Value::as_u64),
                ) {
                    (Some(exists), Some(size)) => {
                        if queries.answer(id, exists, size) {
                            ack(true, None);
                        } else {
                            ack(false, Some("查询请求已结束(超时或已应答)"));
                        }
                    }
                    _ => ack(false, Some("dest_query 字段缺失(exists/size)")),
                },
                // 0x05 publish_result(P4a 发布结果应答,无 fd):交付发布
                // 等待面;ok:false 时 error 文案可选(发布失败终因,透传)。
                (KIND_PUBLISH_RESULT, None, Some(id)) => {
                    match msg.payload.get("ok").and_then(Value::as_bool) {
                        Some(true) => {
                            if queries.answer_publish(id, true, None) {
                                ack(true, None);
                            } else {
                                ack(false, Some("发布请求已结束(超时或已应答)"));
                            }
                        }
                        Some(false) => {
                            let error = msg.payload.get("error").and_then(Value::as_str);
                            if queries.answer_publish(id, false, error) {
                                ack(true, None);
                            } else {
                                ack(false, Some("发布请求已结束(超时或已应答)"));
                            }
                        }
                        None => ack(false, Some("publish_result 字段缺失(ok)")),
                    }
                }
                // 0x06 photo_list(R7 照片列表应答,无 fd):交付 PhotoBridge
                // 列表等待面;photo 桥缺席(photo_serve 关)/字段畸形按未知
                // 消息口径 ack ok:false(不断连)。
                (KIND_PHOTO_LIST, None, Some(id)) => match photo.as_ref() {
                    Some(photo) => {
                        if photo.deliver_list(id, msg.payload) {
                            ack(true, None);
                        } else {
                            ack(false, Some("照片列表请求已结束(超时或已应答)"));
                        }
                    }
                    None => ack(false, Some("照片桥未启用(photo_serve 关)")),
                },
                // 0x07 photo_export(R7 照片导出应答,无 fd):交付 PhotoBridge
                // 导出等待面;缺席/畸形同上口径。
                (KIND_PHOTO_EXPORT, None, Some(id)) => match photo.as_ref() {
                    Some(photo) => {
                        if photo.deliver_export(id, msg.payload) {
                            ack(true, None);
                        } else {
                            ack(false, Some("照片导出请求已结束(超时或已应答)"));
                        }
                    }
                    None => ack(false, Some("照片桥未启用(photo_serve 关)")),
                },
                // 0x08 serve_list(V3-4 §4.1 服务桥列表应答,无 fd):交付
                // ServeBridge 列表等待面;桥缺席(无 bridge 根注册)/字段畸形
                // 按未知消息口径 ack ok:false(不断连)。
                (KIND_SERVE_LIST, None, Some(id)) => match serve.as_ref() {
                    Some(serve) => {
                        if serve.deliver_list(id, msg.payload) {
                            ack(true, None);
                        } else {
                            ack(false, Some("服务列表请求已结束(超时或已应答)"));
                        }
                    }
                    None => ack(false, Some("服务桥未启用(无 bridge 根注册)")),
                },
                // 0x09 serve_export(V3-4 §4.1 服务桥导出应答,无 fd):交付
                // ServeBridge 导出等待面;缺席/畸形同上口径。
                (KIND_SERVE_EXPORT, None, Some(id)) => match serve.as_ref() {
                    Some(serve) => {
                        if serve.deliver_export(id, msg.payload) {
                            ack(true, None);
                        } else {
                            ack(false, Some("服务导出请求已结束(超时或已应答)"));
                        }
                    }
                    None => ack(false, Some("服务桥未启用(无 bridge 根注册)")),
                },
                // 0x0A serve_delete(V3-4 §4.1 服务桥删除应答,无 fd):交付
                // ServeBridge 删除等待面;缺席/畸形同上口径。
                (KIND_SERVE_DELETE, None, Some(id)) => match serve.as_ref() {
                    Some(serve) => {
                        if serve.deliver_delete(id, msg.payload) {
                            ack(true, None);
                        } else {
                            ack(false, Some("服务删除请求已结束(超时或已应答)"));
                        }
                    }
                    None => ack(false, Some("服务桥未启用(无 bridge 根注册)")),
                },
                // 0x0D seek_fd + fd(V4-1 T8 可 seek fd 源交付):交付
                // SeekBridge 等待面(fd 即收编为 File);无此等待方(已超时/
                // 已交付)回 ack ok:false,fd 就地 Drop 关闭。
                (KIND_SEEK_FD, Some(fd), Some(id)) => {
                    if seek.deliver(id, fd) {
                        ack(true, None);
                    } else {
                        ack(false, Some("seek 源请求已结束(超时或已交付)"));
                    }
                }
                // 无 fd 的 0x0D = App 拒开/不可开(payload 的 error 词面
                // 可选;Err 即读面「导出再读」回退,词面仅日志消费)。
                (KIND_SEEK_FD, None, Some(id)) => {
                    let reason = match msg.payload.get("error").and_then(Value::as_str) {
                        Some(detail) => detail.to_string(),
                        None => "App 拒开 seek 源".to_string(),
                    };
                    if seek.refuse(id, &reason) {
                        ack(true, None);
                    } else {
                        ack(false, Some("seek 源请求已结束(超时或已交付)"));
                    }
                }
                // 0x0B thumb_data(V4-1 T9 缩略图应答,无 fd):交付
                // ThumbBridge 等待面({ok,path} 交付 / ok:false + error 词
                // 面透传,引擎面落既有回退);无此等待方(已超时/已应答)
                // 回 ack ok:false,App 侧生成件自有挂载清扫兜底。
                (KIND_THUMB_DATA, None, Some(id)) => {
                    if thumb.deliver(id, msg.payload) {
                        ack(true, None);
                    } else {
                        ack(false, Some("缩略图请求已结束(超时或已应答)"));
                    }
                }
                // 0x0C rendition_data(V4-1 T13 转码控制应答,无 fd):按
                // payload 形路由(open/cancel 回执 / 段路径回告 / 拒答或管
                // 线失败标记,RenditionBridge::deliver 内收口);无此等待方/
                // 会话按未知消息口径 ack ok:false(不断连);随帧带 fd 同按
                // 未知消息口径 ack ok:false(0x0C 契约恒无 fd)。
                (KIND_RENDITION_DATA, None, Some(id)) => {
                    if rendition.deliver(id, &msg.payload) {
                        ack(true, None);
                    } else {
                        ack(false, Some("转码请求已结束(超时或已应答)"));
                    }
                }
                _ => ack(false, Some("未知或暂不支持的 fdpass 消息")),
            }
        })
    }
}

// ---------- 发布协调器(P4a:收件私有暂存 + 完成发布) ----------

/// 发布协调器(spec §3.2/§6.1):round Ok(网络面收妥——全部落暂存、
/// finalize 过哈希)之后的**独立层**,驱动任务 保存中→(发布确认)→终态:
/// - 逐文件**并发** fs.publish(`DestQueries::publish`:独立 request_id、
///   独立 30s 超时;多文件不互相拖死);
/// - 全部应答 ok → 逐件收尾(删暂存终件 + 记录打 published,§6.2:记录
///   = Skip 锚保留)+ `settle_publish(true)`;匿名 incoming 卡直接落
///   done,**download 绑定卡的 done 合成留在驱动**(源端终态/混合后果的
///   终因只在源端,§6.1 终态合成增「发布已落定」条件——先落 done 会被
///   终态粘滞吞掉源端 failed 映射);
/// - 任一件失败 → `settle_publish(false)` + 立即 failed「保存失败(N 项):
///   首因」(**不分卡型**——本地终局事实,不让用户等源端);其余文件照常
///   发布保留(镜像 P2 部分缺失语义);失败件暂存保留待重试(§4)。
///
/// 取消竞速:起步即终态(取消先到)不发布——暂存保留;发布途中的取消不
/// 中断本协调器(收尾面的终态翻转对已终态卡自然无操作,已发布件照常
/// 清理,语义与「其余文件照常发布保留」一致)。
/// r70s #2:暂存发布对账(无作业面兜底)——扫**全量** done-未published
/// 且超龄(≥3min,避开在途协调器)的暂存件,逐件 fs.publish + 落定收尾。
/// 触发面 = daemon 启动 + App IPC 连接恢复(0→1)+ 60s 周期(见 lib.rs
/// [staging_reconcile_loop])。**实机动因**:传输进度事件把 App 事件消费
/// 压垮时,引擎按慢消费者断开其 IPC 连接——断开瞬间在飞的发布事件随之
/// 丢失,文件滞留私有暂存区(收件箱不可见;876 件相册转发实锤,用户
/// 侧只见「任务成功」收件箱空)。对账 = 断连/崩溃后的统一自愈面(此前
/// 仅重启也无人扫,纯死信)。串行逐件(轻 App);失败留待下轮(记录
/// 未打 published,幂等重入)。
pub(crate) async fn staging_reconcile(state: Arc<DaemonState>) {
    /// 单飞闸:周期触发与连接恢复触发可能并发,重入直接弃权。
    static RECONCILING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if RECONCILING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return; // 已在对账中
    }
    let result = staging_reconcile_inner(state).await;
    RECONCILING.store(false, std::sync::atomic::Ordering::SeqCst);
    result
}

async fn staging_reconcile_inner(state: Arc<DaemonState>) {
    let staging = state.inbox_staging();
    let scan = staging.clone();
    let items = match tokio::task::spawn_blocking(move || {
        crate::inbox_dest::unpublished_backlog(&scan, std::time::Duration::from_secs(180))
    })
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(%e, "暂存对账扫描任务收尾失败");
            return;
        }
    };
    if items.is_empty() {
        return;
    }
    tracing::info!(n = items.len(), "暂存对账:补发布 {} 件(断连/崩溃遗留)", items.len());
    let queries = state.jobs().dest_queries().clone();
    for it in items {
        match queries.publish(&it.final_rel, &it.path, it.size).await {
            Ok(()) => {
                let staging = staging.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    crate::inbox_dest::settle_published(&staging, &it);
                })
                .await;
            }
            Err(e) => {
                tracing::warn!(rel = %it.final_rel, %e, "对账发布失败(留待下轮)");
            }
        }
    }
}

async fn publish_coordinator(
    state: Arc<DaemonState>,
    core: Arc<JobCore>,
    items: Vec<crate::inbox_dest::PublishItem>,
) {
    if core.is_terminal() {
        return; // 取消竞速先到:不发布(暂存保留,重发走 republish 分支)
    }
    let queries = state.jobs().dest_queries().clone();
    // 逐文件并发发布(独立 request_id/独立超时;克隆进各自 future)
    let futs: Vec<_> = items
        .iter()
        .cloned()
        .map(|it| {
            let queries = queries.clone();
            async move {
                let r = queries.publish(&it.final_rel, &it.path, it.size).await;
                (it, r)
            }
        })
        .collect();
    let results = futures_util::future::join_all(futs).await;
    let mut oks: Vec<crate::inbox_dest::PublishItem> = Vec::new();
    let mut fails: Vec<(crate::inbox_dest::PublishItem, String)> = Vec::new();
    for (it, r) in results {
        match r {
            Ok(()) => oks.push(it),
            Err(e) => fails.push((it, e)),
        }
    }
    // 成功收尾批(阻塞 fs 面:删暂存终件 + 记录打 published)落线程池;
    // 尽力而为——App 的 ok 应答是发布事实的终审,本地簿记失败仅留痕
    // (文件残留/记录未打标 → 下次对账重收重发布,App 侧撞名由发布面
    // policy 收口,§6.4)。
    if !oks.is_empty() {
        let staging = state.inbox_staging();
        let n_ok = oks.len();
        if let Err(e) = tokio::task::spawn_blocking(move || {
            for it in &oks {
                crate::inbox_dest::settle_published(&staging, it);
            }
        })
        .await
        {
            tracing::warn!(%e, "发布收尾批任务收尾失败({n_ok} 件,簿记尽力而为)");
        }
    }
    if fails.is_empty() {
        core.settle_publish(true);
        if core.kind != "download" {
            core.finish("done", None); // 匿名卡无驱动,协调器直接收口
        }
        // download 绑定卡:done 合成留驱动(源端终态门 + 发布已落定)
        return;
    }
    let n = fails.len();
    let detail = fails
        .first()
        .map(|(_, e)| e.clone())
        .unwrap_or_else(|| "未知".to_string());
    core.settle_publish(false);
    core.finish(
        "failed",
        Some(format!("保存失败({n} 项): {detail}")),
    );
}

// ---------- 驱动监督(M4a-2) ----------

/// 驱动任务监督网:四个驱动(upload/download/remote_copy/local_copy)在
/// Ok/Err 两路都会 `core.finish(...)` 才返回,本包装只接**意外退出**——
/// panic(unwind)被 `catch_unwind` 捕获后,作业尚未终态即落 failed(文案
/// 钉死「内部错误: 传输驱动异常退出」),否则用户侧卡片永远 running 只能
/// 靠取消救。已终态(取消/完成竞速先到)不改写;正常路径透传无附加开销;
/// JoinHandle 形态不变(仍 JoinHandle<()>,返回 Ok);abort 取消路径不经
/// 此(挂起点直接杀任务,不产生 unwind)。panic 详情由默认 hook 照常落
/// stderr 留痕,此处不重复记日志。
async fn supervise_driver(core: Arc<JobCore>, fut: impl std::future::Future<Output = ()>) {
    use std::panic::AssertUnwindSafe;
    let caught = futures_util::FutureExt::catch_unwind(AssertUnwindSafe(fut)).await;
    if caught.is_err() && !core.is_terminal() {
        core.transition("failed", Some("内部错误: 传输驱动异常退出".into()));
    }
}

// ---------- upload 驱动 ----------

/// upload 的源形态(v2-P3 T4 泛化):路径形态(桌面/编排回显/重发,行为
/// 与泛化前一致)、bridge 形态(Android fd 桥:仅 transfer.start
/// `source:"bridge"` 入口,驱动起步逐文件 request_source 懒解析)、照片
/// 混合形态(R7:`/照片图库` 虚拟输入 + 真路径混合单,编排回显分区产物)
/// 或服务桥混合形态(V3-4 §4.1:bridge vpath 输入 + 上述任一混合——对端
/// 下载安卓 SAF 内容的编排回显)。
enum UploadSource {
    /// 路径形态:顶层输入(文件/目录),驱动内 collect_items 展开(部分
    /// 预检模式 = 已滤除消失项的现存输入)。
    Paths(Vec<PathBuf>),
    /// bridge 形态:逐文件元数据(元数据直构预扫,fd 懒解析)。
    Bridge(Vec<BridgeItem>),
    /// 虚拟输入混合形态(R7 + V3-4 §4.1):真路径 + 照片虚拟输入 + 服务
    /// 桥虚拟输入。`photo`/`serve` = 各自解析产物(items 供驱动 0x07/0x09
    /// 导出,rels/missing 供建卡合并);任一虚拟半边可空(纯单)。
    Mixed {
        paths: Vec<PathBuf>,
        photo: PhotoInputs,
        serve: ServeInputs,
    },
}

/// 照片单张的解析产物(R7):虚拟路径 + 清单 rel + 0x07 导出凭据(声明
/// 尺寸只进 rels 计数面,清单以导出件 fstat 为准,不随驱动项携带)。
#[derive(Debug, Clone)]
pub(crate) struct PhotoItem {
    pub vpath: String,
    pub rel: String,
    pub photo_id: String,
}

/// 照片输入解析集(建卡/驱动两侧共用):items = 文件项;rels = 含目录项
/// 的 rel 全集(目录自身/相册层,与 `ops::local_tree_rels` 同口径——重发
/// diff 的「全集」面);missing = partial(重发)模式下顶层已消失输入;
/// skipped = 截断账(R7 评审 I-2:App 侧单帧帽截断的相册,广告总数 − 实收
/// 数——作业 done 落「跳过 N 项」,静默缩水可见)。
#[derive(Debug, Clone, Default)]
pub(crate) struct PhotoInputs {
    pub items: Vec<PhotoItem>,
    pub rels: Vec<(String, bool, u64)>,
    pub missing: Vec<String>,
    pub skipped: u64,
}

/// 服务桥文件项(V3-4 §4.1):root/sub = 0x09 导出寻址(fs.serve_export
/// 事件载荷),vpath = 完整虚拟路径(记录/回显面),rel = 清单相对路径
/// (collect_items 语义);声明尺寸只进 rels 计数面,清单以导出件 fstat
/// 为准。
#[derive(Debug, Clone)]
pub(crate) struct ServeItem {
    pub root: String,
    pub sub: String,
    pub vpath: String,
    pub rel: String,
}

/// 服务桥输入解析集(建卡/驱动两侧共用,PhotoInputs 同构):items = 文件
/// 项;rels = 含目录项的 rel 全集(目录自身项,与 `ops::local_tree_rels`
/// 口径一致——重发 diff 的「全集」面;空子树不发行,接收端不为空目录建
/// 目录——photo 先例);missing = partial(重发)模式下顶层已消失输入;
/// skipped = 截断账(App 侧单帧帽截断的差额,作业 done 落「跳过 N 项」)。
#[derive(Debug, Clone, Default)]
pub(crate) struct ServeInputs {
    pub items: Vec<ServeItem>,
    pub rels: Vec<(String, bool, u64)>,
    pub missing: Vec<String>,
    pub skipped: u64,
}

/// 服务桥虚拟输入解析(V3-4 §4.1,resolve_photo_inputs 同构):逐输入判型
/// (根自身 = 目录;子路径 = 列父目录找条目)→ 文件输入直接成项,目录输
/// 入经 fs.serve_list **递归整树展开**(SAF 树任意深度;相册两级的照片特
/// 例在此泛化)。清单 rel = 输入基段(spec 名优先,坏名回退根末段)+
/// 输入内相对路径(collect_items 语义,rels 含目录自身项)。partial(重
/// 发)模式:判型/列表不可得 → 顶层输入收 missing(照实缺,优雅面);非
/// partial:即硬失败(编排回显 detail)。全部输入无文件项 → Err(空目录/
/// 缺失按 photo 先例收口——不发行目录行)。
async fn resolve_serve_inputs(
    state: &Arc<DaemonState>,
    inputs: Vec<(String, crate::roots::BridgeHit)>,
    partial_mode: bool,
) -> Result<ServeInputs, String> {
    let Some(serve) = state.serve() else {
        return Err("服务桥不可用(应用未连接或无 bridge 根注册)".into());
    };
    let mut out = ServeInputs::default();
    let mut seen_rels: HashSet<String> = HashSet::new();
    for (raw, hit) in inputs {
        // 输入基段(collect_items 语义 = 输入名;photo rel_base 同构):
        // 根自身输入 → 根显示名(spec 名优先,坏名回退根末段);根下路径
        // 输入 → 末段。rel 是接收端落盘口径,坏名不得渗入清单校验。
        let base = if hit.sub.is_empty() {
            if !hit.name.is_empty() && crate::serve::name_ok(&hit.name) {
                hit.name.clone()
            } else {
                std::path::Path::new(&hit.root)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| hit.root.clone())
            }
        } else {
            hit.sub.rsplit('/').next().unwrap_or(&hit.sub).to_string()
        };
        // 判型:根自身恒目录;子路径列父目录找条目(尺寸/children 随条目
        // 带回——文件项尺寸进 rels 计数面,目录项 children 供截断账)。
        let (is_dir, advertised, fsize) = if hit.sub.is_empty() {
            (true, None, 0u64)
        } else {
            let name = hit.sub.rsplit('/').next().unwrap_or(&hit.sub);
            let parent = crate::serve::parent_sub(&hit.sub);
            match serve.list(&hit.root, &parent).await {
                Ok((entries, _)) => match entries.iter().find(|e| e.name == name) {
                    Some(e) => (e.is_dir, e.children, e.size),
                    None => {
                        if partial_mode {
                            out.missing.push(raw.clone());
                            continue;
                        }
                        return Err(format!("服务目录不存在({raw})"));
                    }
                },
                Err(m) => {
                    if partial_mode {
                        out.missing.push(raw.clone());
                        continue;
                    }
                    return Err(format!("服务目录不可用({raw}): {m}"));
                }
            }
        };
        if is_dir {
            out.rels.push((base.clone(), true, 0));
            walk_serve_dir(
                &serve,
                &hit.root,
                &hit.sub,
                &base,
                "",
                advertised,
                &mut out,
                &mut seen_rels,
            )
            .await?;
        } else {
            if !seen_rels.insert(base.clone()) {
                return Err(format!("重复 rel: {base}"));
            }
            out.rels.push((base.clone(), false, fsize));
            out.items.push(ServeItem {
                root: hit.root.clone(),
                sub: hit.sub.clone(),
                vpath: raw,
                rel: base,
            });
        }
    }
    if out.items.is_empty() {
        if partial_mode {
            return Err("无可传内容(服务目录已不存在或为空)".into());
        }
        return Err("无可传内容(服务目录不存在或为空)".into());
    }
    Ok(out)
}

/// 服务桥目录递归展开(任意深度,walk_dir 的桥版):当前目录 list → 文
/// 件项成 item(rel = 基段/输入内相对路径/名)+ 文件 rel;目录项先记目录
/// rel 再递归。截断账:广告 children − 实收数进 skipped(作业「跳过 N 项」
/// 呈现;children 留真值,差额由跳过行解释)。
#[allow(clippy::too_many_arguments)]
async fn walk_serve_dir(
    serve: &Arc<crate::serve::ServeBridge>,
    root: &str,
    sub: &str,
    base: &str,
    inner: &str,
    advertised: Option<u32>,
    out: &mut ServeInputs,
    seen_rels: &mut HashSet<String>,
) -> Result<(), String> {
    let (entries, truncated) = serve
        .list(root, sub)
        .await
        .map_err(|m| format!("服务目录列表不可用({root}/{sub}): {m}"))?;
    if truncated {
        out.skipped += advertised
            .map(u64::from)
            .unwrap_or(entries.len() as u64)
            .saturating_sub(entries.len() as u64);
    }
    for e in entries.iter().filter(|e| !e.is_dir) {
        let rel = if inner.is_empty() {
            format!("{base}/{}", e.name)
        } else {
            format!("{base}/{inner}/{}", e.name)
        };
        if !seen_rels.insert(rel.clone()) {
            return Err(format!("重复 rel: {rel}"));
        }
        out.rels.push((rel.clone(), false, e.size));
        out.items.push(ServeItem {
            root: root.to_string(),
            sub: crate::serve::child_sub(sub, &e.name),
            vpath: crate::serve::join_vpath(root, sub, &e.name),
            rel,
        });
    }
    for e in entries.iter().filter(|e| e.is_dir) {
        let dir_inner = if inner.is_empty() {
            e.name.clone()
        } else {
            format!("{inner}/{}", e.name)
        };
        let dir_rel = format!("{base}/{dir_inner}");
        if !seen_rels.insert(dir_rel.clone()) {
            return Err(format!("重复 rel: {dir_rel}"));
        }
        out.rels.push((dir_rel, true, 0));
        Box::pin(walk_serve_dir(
            serve,
            root,
            &crate::serve::child_sub(sub, &e.name),
            base,
            &dir_inner,
            e.children,
            out,
            seen_rels,
        ))
        .await?;
    }
    Ok(())
}

/// bridge 上行条目(transfer.start `source:"bridge"` 的 items 元素;字段
/// 面钉死 v2-P3 T4)。`ref` 为 App 侧源引用(持久 URI 等,daemon 不
/// 解释,request_source 原样回传);`rel` 为清单相对路径(接收端落盘
/// 口径);`size`/`mtime` 为声明值(计数/记录面;清单 size 以 fd 的
/// fstat 为准)。
pub(crate) struct BridgeItem {
    pub r#ref: String,
    pub rel: String,
    pub size: u64,
    /// 契约钉死字段(计划 Interfaces 面;App 侧条目元数据)。daemon 当期
    /// 无消费点(清单面以 fd 的 fstat 为准),T6/T10 的对账/呈现面再取用
    /// ——按 allow 留痕,不删契约字段。
    #[allow(dead_code)]
    pub mtime: i64,
}

/// upload 驱动任务的载荷(spawn 边界一次性搬移)。
struct UploadJob {
    /// 源形态:路径(顶层输入)或 bridge(逐文件元数据)。
    source: UploadSource,
    to: String,
    dir: String,
    policy: TransferPolicy,
    cut_src: bool,
    /// 顶层已消失的输入(重发部分预检面,非空 = 重发):驱动照常传完在的
    /// 文件,Ok 后据此落 failed(spec §5.1 混合后果)。
    missing: Vec<String>,
    /// old_rels − 新预扫 rels:推流前对端 `.mtdss` 残留的清理清单(尽力
    /// 而为,失败仅 warn 不阻断,spec §5.3)。
    dropped: Vec<String>,
}

/// 路径形态预扫(Paths/Mixed 两臂共用,R7 抽取零语义变化):存在性
/// (partial 模式滤消失项收进 missing)+ 全树 rel 展开(阻塞池)。返回
/// (在的顶层输入, rels 全集含目录项, missing)。
async fn prescan_paths(
    files: Vec<PathBuf>,
    partial_mode: bool,
) -> Result<(Vec<PathBuf>, Vec<(String, bool, u64)>, Vec<String>), String> {
    tokio::task::spawn_blocking(move || {
        let (present, missing) = if partial_mode {
            let mut present = Vec::with_capacity(files.len());
            let mut missing = Vec::new();
            for f in files {
                match std::fs::symlink_metadata(&f) {
                    Ok(_) => present.push(f),
                    Err(_) => missing.push(f.to_string_lossy().into_owned()),
                }
            }
            (present, missing)
        } else {
            (files, Vec::new())
        };
        let rels = crate::ops::local_tree_rels(&present);
        Ok((present, rels, missing))
    })
    .await
    .map_err(|e| format!("扫描任务失败: {e}"))?
}

/// 照片虚拟输入解析(R7):逐输入经照片桥(0x06 列表/stat)展开成
/// PhotoItem 集。文件输入 = 单查(缓存/重列;photo_id 随缓存);目录输入
/// (相册/整库)= 列表展开,整库输入对相册层再展开一层(虚拟树固定两级
/// ——根→相册→照片);清单 rel = 输入末段/内部相对(collect_items 语义,
/// rels 含目录自身项,与 `ops::local_tree_rels` 口径一致)。partial(重发)
/// 模式:单查/列表不可得 → 顶层输入收 missing(照实缺,优雅面);非
/// partial:文件缺失/列表失败即硬失败(编排回显 detail)。全部输入无照片
/// → Err(partial 模式「无可传内容」,失败原样透传文案)。
async fn resolve_photo_inputs(
    state: &Arc<DaemonState>,
    inputs: &[(String, String)],
    partial_mode: bool,
) -> Result<PhotoInputs, String> {
    let Some(bridge) = state.photo() else {
        return Err("照片桥不可用(照片权限未授予或应用未运行)".into());
    };
    let mut out = PhotoInputs::default();
    let mut seen_rels: HashSet<String> = HashSet::new();
    for (raw, sub) in inputs {
        let base = crate::photo::rel_base(sub);
        // 判型单查(缓存优先,miss 重列父目录)
        let dir_entry = match bridge.stat_with_id(&crate::photo::full_vpath(sub)).await {
            Ok(v) => v,
            Err(err) => {
                if partial_mode {
                    out.missing.push(raw.clone());
                    continue;
                }
                return Err(format!("照片不存在({raw}): {err}"));
            }
        };
        if dir_entry.0.is_dir {
            // 目录输入:rel 含目录自身项;列表展开照片;根输入(sub 空)
            // 的目录项 = 相册,再展开一层(photos 混在相册?v1 相册只含
            // 照片——根层的照片项理论不出,防御按相册层序照收)
            out.rels.push((base.clone(), true, 0));
            let advertised = dir_entry.0.children;
            let (entries, trunc) = match bridge.list(sub).await {
                Ok(v) => v,
                Err(m) => {
                    if partial_mode {
                        out.missing.push(raw.clone());
                        continue;
                    }
                    return Err(format!("照片列表不可用({raw}): {m}"));
                }
            };
            // 截断账(R7 评审 I-2):App 侧单帧帽截断 → 广告总数 − 实收数
            // 进 skipped(作业面「跳过 N 项」呈现;children 留真值,差额
            // 由跳过行解释)。
            if trunc {
                let advertised =
                    advertised.map(u64::from).unwrap_or_else(|| entries.len() as u64);
                out.skipped += advertised.saturating_sub(entries.len() as u64);
            }
            // 先收文件项,再对目录项(仅根层)逐相册展开
            for e in entries.iter().filter(|e| !e.is_dir) {
                push_photo_item(&mut out, &mut seen_rels, sub, &base, e)?;
            }
            for e in entries.iter().filter(|e| e.is_dir) {
                let album_rel = format!("{base}/{}", e.name);
                if !seen_rels.insert(album_rel.clone()) {
                    return Err(format!("重复 rel: {album_rel}"));
                }
                out.rels.push((album_rel, true, 0));
                let album_sub = if sub.is_empty() {
                    e.name.clone()
                } else {
                    format!("{sub}/{}", e.name)
                };
                let (photos, trunc) = bridge
                    .list(&album_sub)
                    .await
                    .map_err(|m| format!("照片列表不可用({}): {m}", e.name))?;
                // 截断账(嵌套展开臂,口径同上:广告 = 根列表项 children)
                if trunc {
                    let advertised = e.children.map(u64::from).unwrap_or_else(|| photos.len() as u64);
                    out.skipped += advertised.saturating_sub(photos.len() as u64);
                }
                for p in photos.iter().filter(|p| !p.is_dir) {
                    push_photo_item(&mut out, &mut seen_rels, &album_sub, &base, p)?;
                }
            }
        } else {
            // 文件输入:photo_id 来自缓存单查(目录项恒 None)
            let Some(photo_id) = dir_entry.1 else {
                if partial_mode {
                    out.missing.push(raw.clone());
                    continue;
                }
                return Err(format!("照片不存在({raw}): 导出凭据缺失"));
            };
            if !seen_rels.insert(base.clone()) {
                return Err(format!("重复 rel: {base}"));
            }
            out.rels.push((base.clone(), false, dir_entry.0.size));
            out.items.push(PhotoItem {
                vpath: crate::photo::full_vpath(sub),
                rel: base,
                photo_id,
            });
        }
    }
    if out.items.is_empty() {
        if partial_mode {
            return Err("无可传内容(照片已不存在)".into());
        }
        return Err("无可传内容(照片不存在或相册为空)".into());
    }
    Ok(out)
}

/// 展开一张照片项(目录输入臂共用):rel = 基段/输入内相对路径。输入内
/// 相对 = 相册输入自身名(sub == base,照片直接在其下)或更深层(sub 为
/// 相册名,根输入的展开——rel 多一段);根层散照(sub 空)同前者。
fn push_photo_item(
    out: &mut PhotoInputs,
    seen_rels: &mut HashSet<String>,
    sub: &str,
    base: &str,
    e: &crate::photo::PhotoEntry,
) -> Result<(), String> {
    let inner = if sub.is_empty() || sub == base {
        e.name.clone()
    } else {
        format!("{sub}/{}", e.name)
    };
    let rel = format!("{base}/{inner}");
    if !seen_rels.insert(rel.clone()) {
        return Err(format!("重复 rel: {rel}"));
    }
    out.rels.push((rel.clone(), false, e.size));
    out.items.push(PhotoItem {
        vpath: crate::photo::join_vpath(sub, &e.name),
        rel,
        photo_id: e.photo_id.clone().unwrap_or_default(),
    });
    Ok(())
}


/// 进度回调进注册表(聚合计数 + 速度 EMA + 节流事件);推流前尽力清理
/// dropped 的对端残留(重发路径);成功且 cut → 本地删源(先于 done 落
/// 定);终态按结果落定(取消竞速时粘滞,先到者胜):Ok 且 missing 非空
/// = 混合后果 failed(在的文件已照常交付),否则 done。
async fn upload_driver(
    state: Arc<DaemonState>,
    core: Arc<JobCore>,
    job: UploadJob,
    pause: Arc<PauseGate>,
    cancel_rx: watch::Receiver<bool>,
) {
    core.begin_running(pause.paused());
    let Some(session) = state.session() else {
        core.finish("failed", Some("未登录,作业无法发起".into()));
        return;
    };
    let spec = crate::flow::SendSpec {
        target_dir: job.dir.clone(),
        job_id: core.id.clone(),
        // V3-1 §6:建卡算好的任务代表名随 ConnectRequest 下发,接收端会话
        // 行同名(接收端非空采纳;旧接收端忽略未知字段,互通不破)
        display_name: core.meta.name.clone(),
        policy: job.policy.clone(),
        // R6g:建卡 meta.rel_sizes 的合计(建表后扫描面已入 meta)——
        // 接收端匿名卡进度分母清单前托底
        total_bytes: core.meta.rel_sizes.values().sum::<u64>(),
    };
    // 源表物化(v2-P3 T4):路径形态 collect_items 展开(阻塞走盘,
    // collect_items 逻辑零改动);bridge 形态经 SourceResolver 逐文件
    // request_source 解析(逐个串行;建表后整表存活至 hash+send 收尾,
    // 见 SourceResolver 文档);照片形态(R7)逐件 0x07 导出 App 临时件
    // 后按普通文件路径入表(串行导出与 bridge 同节奏);服务桥形态
    // (V3-4 §4.1)逐件 0x09 导出 `{home}/serve-tmp/` 临时件,同节奏。
    // 任一失败即整单收束 failed(路径形态文案与泛化前一致;bridge 为
    // 「源不可用: …」;照片/服务桥为 App 拒导/超时文案),已解析 fd /
    // 已导出临时件随失败收尾释放。
    let (sources, photo_temps, serve_temps): (
        Vec<(SourceFile, String)>,
        Vec<PathBuf>,
        Vec<PathBuf>,
    ) = match &job.source {
        UploadSource::Paths(files) => match crate::flow::path_sources(files).await {
            Ok(v) => (v, Vec::new(), Vec::new()),
            Err(e) => {
                core.finish("failed", Some(format!("{e:#}")));
                return;
            }
        },
        UploadSource::Bridge(items) => {
            match resolve_bridge_sources(state.jobs().source_resolver(), items).await {
                Ok(v) => (v, Vec::new(), Vec::new()),
                Err(e) => {
                    core.finish("failed", Some(e));
                    return;
                }
            }
        }
        UploadSource::Mixed { paths, photo, serve } => {
            let mut sources = if paths.is_empty() {
                Vec::new()
            } else {
                match crate::flow::path_sources(paths).await {
                    Ok(v) => v,
                    Err(e) => {
                        core.finish("failed", Some(format!("{e:#}")));
                        return;
                    }
                }
            };
            let mut photo_temps = Vec::new();
            if !photo.items.is_empty() {
                let Some(bridge) = state.photo() else {
                    core.finish("failed", Some("照片桥不可用(照片权限未授予或应用未运行)".into()));
                    return;
                };
                photo_temps = Vec::with_capacity(photo.items.len());
                for it in &photo.items {
                    match bridge.export(&it.photo_id).await {
                        Ok(temp) => {
                            // 回传路径前缀约束(R7 评审 cheap-a):0x07 path 必须落
                            // 在导出临时目录内(App 侧 bug 不得诱使引擎读/删目录外
                            // 文件;fail-closed)。
                            if !crate::photo::path_under_serve_dir(&state.home(), &temp) {
                                cleanup_photo_temps(&state.home(), &photo_temps).await;
                                core.finish(
                                    "failed",
                                    Some(format!(
                                        "App 照片导出失败: 回传路径越出照片服务目录({})",
                                        temp.display()
                                    )),
                                );
                                return;
                            }
                            sources.push((SourceFile::Path(temp.clone()), it.rel.clone()));
                            photo_temps.push(temp);
                        }
                        Err(e) => {
                            // 半途失败:已导出临时件就地回收(终态失败语义,
                            // 不留 photo-serve 残件)
                            cleanup_photo_temps(&state.home(), &photo_temps).await;
                            core.finish("failed", Some(e));
                            return;
                        }
                    }
                }
            }
            let mut serve_temps = Vec::new();
            if !serve.items.is_empty() {
                let Some(bridge) = state.serve() else {
                    cleanup_photo_temps(&state.home(), &photo_temps).await;
                    core.finish(
                        "failed",
                        Some("服务桥不可用(应用未连接或无 bridge 根注册)".into()),
                    );
                    return;
                };
                serve_temps = Vec::with_capacity(serve.items.len());
                for it in &serve.items {
                    match bridge.export(&it.root, &it.sub).await {
                        Ok(temp) => {
                            // 回传路径前缀约束(0x09 path 必须落 serve-tmp 内,
                            // 0x07 同款 fail-closed):
                            if !crate::serve::path_under_serve_dir(&state.home(), &temp) {
                                cleanup_photo_temps(&state.home(), &photo_temps).await;
                                crate::serve::cleanup_serve_temps(&state.home(), &serve_temps).await;
                                core.finish(
                                    "failed",
                                    Some(format!(
                                        "App 服务导出失败: 回传路径越出服务临时目录({})",
                                        temp.display()
                                    )),
                                );
                                return;
                            }
                            sources.push((SourceFile::Path(temp.clone()), it.rel.clone()));
                            serve_temps.push(temp);
                        }
                        Err(e) => {
                            cleanup_photo_temps(&state.home(), &photo_temps).await;
                            crate::serve::cleanup_serve_temps(&state.home(), &serve_temps).await;
                            core.finish("failed", Some(e.to_string()));
                            return;
                        }
                    }
                }
            }
            (sources, photo_temps, serve_temps)
        }
    };
    // 推流前(重发路径):dropped 的对端 `.mtdss` 残留清理,尽力而为——
    // 失败仅 warn 不阻断(spec §5.1;对端离线时传输自会按退避口径收场,
    // 清理缺席无害,残留留给下一次重发清理)。
    if !job.dropped.is_empty() {
        if let Err(e) = state
            .ctrl()
            .cleanup_outbox(&state, &job.to, &job.dir, &job.dropped)
            .await
        {
            tracing::warn!(detail = %e.rpc().1, "dropped 残留清理失败(不阻断)");
        }
    }
    // 进度回调:引擎 SendProgress → 注册表聚合/节流事件(克隆 Arc 进闭包,
    // out_report 另行借用 core 打日志,两者不冲突)
    let tracking = core.clone();
    let progress = Arc::new(
        move |p: &SendProgress<'_>| -> () { tracking.track_send(p) },
    );
    // on_relay(v2-P1c T5):兜底生效即调恰一次 → 注册表印 relay 标记(闭包
    // 捕获 state+job_id;遗留 send 无此面)
    let relay_state = state.clone();
    let relay_job = core.id.clone();
    let on_relay = Arc::new(move || relay_state.jobs().mark_relay(&relay_job));
    let ctl = crate::flow::SendCtl {
        pause: Some(pause),
        cancel: Some(cancel_rx),
        progress: Some(progress),
        on_relay: Some(on_relay),
    };
    let home = state.home();
    let opts = state.send_opts();
    // 遗留 send_log 事件不进作业面(event.transfer 是作业的进度契约);
    // 清单/完成行落 tracing 供排障。
    let out_report = |line: &str| tracing::info!(job = %core.id, "{line}");
    let result = crate::flow::run_send_with(
        &state,
        &session,
        &home,
        state.hub(),
        sources,
        &job.to,
        &spec,
        &out_report,
        &opts,
        &ctl,
    )
    .await;
    // 导出临时件清理(R7 + V3-4 §4.1):传输终局(成败/取消皆然)即
    // unlink——源本体不动,临时件寿命只覆盖本轮传输(读面在 run_send_with
    // 内收口,此处其后,无在途读)。
    if !photo_temps.is_empty() {
        cleanup_photo_temps(&state.home(), &photo_temps).await;
    }
    if !serve_temps.is_empty() {
        crate::serve::cleanup_serve_temps(&state.home(), &serve_temps).await;
    }
    match result {
        Ok(()) => {
            // 截断账(R7 评审 I-2;V3-4 §4.1 服务桥同口径):App 侧单帧帽
            // 截断的目录,广告总数 − 实收数在终态前落 skipped(卡片/终态帧
            // 「跳过 N 项」,静默缩水可见;children 留真值,差额由跳过行
            // 解释)。
            if let UploadSource::Mixed { photo, serve, .. } = &job.source {
                let skipped = photo.skipped + serve.skipped;
                if skipped > 0 {
                    core.record_skipped(skipped);
                }
            }
            // cut 收尾:仅路径形态(bridge 形态 Android UI 恒 cut=false,
            // spec §5.2 裁定④;引擎侧防御 no-op 留痕,不 panic)。照片/
            // 服务桥虚拟半边只读——编排回显恒 cut=false,防御臂同 no-op
            // (cut 只及真路径半边)。
            if job.cut_src {
                match &job.source {
                    UploadSource::Paths(files) => cut_finalize(files).await,
                    UploadSource::Mixed { paths, .. } if !paths.is_empty() => {
                        cut_finalize(paths).await
                    }
                    UploadSource::Bridge(_) | UploadSource::Mixed { .. } => {
                        tracing::warn!(job = %core.id, "bridge/照片形态不支持 cut,跳过删源")
                    }
                }
            }
            // 混合后果(spec §5.1):驱动 Ok 且有源已消失 → failed 带缺失
            // 计数(在的文件已照常传完交付);否则 done。
            if job.missing.is_empty() {
                core.finish("done", None);
            } else {
                core.finish(
                    "failed",
                    Some(format!(
                        "{} 项源已不存在(已清理对端残留)",
                        job.missing.len()
                    )),
                );
            }
        }
        Err(e) => core.finish("failed", Some(format!("{e:#}"))),
    }
}

/// 照片导出临时件回收(R7,尽力而为):逐个 unlink,失败仅留痕(App 侧
/// 有启动清扫兜底,spec §5.2 同哲学——暂存面自愈,不阻断主流程)。删除
/// 面约束在导出临时目录前缀内(R7 评审 cheap-a:入表路径虽已验,清理面
/// 二次把门——前缀外路径拒删留痕)。
async fn cleanup_photo_temps(home: &Path, temps: &[PathBuf]) {
    if temps.is_empty() {
        return;
    }
    let temps = temps.to_vec();
    let serve = crate::photo::serve_dir(home);
    let _ = tokio::task::spawn_blocking(move || {
        for t in &temps {
            if !t.starts_with(&serve) {
                tracing::warn!(path = %t.display(), "照片导出临时件越出服务目录,拒删");
                continue;
            }
            if let Err(err) = std::fs::remove_file(t) {
                tracing::warn!(path = %t.display(), %err, "照片导出临时件清理失败(App 清扫兜底)");
            }
        }
    })
    .await;
}

/// cut 收尾:驱动成功后本地删源(delete_paths 回收优先,尽力而为——
/// 失败仅留痕不翻终态;删源先于 done 落定,wait 返回时磁盘事实已定)。
async fn cut_finalize(files: &[PathBuf]) {
    let paths: Vec<String> = files
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    match tokio::task::spawn_blocking(move || mtdss_core::fs::delete_paths(&paths, false)).await {
        Ok(Ok((deleted, recycled, failed))) if failed.is_empty() => {
            tracing::info!(deleted, recycled, "cut 删源完成(回收优先)")
        }
        Ok(Ok((deleted, recycled, failed))) => {
            tracing::warn!(deleted, recycled, ?failed, "cut 删源部分失败(尽力回收)")
        }
        Ok(Err(e)) => tracing::warn!(%e, "cut 删源失败(源保留)"),
        Err(e) => tracing::warn!(%e, "cut 删源任务收尾失败(源保留)"),
    }
}

// ---------- download 驱动(Task 7) ----------

/// download 驱动任务的载荷(spawn 边界一次性搬移)。
struct DownloadJob {
    /// 源设备(orchestrate 的 ctrl 对端;cancel_job 通知同一对端)。
    src_device: String,
    /// 远端绝对路径(源端视角)。
    paths: Vec<String>,
    /// 本机落盘目录(已校验绝对形态)。
    dir: String,
    policy: TransferPolicy,
    /// 成功后对源端 ctrl delete 源路径(回收优先,尽力而为)。
    cut: bool,
    /// 重发编排的旧 rel 集(reinitiate download,Task 8):orchestrate 携
    /// 给源端做 partial 预检 + dropped 统一清本端残留;空 = 普通首发。
    old_rels: Vec<String>,
}

/// download 驱动的源端作业态轮询间隔:轮失败后的源端重试间隙里,本地作业
/// 保持 running 等重来的 ConnectRequest;终局失败(源端重试耗尽/协议终局/
/// 查询持续不可达)由本探测收口。3s = 失败感知延迟与 ctrl 请求开销的折中
/// (池内连接复用,单次请求毫秒级)。
const DOWNLOAD_SOURCE_POLL: Duration = Duration::from_secs(3);

/// download 驱动:orchestrate 到源设备(源端起同 id upload 驱动;重发编排
/// 携 old_rels,源端 partial 预检 + dropped 统一清本端残留)→ 周期 job_query
/// 探测源端作业态合流收口(见 `download_wait_terminal`):源端 failed/
/// missing → 本地 failed;源端 cancelled → 本地 cancelled;源端 done + 轮
/// Ok 落定 → done。回带 rels 非空即回填 store(重发原料)。done 且 cut →
/// 对源端 ctrl delete 源路径(回收优先,尽力而为,失败仅留痕不翻终态)。
async fn download_driver(state: Arc<DaemonState>, core: Arc<JobCore>, job: DownloadJob, pause: Arc<PauseGate>) {
    core.begin_running(pause.paused());
    download_network_phase(&state, core, job).await;
}

/// download 的网络相本体(编排 → 源端作业态轮询合流收口):download_driver
/// 与收件箱重发驱动([`inbox_republish_driver`] 的相位二)共用——后者在
/// republish 相落定后以同一编排面重收缺失集,staged 件经发布落定的记录门
/// + 0x04 在场查询天然 Skip(分区保证,spec §6.3)。
async fn download_network_phase(state: &Arc<DaemonState>, core: Arc<JobCore>, job: DownloadJob) {
    let ctrl = state.ctrl();
    // orchestrate:to_device = 自己(源端把数据传回本机)
    let me = match state.self_device_id() {
        Some(me) => me,
        None => {
            core.finish("failed", Some("未登录,作业无法发起".into()));
            return;
        }
    };
    let resp = match ctrl
        .orchestrate(
            state,
            &job.src_device,
            &core.id,
            &me,
            &job.paths,
            &job.dir,
            &job.policy,
            &job.old_rels,
            // V3-1 §6:任务代表名随编排下发(建卡算好的那一个串)
            &core.meta.name,
            // R6g:meta.bytes_total(download 起卡为 0——上传侧的 src 端
            // stat 合计在此不可得,留 0 待源端真值;若建卡面已知则托底)
            core.meta.bytes_total,
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let (_, msg) = e.rpc();
            core.finish("failed", Some(msg));
            return;
        }
    };
    if !resp.accepted {
        core.finish("failed", Some(format!("源端拒绝编排: {}", resp.detail)));
        return;
    }
    // 源端作业态轮询的注入面(评审 Important#2 可测缝):生产 = ctrl
    // job_query,查询失败映射 None(忽略,下轮再试);测试注入合成态。
    // 回带 rels 原样透传(非空回填在 wait_terminal 收口,spec §4.1)。
    let poll_ctrl = ctrl.clone();
    let poll_state = state.clone();
    let poll_id = core.id.clone();
    let poll_src = job.src_device.clone();
    let poll_core = core.clone();
    let mut poll = move || {
        let (ctrl, st, id, src, core) = (
            poll_ctrl.clone(),
            poll_state.clone(),
            poll_id.clone(),
            poll_src.clone(),
            poll_core.clone(),
        );
        async move {
            ctrl.job_query(&st, &src, &id)
                .await
                .ok()
                .map(|q| {
                    // 截断账(R7 评审 I-2):源端照片相册的单帧帽截断差额
                    // 经 job_query 回带,并入本端卡片「跳过 N 项」(源端
                    // record_skipped 只落源端作业;旧源端无此字段=0 无扰)。
                    if q.skipped > 0 {
                        core.record_skipped(q.skipped);
                    }
                    (q.state, q.error, q.rels)
                })
        }
    };
    download_wait_terminal(
        state,
        core,
        &job,
        DOWNLOAD_SOURCE_POLL,
        DOWNLOAD_SOURCE_DONE_GRACE,
        SOURCE_POLL_FAIL_BOUND,
        &mut poll,
    )
    .await;
}

/// 源端作业「已完成」后本地轮尚未 Ok 落定的宽限窗:源端发完到接收端
/// finalize/EOF 舞步收尾有正常时差(Task 8 起轮 Ok 只记落定事实,done
/// 收口等驱动轮询合流),窗内等轮落定;超窗仍落 = 本地轮已死(收尾错误
/// /取消竞速,再无 ConnectRequest 可救)——按失败收口,杜绝 `wait_job`
/// 无界挂起(评审 Important#2)。**只作用于网络相**(§6.1):轮一旦 Ok
/// 落定、收件箱轮进入发布窗(P4a 的 publishing,每文件独立 30s),本窗
/// 即不再判杀——发布窗由发布门(`PublishPhase`)治理,宽限侵入即假失败。
const DOWNLOAD_SOURCE_DONE_GRACE: Duration = Duration::from_secs(10);

/// download 驱动的终局等待(编排接受后):周期轮询源端作业态合流收口
/// ——failed/cancelled/missing 即时映射本地终态;**done 需双条件**(源端
/// done + 本地轮 Ok 落定,Task 8 起轮成功不再直接落 done,混合后果的
/// failed 终因只在源端,先落 done 会被终态粘滞吞掉映射;**P4a 再增发布
/// 门**——收件箱轮的发布窗 Pending 期间继续等,发布未落定不合成 done,
/// §6.1);源端 done 而轮未落定进宽限窗,超窗 = 本地轮已死(收尾错误/
/// 取消竞速)按失败收口。
/// 查询持续不可达(`fail_bound` 内无一次成功查询)→ 失败收口(对端真下
/// 线不悬挂;单次瞬时失败不烧计数,任一成功查询归零;取消经 waiter 臂/
/// abort 即时胜出)。回带 rels 非空即回填 store(spec §4.1:源端 upload
/// 驱动的预扫全集 → 本端记录的 reinitiate 原料)。收口 done 且 cut → 对
/// 源端 ctrl delete 源路径(回收优先,尽力而为)。
/// `poll` 为源端作业态查询的注入缝,返回 `None` = 查询失败(单次忽略,
/// 持续超 `fail_bound` 失败收口);Some 携 (state, error, rels)。
#[allow(clippy::too_many_arguments)] // 注入缝全参数面(poll_tick/done_grace/fail_bound 皆测试可调)
async fn download_wait_terminal<F, Fut>(
    state: &Arc<DaemonState>,
    core: Arc<JobCore>,
    job: &DownloadJob,
    poll_tick: Duration,
    done_grace: Duration,
    fail_bound: Duration,
    mut poll: F,
) where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<(String, String, Vec<String>)>>,
{
    let mut ticker = tokio::time::interval(poll_tick);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let waiter = state.jobs().wait(&core.id);
    tokio::pin!(waiter);
    let mut done_since: Option<Instant> = None;
    // 查询连续失败计时:首败记时,任一成功查询归零;超界 → 失败收口
    let mut fail_since: Option<Instant> = None;
    loop {
        tokio::select! {
            fin = &mut waiter => {
                // 本地终态:取消(cancel watch + abort)或防御面直接终态。
                // Err = 无此作业(极端竞窗早到)同口径退出。cut 收尾仅 done
                // 执行(轮 Ok 不再于此臂产生 done,done 收口在 tick 臂)。
                if matches!(&fin, Ok(s) if s.state == "done") && job.cut {
                    cut_finalize_remote(state, &job.src_device, &job.paths).await;
                }
                return;
            }
            _ = ticker.tick() => {
                match poll().await {
                    Some((q, err, rels)) => {
                        // 任一成功查询:连续失败计时归零(单次瞬时失败不计)
                        fail_since = None;
                        // rels 回填(spec §4.1):源端回带预扫全集,非空即
                        // 写回 store;空 = 尚未回填,退化可接受面
                        if !rels.is_empty() {
                            core.backfill_rels(&rels);
                        }
                        if q == "failed" {
                            let detail = if err.is_empty() {
                                "源端作业失败".to_string()
                            } else {
                                format!("源端作业失败: {err}")
                            };
                            core.finish("failed", Some(detail));
                            return;
                        }
                        if q == "cancelled" {
                            core.finish("cancelled", None);
                            return;
                        }
                        // missing:源端无此作业(重启/登出拆卸)——永不完成,按失败收口
                        if q == "missing" {
                            core.finish("failed", Some("源端已无此作业(设备可能重启)".into()));
                            return;
                        }
                        if q == "done" {
                            if core.round_ok() {
                                // 发布门(P4a,§6.1 终态合成增「发布已落定」
                                // 条件):收件箱轮 Ok 落定后进入发布窗
                                // (Pending)——宽限**不适用**(只作用于网络
                                // 相),等待协调器落定;NotApplicable(桌面轮/
                                // 无待发布件)与 Settled(true) 放行合成。
                                match core.publish_phase() {
                                    PublishPhase::NotApplicable | PublishPhase::Settled(true) => {
                                        // 源端 done + 本地轮已 Ok 落定(+
                                        // 发布已落定/不适用)→ 收口 done
                                        // (源端发完 = 收端已 finalize 的数据
                                        // 事实);done 且 cut → 删源(先于
                                        // done 落定)
                                        if job.cut {
                                            cut_finalize_remote(state, &job.src_device, &job.paths).await;
                                        }
                                        core.finish("done", None);
                                        return;
                                    }
                                    // Settled(false):协调器已落 failed「保存
                                    // 失败」——终态粘滞下本臂理论不可达,
                                    // 防御退出(waiter 臂早已收口)
                                    PublishPhase::Settled(false) => return,
                                    // 发布窗:继续轮询(宽限不侵入,见上)
                                    PublishPhase::Pending => {}
                                }
                            } else {
                                // 首见记时,宽限内等轮落定;超窗仍未落定 = 本地
                                // 轮已死(收尾错误/取消竞速,再无 ConnectRequest
                                // 可救)——按失败收口,杜绝无界挂起。
                                let since = *done_since.get_or_insert_with(Instant::now);
                                if since.elapsed() >= done_grace {
                                    core.finish(
                                        "failed",
                                        Some(
                                            "源端已完成,但本地接收未在宽限期内收口(本地轮收尾失败或已取消)"
                                                .into(),
                                        ),
                                    );
                                    return;
                                }
                            }
                        }
                        // queued/running:继续等
                    }
                    None => {
                        // 查询失败(打洞中断/对端不可达):单次瞬时忽略;持续超
                        // 界 = 对端真下线,失败收口(永不下线的 running 比显式
                        // 失败更糟,评审 Important)。
                        let since = *fail_since.get_or_insert_with(Instant::now);
                        if since.elapsed() >= fail_bound {
                            core.finish(
                                "failed",
                                Some(format!(
                                    "源端持续不可达(>{}s),已停止等待——可重试",
                                    fail_bound.as_secs()
                                )),
                            );
                            return;
                        }
                    }
                }
            }
        }
    }
}

/// download 的 cut 收尾:本地 done 后对源端 ctrl delete 源路径(force=false,
/// 回收优先;尽力而为——失败仅留痕不翻终态,done 已落定)。
async fn cut_finalize_remote(state: &Arc<DaemonState>, device: &str, paths: &[String]) {
    match state.ctrl().delete(state, device, paths, false).await {
        Ok(r) => {
            if r.failed.is_empty() {
                tracing::info!(deleted = r.deleted, recycled = r.recycled, "download cut 收尾完成(源端回收删除)")
            } else {
                tracing::warn!(?r.failed, "download cut 收尾部分失败(尽力回收)")
            }
        }
        Err(e) => tracing::warn!(e = %e.rpc().1, "download cut 收尾失败(源端路径保留)"),
    }
}

// ---------- 收件箱重发驱动(P4a T2:重发分区与 republish) ----------

/// 收件箱 download 重发驱动载荷(P4a T2,spawn 边界一次性搬移)。
struct InboxRepubJob {
    /// 分区的 staged 集(相位一:暂存 done 未发布件直接重发布;空 = 纯网络
    /// 重发,相位一起步即空转)。
    staged: Vec<crate::inbox_dest::PublishItem>,
    /// 网络相载荷(既有 [`DownloadJob`]:缺失集编排/合流的原参数面)。
    net: DownloadJob,
    /// 缺失集为空 = **纯本地**(相位二不起:免登录/免对端,spec §6.3)。
    republish_only: bool,
}

/// 收件箱 download 重发驱动(P4a T2,spec §6.3):**同一新 job** 同承两相
/// ——
/// - **相位一 republish**:staged 集直接驱动发布协调器(翻可见态
///   publishing/保存中 + 逐文件并发 fs.publish)。**先于网络相**(顺序钉
///   死):发布落定(记录打 published)后,网络相里源端重推的同名件经
///   final_state 记录门 + 0x04 在场查询天然 Skip——staged 件永不进接收
///   集,引擎 Full 截断与 unique_target 改名 "(1)" 均无从触及(评审验收
///   #1/#2 的分区根)。协调器任一件失败已落 failed「保存失败(N 项)」
///   (终态粘滞),驱动即返、网络相不起——失败保留待重试(§4)。
/// - **相位二网络相**:缺失集走既有 download 编排/轮询合流
///   ([`download_network_phase`],与首发驱动同一本体;**起跑前重置相位
///   一的轮落定面 round_ok**——done 合成只认本相的轮落定,陈旧值会把
///   「源端 done 早于轮落定」的常态序窗短路成假 done,缺件的发布协调
///   器随之永不 spawn,评审 Important#1);republish_only 无此相,驱动
///   按发布落定直接合成 done(纯本地无源端面可等)。
///
/// 取消竞速:mark_round_publishing 返回 false(取消先到)不发布即返
/// (暂存保留,重发再走分区);发布途中的取消不中断协调器(收尾翻转对已
/// 终态卡无操作,已发布件照常清理——与既有协调器语义一致)。
async fn inbox_republish_driver(
    state: Arc<DaemonState>,
    core: Arc<JobCore>,
    job: InboxRepubJob,
    pause: Arc<PauseGate>,
) {
    core.begin_running(pause.paused());
    if !job.staged.is_empty() {
        if !core.mark_round_publishing() {
            return; // 取消竞速先到:不开发布窗(暂存保留,重发再走分区)
        }
        publish_coordinator(state.clone(), core.clone(), job.staged).await;
        if !matches!(core.publish_phase(), PublishPhase::Settled(true)) {
            // Settled(false)=协调器已落 failed「保存失败」(粘滞);理论不可
            // 达的其它相位按同口径退出——网络相不得在发布未落定下起跑。
            return;
        }
        // 发布已落定 → 回网络相可见态(保存中→传输中,状态诚实:publishing
        // 只属于真发布窗);暂停面随门(M-6:发布窗内 set_paused 已把可见
        // 态翻 paused,此处不得翻回 running 制造「暂停被吞」)。
        core.begin_running(pause.paused());
    }
    if job.republish_only {
        core.finish("done", None); // 纯本地:无源端面,驱动直接合成终态
        return;
    }
    // 相位切换点(P4a T2 fix,评审 Important#1):相位一的轮落定面
    // (round_ok=true)是 republish 相的事实,不得带入网络相——否则源端
    // done 与 B 侧轮落定(begin_publish 重开窗)之间的常态序窗内,done
    // 合成门被陈旧 round_ok+Settled(true) 短路,缺件的发布协调器因终态
    // 粘滞永不 spawn(见 [`JobCore::reset_round_gate_for_network`])。
    core.reset_round_gate_for_network();
    download_network_phase(&state, core, job.net).await;
}

// ---------- remote_copy 驱动(Task 8:A→B 编排) ----------

/// remote_copy 驱动任务的载荷(spawn 边界一次性搬移)。
struct RemoteCopyJob {
    /// 源设备(orchestrate/cancel_job/job_query/cut 收尾的 ctrl 对端;数据
    /// 从它读出)。
    from: String,
    /// 远端绝对路径(from 设备视角)。
    paths: Vec<String>,
    /// 目标设备(数据直落它,不经操作端)。
    to: String,
    /// 目标目录(to 设备视角,已校验绝对形态)。
    dir: String,
    policy: TransferPolicy,
    /// 成功后对源端 ctrl delete 源路径(回收优先,尽力而为)。
    cut: bool,
    /// 重发编排的旧 rel 集(reinitiate remote_copy,Task 8):orchestrate
    /// 携给 from 端做 partial 预检 + dropped 统一清 to 端残留;空 = 首发。
    old_rels: Vec<String>,
}

/// remote_copy 的源端作业态轮询间隔(brief 钉死 1.5s):本端卡片可见期间
/// 持续探测 from 端作业态,终局即时映射本端终态。池内连接复用,单次请求
/// 毫秒级;1.5s = 终局感知延迟与 ctrl 请求开销的折中。
const REMOTE_COPY_SOURCE_POLL: Duration = Duration::from_millis(1500);

/// remote_copy 驱动:预扫(① from 端逐源 stat——源缺失在编排前快败;②
/// to 端目标目录 list——目录缺失 = 无冲突,截断按顶层可见集比对 + 警示;
/// 命中同名仅留痕,策略以调用方下发表为准)→ orchestrate 发给 **from 设备**
/// (to_device = to;from 起回显 job_id 的 upload 驱动,ConnectRequest 定向
/// to)→ 1.5s 轮询 from 端 job_query 至终态并即时映射本端终态;done 且
/// cut → 对 from 端 ctrl delete 源路径(回收优先,尽力而为)。
async fn remote_copy_driver(state: Arc<DaemonState>, core: Arc<JobCore>, job: RemoteCopyJob, pause: Arc<PauseGate>) {
    core.begin_running(pause.paused());
    let ctrl = state.ctrl();
    // 预扫 ①:from 端逐源 stat(顶层名 + is_dir;已知 V1 限制:冲突策略
    // 顶层粒度,嵌套同名交接收端引擎安全网)。重发编排(old_rels 非空)
    // 容忍顶层已消失项:NOT_FOUND 留痕跳过冲突比对(消失项无从冲突)——
    // 剔除与 missing 计数、dropped 残留清理都是源端 partial 预检的职责
    // (spec §5.1);首发仍保持快败口径。
    let mut src_names: Vec<(String, bool)> = Vec::with_capacity(job.paths.len());
    for p in &job.paths {
        match ctrl.stat(&state, &job.from, p).await {
            Ok(d) => src_names.push((d.name, d.is_dir)),
            Err(CtrlErr::Peer { code, .. }) if code == "NOT_FOUND" && !job.old_rels.is_empty() => {
                tracing::info!(path = %p, "重发预扫:源已消失,交源端 partial 预检剔除");
            }
            Err(e) => {
                let (_, msg) = e.rpc();
                core.finish("failed", Some(format!("源端预扫失败({p}): {msg}")));
                return;
            }
        }
    }
    // 预扫 ②:to 端目标目录 list。目录缺失(NOT_FOUND)= 无冲突——接收端
    // 会按定向目录建出,与 upload 的目录语义一致。收件箱哨兵目标跳过
    // (2026-11-16:字面 "inbox" 在桌面对端非 NOT_FOUND 错误面会误伤;
    // 收件箱落地冲突由接收端 intake/发布流自管——幂等重绑/(1) 改名)
    let (entries, truncated) = if job.dir == mtdss_core::transport::intake::INBOX_SENTINEL {
        (Vec::new(), false)
    } else {
        match ctrl.list(&state, &job.to, &job.dir, true).await {
            Ok(out) => (out.entries, out.truncated),
            Err(CtrlErr::Peer { code, .. }) if code == "NOT_FOUND" => (Vec::new(), false),
            Err(e) => {
                let (_, msg) = e.rpc();
                core.finish("failed", Some(format!("目标目录预扫失败: {msg}")));
                return;
            }
        }
    };
    if truncated {
        tracing::warn!(dir = %job.dir, "目标目录列表截断:预扫按顶层可见集比对(V1 顶层粒度策略边界)");
    }
    let conflicts: Vec<&str> = src_names
        .iter()
        .filter(|(name, _)| entries.iter().any(|e| e.name == *name))
        .map(|(name, _)| name.as_str())
        .collect();
    if !conflicts.is_empty() {
        tracing::info!(?conflicts, "remote_copy 预扫命中目标同名条目(策略以调用方下发表为准)");
    }
    // orchestrate:发给 **from 设备**,to_device = to(A 的 upload 驱动把
    // 数据直传给 B,数据不经本机落地;重发编排携 old_rels,from 端 partial
    // 预检 + dropped 统一清 to 端残留)
    let resp = match ctrl
        .orchestrate(
            &state,
            &job.from,
            &core.id,
            &job.to,
            &job.paths,
            &job.dir,
            &job.policy,
            &job.old_rels,
            // V3-1 §6:任务代表名随编排下发(建卡算好的那一个串)
            &core.meta.name,
            // R6g:meta.bytes_total(download 起卡为 0——上传侧的 src 端
            // stat 合计在此不可得,留 0 待源端真值;若建卡面已知则托底)
            core.meta.bytes_total,
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let (_, msg) = e.rpc();
            core.finish("failed", Some(msg));
            return;
        }
    };
    if !resp.accepted {
        core.finish("failed", Some(format!("源端拒绝编排: {}", resp.detail)));
        return;
    }
    // 源端作业态轮询的注入面(评审 Important#2 同款可测缝):生产 = ctrl
    // job_query,查询失败映射 None(忽略,下轮再试);测试注入合成态。
    // 回带 rels 原样透传(非空回填在 wait_terminal 收口,spec §4.1)。
    let poll_ctrl = ctrl.clone();
    let poll_state = state.clone();
    let poll_id = core.id.clone();
    let poll_from = job.from.clone();
    let mut poll = move || {
        let (ctrl, st, id, from) =
            (poll_ctrl.clone(), poll_state.clone(), poll_id.clone(), poll_from.clone());
        async move {
            ctrl.job_query(&st, &from, &id)
                .await
                .ok()
                .map(|q| (q.state, q.error, q.rels))
        }
    };
    remote_copy_wait_terminal(
        &state,
        core,
        &job,
        REMOTE_COPY_SOURCE_POLL,
        SOURCE_POLL_FAIL_BOUND,
        &mut poll,
    )
    .await;
}

/// remote_copy 的终局等待(from 端编排接受后):周期轮询 from 端作业态并
/// **即时映射**本端终态——done 无宽限窗(与 download 不同:本机无数据面,
/// from 端驱动收口 = to 端已 finalize,不存在收端时差);failed/cancelled/
/// missing 同 download 口径。查询持续不可达(`fail_bound` 内无一次成功查
/// 询)→ 失败收口(对端真下线不悬挂;单次瞬时失败不烧计数,任一成功查询
/// 归零;取消经 waiter 臂/abort 即时胜出)。回带 rels 非空即回填 store
/// (同 download,spec §4.1)。done 且 cut → 对 from 端 ctrl delete 源
/// 路径(回收优先,尽力而为;删源先于 done 落定)。本地 cancel 落定即出
/// (waiter 臂,防御性:registry.cancel 同时在 abort 本任务,双臂竞速
/// 无害——终态粘滞)。
/// `poll` 为源端作业态查询的注入缝(评审 Important#2 同款),返回 None =
/// 查询失败(单次忽略,持续超 `fail_bound` 失败收口);Some 携
/// (state, error, rels)。
async fn remote_copy_wait_terminal<F, Fut>(
    state: &Arc<DaemonState>,
    core: Arc<JobCore>,
    job: &RemoteCopyJob,
    poll_tick: Duration,
    fail_bound: Duration,
    mut poll: F,
) where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<(String, String, Vec<String>)>>,
{
    let mut ticker = tokio::time::interval(poll_tick);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let waiter = state.jobs().wait(&core.id);
    tokio::pin!(waiter);
    // 查询连续失败计时:首败记时,任一成功查询归零;超界 → 失败收口
    // (与 download_wait_terminal 同一兜底语义,评审 Important)
    let mut fail_since: Option<Instant> = None;
    loop {
        tokio::select! {
            // 本地终态先行(cancel 竞速;终态粘滞使双臂无害)
            _ = &mut waiter => return,
            _ = ticker.tick() => {
                match poll().await {
                    Some((q, err, rels)) => {
                        // 任一成功查询:连续失败计时归零(单次瞬时失败不计)
                        fail_since = None;
                        // rels 回填(spec §4.1):from 端回带预扫全集,非空
                        // 即写回 store;空 = 尚未回填,退化可接受面
                        if !rels.is_empty() {
                            core.backfill_rels(&rels);
                        }
                        if q == "done" {
                            if job.cut {
                                cut_finalize_remote(state, &job.from, &job.paths).await;
                            }
                            core.finish("done", None);
                            return;
                        }
                        if q == "failed" {
                            let detail = if err.is_empty() {
                                "源端作业失败".to_string()
                            } else {
                                format!("源端作业失败: {err}")
                            };
                            core.finish("failed", Some(detail));
                            return;
                        }
                        if q == "cancelled" {
                            core.finish("cancelled", None);
                            return;
                        }
                        // missing:from 端无此作业(重启/登出拆卸)——永不完成,按失败收口
                        if q == "missing" {
                            core.finish("failed", Some("源端已无此作业(设备可能重启)".into()));
                            return;
                        }
                        // queued/running:继续等
                    }
                    None => {
                        // 查询失败(打洞中断/对端不可达):单次瞬时忽略;持续超
                        // 界 = 对端真下线,失败收口(永不下线的 running 比显式
                        // 失败更糟,评审 Important)。
                        let since = *fail_since.get_or_insert_with(Instant::now);
                        if since.elapsed() >= fail_bound {
                            core.finish(
                                "failed",
                                Some(format!(
                                    "源端持续不可达(>{}s),已停止等待——可重试",
                                    fail_bound.as_secs()
                                )),
                            );
                            return;
                        }
                    }
                }
            }
        }
    }
}

// ---------- local_copy 驱动(Task 7) ----------

/// local_copy 驱动任务的载荷(spawn 边界一次性搬移)。
struct LocalCopyJob {
    /// 本机源路径(顶层)。
    paths: Vec<PathBuf>,
    /// 本机目标目录(已校验存在且为目录)。
    dir: String,
    /// true = 移动快路(逐顶层条目 rename);false = fs::copy_paths 复制。
    cut: bool,
    /// 冲突策略(M4b 移交债①):skip 命中整项跳过(计入 skipped),与
    /// 传输面同口径。
    policy: TransferPolicy,
}

/// local_copy 驱动:spawn_blocking 跑 core fs 策略版(整树复制/回收删除级
/// 阻塞调用直跑会占死异步 worker,与 ctrl 面同一收口纪律);起步先过暂停
/// 门(门上等恢复,cancel 由注册表 abort 本任务兜底——阻塞中的 fs 操作不可
/// 中断,abort 落在 await 点,复制线程自然跑完被弃)。cut=false →
/// `copy_paths_with`,true → `move_entries_with`;终局:outcome.failed 非
/// 空 → failed 携带失败表明细(沿现形态),空 → mark_all_done 补齐计数面
/// 再 done;skip 命中数终局前回填(`record_skipped`,终态帧与快照自带)。
async fn local_copy_driver(core: Arc<JobCore>, job: LocalCopyJob, pause: Arc<PauseGate>) {
    core.begin_running(pause.paused());
    if pause.paused() {
        pause.wait().await;
    }
    let paths = job.paths.clone();
    let dir = job.dir.clone();
    let cut = job.cut;
    let policy = job.policy.clone();
    // 统一结果面 (成功计数, 逐条失败表, skip 命中数):copy/move 两路同形,
    // 终局判定不分支(copy 沿 legacy「任一条失败整批 Err」,失败表恒空——
    // 失败经 Ok(Err) 臂;move 逐对失败表不弃批,失败经 failed 表臂)。
    let outcome = tokio::task::spawn_blocking(move || -> Result<(usize, Vec<mtdss_core::fs::PathOpFailure>, u64), mtdss_core::fs::FsError> {
        if cut {
            // 移动快路:逐顶层条目 rename 入目标目录(文件覆盖既有文件、
            // 目录撞既有名逐对失败,与 rename 原生语义一致;跨卷回退暂存
            // 复制 + 源永久删除,fs 层透明处理)。skip 命中整对跳过,
            // overwrite 命中 rename 直通(判定键 = 目标 to 串,fs 层口径)。
            let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(paths.len());
            for p in &paths {
                let Some(name) = p.file_name() else {
                    return Err(mtdss_core::fs::FsError::InvalidPath(format!(
                        "移动输入无文件名(卷根等): {}",
                        p.display()
                    )));
                };
                let to = std::path::Path::new(&dir).join(name);
                pairs.push((p.clone(), to));
            }
            let out = mtdss_core::fs::move_entries_with(&pairs, &policy)?;
            Ok((out.moved.len(), out.failed, out.skipped.len() as u64))
        } else {
            // 复制:skip 命中整项跳过不落盘,overwrite 命中清文件型占用后
            // 原位落位(判定键 = 目标目录拼名,fs 层口径);未命中沿 legacy
            // 自动改名。
            let out = mtdss_core::fs::copy_paths_with(
                &paths,
                std::path::Path::new(&dir),
                &policy,
            )?;
            Ok((out.copied.len(), out.failed, out.skipped.len() as u64))
        }
    })
    .await;
    match outcome {
        Ok(Ok((n, failed, skipped))) => {
            core.record_skipped(skipped);
            if failed.is_empty() {
                core.mark_all_done();
                core.finish("done", None);
            } else {
                let detail: Vec<String> = failed
                    .iter()
                    .map(|f| format!("{}({}: {})", f.path, f.code, f.message))
                    .collect();
                core.finish(
                    "failed",
                    Some(format!("移动 {n} 项成功,{} 项失败: {}", failed.len(), detail.join("; "))),
                );
            }
        }
        Ok(Err(e)) => core.finish("failed", Some(e.to_string())),
        Err(e) => core.finish("failed", Some(format!("本地复制任务收尾失败: {e}"))),
    }
}

// ---------- 单元测试(评审 Critical#1 / Important#2 回归) ----------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Session;

    /// 换装 std panic hook 的测试共用此串行化锁:hook 是进程全局,并行
    /// 测试线程交错 take/set 会互相踩(把别人的 hook 当 prev 恢复)。
    /// 守卫在 take_hook 前取,保持到末次 set_hook 恢复之后。
    static PANIC_HOOK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 测试态:独立临时 home + 已登录会话(device_id 即参数;home 生命周期
    /// 到函数尾即弃,后续仅用内存面)。
    fn test_state(device_id: &str) -> Arc<DaemonState> {
        let home = tempfile::tempdir().unwrap();
        test_state_at(device_id, home.path())
    }

    /// test_state 的指定 home 变体(重启播种等跨会话用例:调用方持有
    /// TempDir 以在两次「会话」装配之间保住磁盘事实)。
    fn test_state_at(device_id: &str, home: &std::path::Path) -> Arc<DaemonState> {
        let (events, _) = tokio::sync::broadcast::channel(16);
        // 更新服务(Task 11):缺省失败安全配置(.invalid/无钥)——jobs
        // 测试不触更新面,占位即可;非 Windows 为单元占位。
        #[cfg(windows)]
        let update = std::sync::Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        #[cfg(not(windows))]
        let update = ();
        let state = DaemonState::load(
            home,
            home.join("inbox"),
            None,
            crate::inbox_dest::staging_dir(home),
            // 测试台默认无发布面(桌面;哨兵回退语义)
            false,
            // 测试态无照片桥(R7;照片臂整体不进,行为不变)
            false,
            Default::default(),
            Default::default(),
            crate::ctrl::ctrl_default_tuning(),
            events,
            update,
        )
        .unwrap();
        state
            .login(Session {
                server: "http://test".into(),
                jwt: "jwt".into(),
                refresh: "refresh".into(),
                device_id: device_id.into(),
                ca: None,
            })
            .unwrap();
        Arc::new(state)
    }

    /// 平台中立的绝对形态测试目录。
    fn abs_dir() -> String {
        if cfg!(windows) { "C:\\dst".into() } else { "/dst".into() }
    }

    /// 预置一个真实文件(start_upload/accept_orchestration 的预扫要求)。
    fn make_file() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.bin");
        std::fs::write(&f, b"data").unwrap();
        (dir, f)
    }

    /// 模块内直构 download 作业卡(测试注入:绕过 start_download 的驱动
    /// spawn 与离线编排),经 insert_job 注册进注册表供 `wait` 长轮询。
    /// store 挂 `state.tasks()`:download 是持久化 kind,翻转/进度同步
    /// 镜像进测试 home 的 store(建卡 upsert 属 start_download,不在本
    /// 装配件——store 起初无记录,首写走 store_sync 的最小卡路径)。
    fn make_download_card(state: &Arc<DaemonState>, seq: u64) -> (Arc<JobCore>, String) {
        let id = format!("{}:{}", state.self_device_id().unwrap(), seq);
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: "x".into(),
            src: "srcB:/x".into(),
            dst: "/dst".into(),
            src_job: String::new(),
        };
        let core = Arc::new(JobCore::new(
            id.clone(),
            "download",
            meta,
            state.events(),
            state.jobs().count.clone(),
            Some(state.tasks()),
        ));
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        state.jobs().insert_job(
            id.clone(),
            JobHandle {
                core: core.clone(),
                pause: PauseGate::new(),
                cancel_tx,
                task: Mutex::new(None),
                round: Mutex::new(None),
            },
        );
        (core, id)
    }

    /// make_download_card 的终态变体(终态装配件:active_count 计数面等
    /// 需要「入场即终态」的用例):先落终态再插入。
    fn make_terminal_card(state: &Arc<DaemonState>, seq: u64) -> String {
        let id = format!("{}:{}", state.self_device_id().unwrap(), seq);
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: "x".into(),
            src: "srcB:/x".into(),
            dst: "/dst".into(),
            src_job: String::new(),
        };
        let core = Arc::new(JobCore::new(
            id.clone(),
            "download",
            meta,
            state.events(),
            state.jobs().count.clone(),
            Some(state.tasks()),
        ));
        core.finish("done", None);
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        state.jobs().insert_job(
            id.clone(),
            JobHandle {
                core,
                pause: PauseGate::new(),
                cancel_tx,
                task: Mutex::new(None),
                round: Mutex::new(None),
            },
        );
        id
    }

    fn download_job() -> DownloadJob {
        DownloadJob {
            src_device: "srcB".into(),
            paths: vec!["/x".into()],
            dir: "/dst".into(),
            policy: TransferPolicy::default(),
            cut: false,
            old_rels: Vec::new(),
        }
    }

    /// 托盘计数 watch(Task 13):建队 +1、终态 -1;非终态翻转不计数,
    /// 终态粘滞(迟到翻帧)不重复扣。
    #[tokio::test]
    async fn jobs_count_watch_tracks_active() {
        let state = test_state("opA");
        let rx = state.jobs().count_rx();
        assert_eq!(*rx.borrow(), 0, "空注册表计数为 0");
        let (core, _id) = make_download_card(&state, 1);
        assert_eq!(*rx.borrow(), 1, "建队 +1");
        core.transition("running", None);
        assert_eq!(*rx.borrow(), 1, "非终态翻转不计数");
        core.transition("done", None);
        assert_eq!(*rx.borrow(), 0, "终态落定 -1");
        core.transition("failed", Some("迟到错误".into()));
        assert_eq!(*rx.borrow(), 0, "终态粘滞:迟到翻帧不重复扣");
    }

    /// M4b Task 10(D12):`active_count` = 非终态作业数——paused 计入
    /// (无独立 stalled 态,stalled 即 running),终态不计。更新器空闲门
    /// (Task 11)的数据源语义在此钉死。
    #[tokio::test]
    async fn active_count_includes_paused_excludes_terminal() {
        let state = test_state("opA");
        assert_eq!(state.jobs().active_count(), 0, "空注册表计数为 0");
        let (core1, id1) = make_download_card(&state, 1);
        let (_core2, id2) = make_download_card(&state, 2);
        let _terminal = make_terminal_card(&state, 3); // 终态入场:+1 后即 -1
        assert_eq!(state.jobs().active_count(), 2, "两张活跃卡;终态卡不计");
        assert!(state.jobs().set_paused(&id1, true), "running 卡可暂停");
        assert_eq!(core1.snap().state, "paused");
        assert_eq!(
            state.jobs().active_count(),
            2,
            "paused 非终态,必须计入活跃(D12)"
        );
        assert!(state.jobs().cancel(&id2), "取消成功");
        assert_eq!(
            state.jobs().active_count(),
            1,
            "取消终态落定 -1,只剩 paused 一张"
        );
    }

    /// 哨兵放行双臂(field r48 #2 根修锚):移动端家族臂收字面哨兵,
    /// 路径形/大小写异不收;桌面臂哨兵亦拒(防串台守卫,契约 golden
    /// transfer.start.download-inbox 钉死桌面形态)。iOS 对齐(2026-11-26)
    /// 前移动端臂仅 android——快捷目录/混合页远端下载在 iOS 恒
    /// 「dir 非法(须为绝对路径,Task 1 口径): inbox」。
    #[test]
    fn inbox_sentinel_dir_ok_covers_mobile_and_desktop_arms() {
        assert!(inbox_sentinel_dir_ok(true, "inbox"), "移动端臂:字面哨兵放行");
        assert!(
            !inbox_sentinel_dir_ok(true, "/inbox"),
            "移动端臂:路径形不放行(须字面哨兵)"
        );
        assert!(
            !inbox_sentinel_dir_ok(true, "Inbox"),
            "移动端臂:大小写敏感"
        );
        assert!(
            !inbox_sentinel_dir_ok(true, "C:\\inbox"),
            "移动端臂:绝对路径不走哨兵口(合法但非哨兵)"
        );
        assert!(
            !inbox_sentinel_dir_ok(false, "inbox"),
            "桌面臂:哨兵拒(防串台守卫)"
        );
    }

    /// 终审 I-1(发布超时尺寸感知)基线纯函数钉面:小文件恒 30s 基值
    /// (不缩水),每 10MB +1s,大 size 超时下界必超 30s 基值(多 GB 拷贝
    /// 不再被固定墙钟掐成永久「保存失败」环)。MIX 3 级 ~100-200MB/s 吞吐
    /// 的 ≥10 倍余量依据见 [`publish_timeout_for_size`]。
    #[test]
    fn publish_timeout_for_size_scales_and_keeps_base_floor() {
        assert_eq!(
            publish_timeout_for_size(0),
            PUBLISH_TIMEOUT,
            "零字节小文件走 30s 基值"
        );
        assert_eq!(
            publish_timeout_for_size(PUBLISH_TIMEOUT_PER_10MB - 1),
            PUBLISH_TIMEOUT,
            "不足 10MB 不加算"
        );
        assert_eq!(
            publish_timeout_for_size(PUBLISH_TIMEOUT_PER_10MB),
            PUBLISH_TIMEOUT + Duration::from_secs(1),
            "每 10MB 恰 +1s"
        );
        assert_eq!(
            publish_timeout_for_size(1024 * 1024 * 1024),
            PUBLISH_TIMEOUT + Duration::from_secs(102),
            "1GB ≈ +100s(+102s 精确值)"
        );
        let four_gb = publish_timeout_for_size(4 * 1024 * 1024 * 1024);
        assert_eq!(
            four_gb,
            PUBLISH_TIMEOUT + Duration::from_secs(409),
            "4GB ≈ +400s ≈ 430s(+409s 精确值)"
        );
        assert!(
            four_gb > PUBLISH_TIMEOUT,
            "大 size 超时下界必超 30s 基值(I-1 死环根除): {four_gb:?}"
        );
    }

    /// 构造一个未绑定轮的 RoundHandle(cancel watch + 新暂停门;进度回调
    /// 空实现)——bind 面单测的装配件。
    fn loose_round() -> (RoundHandle, watch::Receiver<bool>, Arc<PauseGate>) {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let gate = PauseGate::new(); // 生来即 Arc(跨任务共享门)
        let progress: Arc<dyn Fn(&RecvProgress<'_>) + Send + Sync> = Arc::new(|_| {});
        (
            RoundHandle {
                cancel: cancel_tx,
                pause: gate.clone(),
                progress,
            },
            cancel_rx,
            gate,
        )
    }

    /// 终审修复 Important#1(暂停面):暂停落在轮装配/绑定**之前**
    /// (orchestrate/打洞/重试间隙的等价物——作业级门无消费方)时,
    /// bind_incoming 必须把作业级暂停门现值种子进轮门;未暂停作业绑定
    /// 不得引入暂停。
    #[tokio::test]
    async fn bind_incoming_seeds_job_pause_into_round_gate() {
        let state = test_state("opA");
        // 暂停先于绑定
        let (core, id) = make_download_card(&state, 1);
        core.begin_running(false);
        assert!(state.jobs().set_paused(&id, true), "running 卡可暂停");
        assert_eq!(core.snap().state, "paused");
        let (handle, _cancel_rx, round_gate) = loose_round();
        assert_eq!(state.jobs().bind_incoming(&id, handle), BindOutcome::Bound);
        assert!(round_gate.paused(), "绑定时必须把作业级暂停态抄进轮门(否则新轮全新门 = 暂停静默丢失)");
        // 对照:未暂停作业绑定不引入暂停
        let (core2, id2) = make_download_card(&state, 2);
        core2.begin_running(false);
        let (handle2, _cancel_rx2, round_gate2) = loose_round();
        assert_eq!(state.jobs().bind_incoming(&id2, handle2), BindOutcome::Bound);
        assert!(!round_gate2.paused(), "未暂停作业绑定不得引入暂停");
    }

    /// 终审修复 Important#1(终态面):已取消作业的迟到绑定必须拒绝
    /// (RefusedTerminal)并驱动该轮取消 watch——取消后仍在途的
    /// ConnectRequest 不得把已取消下载的数据带落地。
    #[tokio::test]
    async fn bind_incoming_refuses_terminal_and_drives_round_cancel() {
        let state = test_state("opA");
        let (core, id) = make_download_card(&state, 3);
        core.begin_running(false);
        assert!(state.jobs().cancel(&id), "取消成功");
        assert_eq!(core.snap().state, "cancelled");
        // ConnectRequest 在取消前已发出,此刻才到 bind
        let (handle, mut cancel_rx, _gate) = loose_round();
        assert_eq!(
            state.jobs().bind_incoming(&id, handle),
            BindOutcome::RefusedTerminal,
            "终态作业不得绑定"
        );
        assert!(*cancel_rx.borrow_and_update(), "拒绝绑定时必须驱动轮取消 watch(轮死亡,数据不落地)");
        // 未命中的 id 仍是 Miss(降级匿名卡语义不变)
        let (handle2, _cancel_rx2, _gate2) = loose_round();
        assert_eq!(
            state.jobs().bind_incoming(&format!("{}:99", state.self_device_id().unwrap()), handle2),
            BindOutcome::Miss
        );
    }

    /// v2-P3 T6(bind_connect 首绑口径,upload 重试轮撞号修复):ConnectRequest
    /// 的 job_id 对 upload 传输是发送端自身裸数字 id,与本端匿名卡的裸数字
    /// 自增面撞号——首绑(bind_connect)遇 **incoming 卡(不论终态)一律
    /// Miss**(新传输走新匿名卡,重试轮不再被已终态匿名卡整体拒收);
    /// download 卡语义不变(终态 RefusedTerminal + 驱动轮取消)。同 id 的
    /// 自卡二绑(bind_incoming)不受影响(仍可绑)。
    #[tokio::test]
    async fn bind_connect_misses_incoming_but_keeps_download_semantics() {
        let state = test_state("opA");
        // 撞号构形:匿名卡铸 id "1"(与发送端 upload 作业 id 同号),轮失败
        // 落终态——重试轮的 ConnectRequest(job_id="1")到达
        let incoming_id = state
            .jobs()
            .register_incoming(&state, "srcB", std::path::Path::new("/dst"), "", "");
        assert_eq!(incoming_id, "1", "空注册表首张匿名卡 = 裸数字 1(撞号构形)");
        state.jobs().cancel(&incoming_id); // 匿名卡无驱动,取消即落终态
        assert_eq!(
            state.jobs().bind_connect(&incoming_id, loose_round().0),
            BindOutcome::Miss,
            "终态匿名卡撞号必须 Miss(走新匿名卡),不得 RefusedTerminal"
        );
        // 活跃匿名卡撞号同样 Miss(不得把新传输的轮接进旧卡)
        let live_id = state
            .jobs()
            .register_incoming(&state, "srcB", std::path::Path::new("/dst"), "", "");
        assert_eq!(
            state.jobs().bind_connect(&live_id, loose_round().0),
            BindOutcome::Miss,
            "活跃匿名卡撞号必须 Miss(新传输 = 新卡)"
        );
        // 自卡二绑不受影响:同 id 经 bind_incoming 照常占槽
        assert_eq!(
            state.jobs().bind_incoming(&live_id, loose_round().0),
            BindOutcome::Bound,
            "匿名卡的自卡接线(bind_incoming)语义不变"
        );

        // download 卡语义不变:活跃 Bound、终态 RefusedTerminal 并驱动轮取消
        let (core, dl_id) = make_download_card(&state, 1);
        core.begin_running(false);
        assert_eq!(
            state.jobs().bind_connect(&dl_id, loose_round().0),
            BindOutcome::Bound,
            "活跃 download 卡照常绑定"
        );
        assert!(state.jobs().cancel(&dl_id));
        let (handle, mut cancel_rx, _gate) = loose_round();
        assert_eq!(
            state.jobs().bind_connect(&dl_id, handle),
            BindOutcome::RefusedTerminal,
            "终态 download 卡拒收语义不变"
        );
        assert!(*cancel_rx.borrow_and_update(), "拒收时驱动轮取消 watch");
    }

    /// 评审 Critical#1:download id 必须带操作端命名空间(`<dev>:<seq>`),
    /// 且同操作端连续 mint 序号单调。
    #[tokio::test]
    async fn download_id_is_operator_namespaced() {
        let state = test_state("opA");
        let dir = abs_dir();
        let id1 = state
            .jobs()
            .start_download(&state, "srcB", vec!["/x".into()], &dir, TransferPolicy::default(), false, &[])
            .unwrap();
        let id2 = state
            .jobs()
            .start_download(&state, "srcB", vec!["/x".into()], &dir, TransferPolicy::default(), false, &[])
            .unwrap();
        assert_eq!(id1, "opA:1", "download id 必须是 `<操作端>:<序号>`: {id1}");
        assert_eq!(id2, "opA:2", "同操作端序号必须单调: {id2}");
    }

    /// 评审 Critical#1:源端接受回显后,自身自增面不得撞回显键、不得覆盖
    /// 回显条目(驱动 JoinHandle 丢失即作业孤儿化)。
    #[tokio::test]
    async fn accept_echo_then_self_mint_no_clobber() {
        let op = test_state("opA");
        let src = test_state("srcB");
        let dir = abs_dir();
        let (_keep, f) = make_file();
        let f_str = f.to_string_lossy().into_owned();

        let id = op
            .jobs()
            .start_download(&op, "srcB", vec!["/x".into()], &dir, TransferPolicy::default(), false, &[])
            .unwrap();
        assert_eq!(id, "opA:1");

        src.jobs()
            .accept_orchestration(&src, &id, "opA", std::slice::from_ref(&f_str), &dir, TransferPolicy::default(), &[], "")
            .await
            .unwrap();
        let minted = src
            .jobs()
            .start_upload(&src, vec![f.clone()], "peer", &dir, TransferPolicy::default(), false)
            .await
            .unwrap();

        let snaps = src.jobs().snapshot();
        let ids: Vec<&str> = snaps.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), 2, "回显条目不得被自增条目覆盖: {ids:?}");
        assert!(ids.contains(&id.as_str()), "回显条目必须在场: {ids:?}");
        assert!(ids.contains(&minted.as_str()), "自增条目必须在场: {ids:?}");
        let echo = snaps.iter().find(|s| s.id == id).unwrap();
        assert_eq!(echo.kind, "upload", "回显条目面必须完好");
    }

    /// 评审 Critical#1:两台操作端同序号并发下载,源端必须都接受且互不
    /// 污染(命名空间隔离)。
    #[tokio::test]
    async fn accept_two_operators_same_counter() {
        let src = test_state("srcB");
        let dir = abs_dir();
        let (_keep, f) = make_file();
        let f_str = f.to_string_lossy().into_owned();

        src.jobs()
            .accept_orchestration(&src, "opA:1", "opA", std::slice::from_ref(&f_str), &dir, TransferPolicy::default(), &[], "")
            .await
            .unwrap();
        src.jobs()
            .accept_orchestration(&src, "opC:1", "opC", &[f_str], &dir, TransferPolicy::default(), &[], "")
            .await
            .unwrap();

        let snaps = src.jobs().snapshot();
        let ids: Vec<&str> = snaps.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"opA:1"), "操作端 A 的作业必须在场: {ids:?}");
        assert!(ids.contains(&"opC:1"), "操作端 C 的作业必须在场: {ids:?}");
        assert_eq!(ids.len(), 2, "同序号不同操作端不得互斥/覆盖: {ids:?}");
    }

    // ---------- 任务代表名(V3-1 §6:两端同源) ----------

    /// 代表名规则(纯函数)三形态钉死:单文件=本名;单目录=顶层目录名
    /// (尾随分隔符剥净);多项=「首项名 等 N 项」(N=输入条目数,≥2 起
    /// 才带后缀)。本地(反斜杠)/远端(正斜杠)/bridge rel 三型路径同权。
    #[test]
    fn representative_name_rule_shapes() {
        // 单文件:本名(本地 Windows 形)
        assert_eq!(representative_name("C:\\src\\报告.pdf", 1), "报告.pdf");
        // 单文件:远端 Unix 形同权
        assert_eq!(representative_name("/远端/报告.pdf", 1), "报告.pdf");
        // 单目录:顶层目录名
        assert_eq!(representative_name("C:\\src\\项目备份", 1), "项目备份");
        assert_eq!(representative_name("/远端/项目备份", 1), "项目备份");
        // 单目录带尾随分隔符:剥净后仍取顶层名
        assert_eq!(representative_name("C:\\src\\项目备份\\", 1), "项目备份");
        assert_eq!(representative_name("/远端/项目备份/", 1), "项目备份");
        // 多项:「首项名 等 N 项」(2 项起)
        assert_eq!(representative_name("C:\\a\\报告.pdf", 2), "报告.pdf 等 2 项");
        assert_eq!(representative_name("/远端/报告.pdf", 3), "报告.pdf 等 3 项");
        assert_eq!(representative_name("/远端/报告.pdf", 10), "报告.pdf 等 10 项");
        // bridge rel(正斜杠相对形态)同规则
        assert_eq!(representative_name("相册/IMG_0001.jpg", 1), "IMG_0001.jpg");
        assert_eq!(representative_name("IMG_0001.jpg", 2), "IMG_0001.jpg 等 2 项");
    }

    /// 建卡名走同一规则:单文件 / 单目录 / 多项 upload 的 TaskRec.name 与
    /// live 卡名都是代表名(「PC 接收乱名」的发起端半边收敛)。
    #[tokio::test]
    async fn upload_job_names_follow_representative_rule() {
        let state = test_state("opA");
        let dir = abs_dir();
        let src = tempfile::tempdir().unwrap();

        // 单文件
        let f = src.path().join("报告.pdf");
        std::fs::write(&f, b"data").unwrap();
        let id = state
            .jobs()
            .start_upload(&state, vec![f], "peer", &dir, TransferPolicy::default(), false)
            .await
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "报告.pdf", "单文件名=本名: {}", snap.name);

        // 单目录(含内容;§15.3 起纯空目录也照常建卡,见下一测试)
        let d = src.path().join("项目备份");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.bin"), b"x").unwrap();
        let id = state
            .jobs()
            .start_upload(&state, vec![d], "peer", &dir, TransferPolicy::default(), false)
            .await
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "项目备份", "单目录名=顶层名: {}", snap.name);

        // 多项:「首项名 等 3 项」
        let mut files = vec![src.path().join("报告.pdf")];
        for name in ["数据.bin", "笔记.md"] {
            let p = src.path().join(name);
            std::fs::write(&p, b"y").unwrap();
            files.push(p);
        }
        let id = state
            .jobs()
            .start_upload(&state, files, "peer", &dir, TransferPolicy::default(), false)
            .await
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "报告.pdf 等 3 项", "多项名=首项 等 N 项: {}", snap.name);
    }

    /// 纯空目录 upload(§15.3,返工波 4 X6):建卡不再「无可传内容」拒
    /// (旧码 files_total==0 即拒)——零文件作业照常发起,目录行进 rels 全集。
    #[tokio::test]
    async fn start_upload_empty_dir_only_builds_card() {
        let home = tempfile::tempdir().unwrap();
        let state = test_state_at("opA", home.path());
        let dir = abs_dir();
        let src = tempfile::tempdir().unwrap();
        let empty = src.path().join("空目录");
        std::fs::create_dir_all(&empty).unwrap();

        let id = state
            .jobs()
            .start_upload(
                &state,
                vec![empty],
                "peer",
                &dir,
                TransferPolicy::default(),
                false,
            )
            .await
            .expect("纯空目录 upload 必须照常建卡(§15.3)");
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.files_total, 0, "零文件(目录行不计文件数)");
        assert_eq!(snap.bytes_total, 0);
        assert_eq!(snap.name, "空目录", "代表名 = 目录名");
        // 目录行进 rels 全集(持久记录面;清理/重发 diff 的原料)。rels 面
        // 沿 ops 预扫口径(无尾 '/',is_dir 标记区分)——尾 '/' 只是清单面
        // 的目录行形态,UI/策略/清理三面零感知
        let rec = state.tasks().get(&id).expect("建卡记录在场");
        assert_eq!(rec.rels, vec!["空目录".to_string()], "目录项进 rels 全集");
    }

    /// bridge 形态(条目 rel 表)同规则:单条目=rel 末段,多条目=「首项
    /// 末段 等 N 项」。
    #[tokio::test]
    async fn bridge_job_names_follow_representative_rule() {
        let state = test_state("opA");
        let dir = abs_dir();
        let items = vec![
            BridgeItem {
                r#ref: "ref-1".into(),
                rel: "相册/IMG_0001.jpg".into(),
                size: 4,
                mtime: 0,
            },
            BridgeItem {
                r#ref: "ref-2".into(),
                rel: "相册/IMG_0002.jpg".into(),
                size: 4,
                mtime: 0,
            },
        ];
        let id = state
            .jobs()
            .start_upload_bridge(&state, items, "peer", &dir, TransferPolicy::default(), false)
            .await
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "IMG_0001.jpg 等 2 项", "bridge 多条目名: {}", snap.name);

        // 单条目:rel 末段本名(多项形态已钉;单条目同规则不叠后缀)
        let solo = vec![BridgeItem {
            r#ref: "ref-solo".into(),
            rel: "相册/IMG_0000.jpg".into(),
            size: 4,
            mtime: 0,
        }];
        let id = state
            .jobs()
            .start_upload_bridge(&state, solo, "peer", &dir, TransferPolicy::default(), false)
            .await
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "IMG_0000.jpg", "bridge 单条目名=末段本名: {}", snap.name);
    }

    /// download 建卡名走同一代表名规则(数据在远端,无预扫面——名取发起
    /// paths 表):单文件=末段本名(远端 Unix 形同权)/单目录=顶层名/
    /// 多项=「首项 等 N 项」。单文件形态另见 card_creation_persists_full_
    /// record(rec2.name)。
    #[tokio::test]
    async fn download_job_names_follow_representative_rule() {
        let state = test_state("opA");
        let dir = abs_dir();

        // 单目录(远端 Unix 形):顶层目录名
        let id = state
            .jobs()
            .start_download(
                &state,
                "srcB",
                vec!["/data/项目备份".into()],
                &dir,
                TransferPolicy::default(),
                false,
                &[],
            )
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "项目备份", "单目录名=顶层名: {}", snap.name);

        // 多项:「首项名 等 N 项」
        let id = state
            .jobs()
            .start_download(
                &state,
                "srcB",
                vec![
                    "/data/报告.pdf".into(),
                    "/data/数据.bin".into(),
                    "/data/笔记.md".into(),
                ],
                &dir,
                TransferPolicy::default(),
                false,
                &[],
            )
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "报告.pdf 等 3 项", "多项名=首项 等 N 项: {}", snap.name);
    }

    /// remote_copy 建卡名走同一代表名规则(A→B 编排,操作端卡名取发起
    /// paths 表):单文件=末段本名/单目录=顶层名/多项=「首项 等 N 项」。
    #[tokio::test]
    async fn remote_copy_job_names_follow_representative_rule() {
        let state = test_state("opX");
        let dir = abs_dir();

        // 单文件(远端 Unix 形):末段本名
        let id = state
            .jobs()
            .start_remote_copy(
                &state,
                "srcA",
                vec!["/data/报告.pdf".into()],
                "devB",
                &dir,
                TransferPolicy::default(),
                false,
                &[],
            )
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "报告.pdf", "单文件名=本名: {}", snap.name);

        // 单目录:顶层目录名
        let id = state
            .jobs()
            .start_remote_copy(
                &state,
                "srcA",
                vec!["/data/项目备份".into()],
                "devB",
                &dir,
                TransferPolicy::default(),
                false,
                &[],
            )
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "项目备份", "单目录名=顶层名: {}", snap.name);

        // 多项:「首项名 等 N 项」
        let id = state
            .jobs()
            .start_remote_copy(
                &state,
                "srcA",
                vec![
                    "/data/报告.pdf".into(),
                    "/data/数据.bin".into(),
                    "/data/笔记.md".into(),
                ],
                "devB",
                &dir,
                TransferPolicy::default(),
                false,
                &[],
            )
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "报告.pdf 等 3 项", "多项名=首项 等 N 项: {}", snap.name);
    }

    /// local_copy 建卡名走同一代表名规则(本机复制):单文件=本名/单目录=
    /// 顶层名/多项=「首项 等 N 项」。
    #[tokio::test]
    async fn local_copy_job_names_follow_representative_rule() {
        let state = test_state("opA");
        let dst = tempfile::tempdir().unwrap();
        let dst_dir = dst.path().to_string_lossy().into_owned();
        let src = tempfile::tempdir().unwrap();

        // 单文件:本名
        let f = src.path().join("报告.pdf");
        std::fs::write(&f, b"data").unwrap();
        let id = state
            .jobs()
            .start_local_copy(&state, vec![f], &dst_dir, false, TransferPolicy::default())
            .await
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "报告.pdf", "单文件名=本名: {}", snap.name);

        // 单目录:顶层目录名
        let d = src.path().join("项目备份");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.bin"), b"x").unwrap();
        let id = state
            .jobs()
            .start_local_copy(&state, vec![d], &dst_dir, false, TransferPolicy::default())
            .await
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "项目备份", "单目录名=顶层名: {}", snap.name);

        // 多项:「首项名 等 N 项」
        let mut files = vec![src.path().join("报告.pdf")];
        for name in ["数据.bin", "笔记.md"] {
            let p = src.path().join(name);
            std::fs::write(&p, b"y").unwrap();
            files.push(p);
        }
        let id = state
            .jobs()
            .start_local_copy(&state, files, &dst_dir, false, TransferPolicy::default())
            .await
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "报告.pdf 等 3 项", "多项名=首项 等 N 项: {}", snap.name);
    }

    /// 收件箱 download 重发翻新卡(start_download_republish)名沿记录
    /// src_paths 走同一代表名规则(翻新不承袭旧卡名,按记录原料重算——
    /// 与首发建卡同名)。republish_only=true + 空 staged = 纯本地合成 done
    /// (免登录/免对端,单测零网络面)。
    #[tokio::test]
    async fn download_republish_name_follows_representative_rule() {
        let state = test_state("opA");
        let rec = TaskRec {
            kind: "download".into(),
            name: "旧卡名(翻新卡不承袭,按 src_paths 重算)".into(),
            from_dev: "srcB".into(),
            to_dev: "opA".into(),
            src_paths: vec!["/data/报告.pdf".into(), "/data/数据.bin".into()],
            target_dir: mtdss_core::transport::intake::INBOX_SENTINEL.into(),
            state: "failed".into(),
            ..Default::default()
        };
        let id = state
            .jobs()
            .start_download_republish(&state, &rec, Vec::new(), true)
            .unwrap();
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(
            snap.name, "报告.pdf 等 2 项",
            "翻新卡名=记录 src_paths 的代表名: {}",
            snap.name
        );
    }

    /// 编排回显的代表名采纳(V3-1 §6):OrchestrateRequest 携名(非空)
    /// → 源端回显卡同名(与发起端同串);空(旧端编排)回退现状=按规则
    /// 自算,不炸。
    #[tokio::test]
    async fn accept_orchestration_adopts_wire_display_name() {
        let src = test_state("srcB");
        let dir = abs_dir();
        let (_keep, f) = make_file();
        let f_str = f.to_string_lossy().into_owned();

        // 非空携名:回显卡采纳线名
        src.jobs()
            .accept_orchestration(&src, "opA:1", "opA", std::slice::from_ref(&f_str), &dir, TransferPolicy::default(), &[], "报告.pdf 等 3 项")
            .await
            .unwrap();
        let snap = src.jobs().snapshot().into_iter().find(|s| s.id == "opA:1").unwrap();
        assert_eq!(snap.name, "报告.pdf 等 3 项", "回显卡必须采纳线名: {}", snap.name);

        // 旧端空名:回退现状 = 按代表名规则自算(单文件=本名)
        src.jobs()
            .accept_orchestration(&src, "opC:1", "opC", std::slice::from_ref(&f_str), &dir, TransferPolicy::default(), &[], "")
            .await
            .unwrap();
        let snap = src.jobs().snapshot().into_iter().find(|s| s.id == "opC:1").unwrap();
        let expected = representative_name(&f_str, 1);
        assert_eq!(snap.name, expected, "空名回退现状(规则自算): {}", snap.name);
    }

    /// 匿名来件卡的会话行名(V3-1 §6 + V3-6 §6-6「分享任务名数字」双保险):
    /// ConnectRequest 携名(非空)→ 卡名=代表名(PC「接收乱名/ID 串」收敛);
    /// 空(旧端来件,接收端无输入清单无法自算代表名)回退 = 设备目录快照的
    /// 对端**设备名**(登录名,人类可读——空名卡不再显 32 hex id 串),快照
    /// 缺席/条目无名(目录滞后窄窗/防御)退回来源设备 id(现状兜底)。
    #[test]
    fn register_incoming_adopts_display_name_and_legacy_fallback() {
        let state = test_state("opA");
        let dir = std::path::Path::new("/dst");

        // 目录快照在场:旧端空名回退 = 对端设备名(非 id 串)
        state.set_devices(vec![serde_json::json!({
            "device_id": "srcB",
            "name": "小米 MIX 3",
            "platform": "android",
            "online": true
        })]);
        let id = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "", "");
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "小米 MIX 3", "空名回退对端设备名: {}", snap.name);

        // 快照在场所名空:无名条目不算名,退回设备 id
        state.set_devices(vec![serde_json::json!({
            "device_id": "srcC",
            "name": "",
            "platform": "android",
            "online": true
        })]);
        let id = state
            .jobs()
            .register_incoming(&state, "srcC", dir, "", "");
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "srcC", "快照条目无名退回设备 id: {}", snap.name);

        // 快照缺席的对端:退回现状 = 来源设备 id
        let id = state
            .jobs()
            .register_incoming(&state, "srcGhost", dir, "", "");
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "srcGhost", "快照缺席退回设备 id: {}", snap.name);

        // 新端携名:卡名=代表名(携名恒优先,不受快照影响)
        let id = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "报告.pdf 等 3 项", "");
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == id).unwrap();
        assert_eq!(snap.name, "报告.pdf 等 3 项", "卡名必须采纳代表名: {}", snap.name);
    }

    /// 重试轮来件幂等重绑(spec §7-3,V3-5 §E 实机场「重试轮重复来件卡」)
    /// 四象限,双键 `(meta.src_job, meta.src)` 全钉死:
    /// - 同 (job_id, from) 两笔 → find_live_incoming 命中在途卡,调用方
    ///   (flow.rs Miss 分支)复用该 id 不再建卡——卡数不涨,首笔卡名保持;
    /// - 同 job_id 异 from → 不命中(发送端 job_id 是各端自增裸数字,单键
    ///   会跨设备误绑),各建新卡;
    /// - 终态卡(轮收口 done)→ 不命中:完成的传输已收口,重试 = 新传输;
    /// - 空 src_job(legacy 来件)→ 查询恒不命中,重复注册恒新卡;在途
    ///   legacy 卡(src_job 空)也不得被非空键误绑。
    #[test]
    fn incoming_retry_rebind_double_key() {
        let state = test_state("opA");
        let dir = std::path::Path::new("/dst");

        // 同 (job_id, from) 两笔:首笔建卡后,同键查询命中 → 复用同卡
        let first = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "报告.pdf 等 3 项", "7");
        assert_eq!(
            state.jobs().find_live_incoming("7", "srcB"),
            Some(first.clone()),
            "同键重试轮必须命中在途卡"
        );
        // 调用方复用语义:命中即不再 register——卡数不涨,首笔卡名保持
        let incoming: Vec<_> = state
            .jobs()
            .snapshot()
            .into_iter()
            .filter(|s| s.kind == "incoming")
            .collect();
        assert_eq!(incoming.len(), 1, "重试轮不得叠加新卡");
        assert_eq!(
            incoming[0].name, "报告.pdf 等 3 项",
            "重绑命中不走建卡,首笔卡名保持"
        );

        // 同 job_id 异 from:不命中,各建新卡
        assert_eq!(
            state.jobs().find_live_incoming("7", "srcC"),
            None,
            "同 job_id 异 from 不得跨设备误绑(双键缺一不可)"
        );
        let second = state
            .jobs()
            .register_incoming(&state, "srcC", dir, "报告.pdf 等 3 项", "7");
        assert_ne!(first, second, "异 from 同 job_id 必须各建新卡");
        assert_eq!(
            state.jobs().find_live_incoming("7", "srcC"),
            Some(second.clone()),
            "异 from 各自建卡后同键查询各命中各卡"
        );

        // 终态卡:轮收口 done 后同键不命中,重试建新卡
        assert!(state.jobs().finish_incoming(&second, "done", None));
        assert_eq!(
            state.jobs().find_live_incoming("7", "srcC"),
            None,
            "终态卡不得重绑(重试 = 新传输)"
        );
        let third = state
            .jobs()
            .register_incoming(&state, "srcC", dir, "报告.pdf 等 3 项", "7");
        assert_ne!(second, third, "终态后同键重试必须建新卡");

        // 空 src_job(legacy):查询恒 None,重复注册恒新卡
        assert_eq!(
            state.jobs().find_live_incoming("", "srcB"),
            None,
            "空 src_job 恒不命中(legacy 重试轮不查重)"
        );
        let legacy1 = state.jobs().register_incoming(&state, "srcB", dir, "", "");
        let legacy2 = state.jobs().register_incoming(&state, "srcB", dir, "", "");
        assert_ne!(legacy1, legacy2, "legacy 来件重试照旧建新卡");
        // 在途 legacy 卡(src_job 空)不得被非空键误绑
        assert_eq!(
            state.jobs().find_live_incoming("9", "srcB"),
            None,
            "非空键不得命中 src_job 空的 legacy 卡"
        );
    }

    /// 续传进度累计口径(v3p6 Task 11,spec §7-4)主脸:重试轮在前代卡
    /// 已终态失败的形态下建新卡——新卡的进度显示面必须从同键前代卡的中
    /// 断断面起显(逐文件移植 + store 下限),并随本轮引擎事件推进,全程
    /// 单调不回落;引擎 Resume 初值短暂低于断面(落盘位图滞后事件面 ≤2s)
    /// 时显示面被下限托住。前代进程内移植面让本轮 Skip 文件的账面延续
    /// (FileDone 事件缺 total 面也不欠前代已计的字节)。
    #[test]
    fn incoming_retry_seed_keeps_progress_cumulative() {
        let state = test_state("opA");
        let dir = std::path::Path::new("/dst");

        // 前代卡:两文件推进(甲 700/1000;乙 FileDone 全量)→ 轮失败
        let first = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "报告.pdf 等 3 项", "7");
        state.jobs().track_recv(
            &first,
            &RecvProgress::Bytes { rel: "甲.bin", done: 700, total: 1000 },
        );
        state.jobs().track_recv(
            &first,
            &RecvProgress::Bytes { rel: "乙.bin", done: 400, total: 400 },
        );
        state
            .jobs()
            .track_recv(&first, &RecvProgress::FileDone { rel: "乙.bin" });
        assert!(state.jobs().finish_incoming(&first, "failed", Some("断连".into())));
        // 终态即时落盘:store 断面 = 1100(甲 700 + 乙 400)
        assert_eq!(state.tasks().get(&first).unwrap().bytes_done, 1100);

        // 重试轮(同键)建新卡:显示面从 1100 起显(种子),不从 0
        let second = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "报告.pdf 等 3 项", "7");
        assert_ne!(first, second, "前代已终态,重试建新卡(§7-3 既有)");
        let snap = |id: &str| {
            state
                .jobs()
                .snapshot()
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
        };
        let s0 = snap(&second);
        assert_eq!(s0.bytes_done, 1100, "种子:新卡出生即前代中断断面");
        assert_eq!(s0.files_done, 1, "文件数面同种子(前代乙已收全)");

        // 本轮引擎事件逐拍推进,显示面全程单调不回落:逐文件移植面里乙的
        // 400 持续在账,Σ 随甲的 Resume 推进即越过建卡帧值(900+400=1300)
        // ——前代断面没有一刻被丢掉,也没有一刻回 0:
        state.jobs().track_recv(
            &second,
            &RecvProgress::Bytes { rel: "甲.bin", done: 900, total: 1000 },
        );
        assert_eq!(
            snap(&second).bytes_done,
            1300,
            "Resume 初值 900:乙的 400 随移植面在账,Σ=1300 单调爬升"
        );
        state.jobs().track_recv(
            &second,
            &RecvProgress::Bytes { rel: "甲.bin", done: 1000, total: 1000 },
        );
        assert_eq!(snap(&second).bytes_done, 1400, "甲收满:Σ=1400");
        // 越过前代断面后继续按实计爬升
        state.jobs().track_recv(
            &second,
            &RecvProgress::Bytes { rel: "丙.bin", done: 300, total: 500 },
        );
        assert_eq!(snap(&second).bytes_done, 1700, "丙 300 入账:Σ=1700");
        // 轮终局 done:终值 ≥ 断面,单调到终
        assert!(state.jobs().finish_incoming(&second, "done", None));
        assert_eq!(snap(&second).bytes_done, 1700);
    }

    /// 种子的负象限:done/cancelled 前代不出种子(完成 = 新传输,取消 =
    /// 止步意图);键不合(from 异 / src_job 异 / 空 legacy)不播种;新卡
    /// 恒从 0 起显。
    #[test]
    fn incoming_seed_negative_quadrants() {
        let state = test_state("opA");
        let dir = std::path::Path::new("/dst");
        let snap_bytes = |id: &str| {
            state
                .jobs()
                .snapshot()
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
                .bytes_done
        };

        // done 前代:不出种子
        let done_card = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "甲.bin", "7");
        state.jobs().track_recv(
            &done_card,
            &RecvProgress::Bytes { rel: "甲.bin", done: 800, total: 1000 },
        );
        assert!(state.jobs().finish_incoming(&done_card, "done", None));
        let next = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "甲.bin", "7");
        assert_eq!(snap_bytes(&next), 0, "done 前代不出种子(重试 = 新传输)");

        // cancelled 前代:不出种子(用户止步意图)
        state
            .jobs()
            .track_recv(&next, &RecvProgress::Bytes { rel: "甲.bin", done: 500, total: 1000 });
        assert!(state.jobs().finish_incoming(&next, "cancelled", None));
        let next2 = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "甲.bin", "7");
        assert_eq!(snap_bytes(&next2), 0, "cancelled 前代不出种子");

        // 键不合:异 from / 异 src_job / 空 legacy —— 恒从 0
        let failed = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "甲.bin", "7");
        state.jobs().track_recv(
            &failed,
            &RecvProgress::Bytes { rel: "甲.bin", done: 700, total: 1000 },
        );
        assert!(state.jobs().finish_incoming(&failed, "failed", Some("断连".into())));
        let other_from = state
            .jobs()
            .register_incoming(&state, "srcC", dir, "甲.bin", "7");
        assert_eq!(snap_bytes(&other_from), 0, "异 from 不播种");
        let other_job = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "甲.bin", "9");
        assert_eq!(snap_bytes(&other_job), 0, "异 src_job 不播种");
        let legacy = state.jobs().register_incoming(&state, "srcB", dir, "甲.bin", "");
        assert_eq!(snap_bytes(&legacy), 0, "空 src_job(legacy)不播种");
    }

    /// 跨进程形态:前代断面经 store 持久,daemon 重启(TaskStore::load 标
    /// interrupted)后同键重试建的新卡仍从断面起显——kill-resume 家族的
    /// 事件面单调性在重启边界成立(e2e daemon 侧同锚)。
    #[test]
    fn incoming_seed_survives_daemon_restart() {
        let home = tempfile::tempdir().unwrap();

        // 会话一:推进 → 失败(终态即时落盘断面)
        {
            let state = test_state_at("opA", home.path());
            let dir = std::path::Path::new("/dst");
            let first = state
                .jobs()
                .register_incoming(&state, "srcB", dir, "甲.bin", "7");
            state.jobs().track_recv(
                &first,
                &RecvProgress::Bytes { rel: "甲.bin", done: 700, total: 1000 },
            );
            assert!(state.jobs().finish_incoming(&first, "failed", Some("断连".into())));
        }
        // 会话二:同 home 重装(load 把非终态标 interrupted;failed 照旧),
        // 同键重试建新卡 → 种子自 store 断面
        {
            let state = test_state_at("opA", home.path());
            let dir = std::path::Path::new("/dst");
            let second = state
                .jobs()
                .register_incoming(&state, "srcB", dir, "甲.bin", "7");
            let snap = state
                .jobs()
                .snapshot()
                .into_iter()
                .find(|s| s.id == second)
                .unwrap();
            assert_eq!(
                snap.bytes_done, 700,
                "重启后新卡显示面 = store 中断断面(累计口径跨进程)"
            );
            // 跨进程形态无逐文件移植面(前代账面已死):Resume 初值低于断面
            // 时由 store 下限托住——显示面单调不回落
            state.jobs().track_recv(
                &second,
                &RecvProgress::Bytes { rel: "甲.bin", done: 400, total: 1000 },
            );
            let snap = state
                .jobs()
                .snapshot()
                .into_iter()
                .find(|s| s.id == second)
                .unwrap();
            assert_eq!(snap.bytes_done, 700, "事件低于断面:显示面被下限托住");
            state.jobs().track_recv(
                &second,
                &RecvProgress::Bytes { rel: "甲.bin", done: 900, total: 1000 },
            );
            let snap = state
                .jobs()
                .snapshot()
                .into_iter()
                .find(|s| s.id == second)
                .unwrap();
            assert_eq!(snap.bytes_done, 900, "越过断面后按实计爬升");
        }
    }

    /// download 绑定卡(Task 7 轮进度路由)跨重试轮同卡累计:轮失败卡保
    /// 持 running(既有),重试轮重绑同卡续流——同一 core 的 file_bytes 跨
    /// 轮 max,显示面单调不回落(接收侧两通道:download 绑定与匿名卡,
    /// 本脸钉绑定通道;匿名通道由 incoming_retry_seed 族钉)。
    #[test]
    fn download_bound_rounds_progress_cumulative() {
        let state = test_state("opA");
        let (core, id) = make_download_card(&state, 1);
        core.begin_running(false);
        let snap = || {
            state
                .jobs()
                .snapshot()
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
        };

        // 轮一:推进到 700
        core.track_recv(&RecvProgress::Bytes { rel: "甲.bin", done: 700, total: 1000 });
        assert_eq!(snap().bytes_done, 700);
        // 轮失败→保持 running;重试轮(同卡重绑)引擎 Resume 初值 400
        // (位图滞后窗,低于前值)→ 显示面 max 托住不回落
        core.track_recv(&RecvProgress::Bytes { rel: "甲.bin", done: 400, total: 1000 });
        assert_eq!(snap().bytes_done, 700, "重试轮初值低于前值:显示面不回落");
        // 越过前值后按实计爬升
        core.track_recv(&RecvProgress::Bytes { rel: "甲.bin", done: 900, total: 1000 });
        assert_eq!(snap().bytes_done, 900);
        core.track_recv(&RecvProgress::FileDone { rel: "甲.bin" });
        assert_eq!(snap().bytes_done, 1000, "FileDone 以 total 补齐");
    }

    /// download 断面同键(Task 11,要求 2 的重启面):download 绑定卡不
    /// 活过 daemon 重启(恢复面无 live 卡),源端续传轮的 ConnectRequest
    /// 携带的 job_id 即 download 卡 id——store 记录按 rec.id 同键出种子,
    /// 重试轮落到的匿名卡从 download 卡的中断断面起显;键不合(from 异)
    /// 不播种。
    #[test]
    fn download_record_seeds_retry_round_card() {
        let state = test_state("opA");
        let dir = std::path::Path::new("/dst");
        // 前代 download 卡记录(重启 load 把 running 标 interrupted 的形态)
        state.tasks().upsert(&TaskRec {
            id: "opA:5".into(),
            kind: "download".into(),
            name: "远端文件.bin".into(),
            from_dev: "srcB".into(),
            to_dev: "opA".into(),
            bytes_done: 700,
            state: "interrupted".into(),
            created_ms: epoch_ms(),
            ..Default::default()
        });

        let seeded = state
            .jobs()
            .register_incoming(&state, "srcB", dir, "远端文件.bin", "opA:5");
        let snap = state
            .jobs()
            .snapshot()
            .into_iter()
            .find(|s| s.id == seeded)
            .unwrap();
        assert_eq!(
            snap.bytes_done, 700,
            "download 断面同键出种子:重试轮新卡不回 0"
        );

        // from 异:不播种
        let other = state
            .jobs()
            .register_incoming(&state, "srcC", dir, "远端文件.bin", "opA:5");
        let snap = state
            .jobs()
            .snapshot()
            .into_iter()
            .find(|s| s.id == other)
            .unwrap();
        assert_eq!(snap.bytes_done, 0, "from 异不出种子");
    }

    /// 评审 Critical#1a:纯数字外部 id 插入即前推自增计数器,后续 mint
    /// 永不与回显条目同号(否则注册表插入静默覆盖、驱动孤儿化)。
    #[tokio::test]
    async fn explicit_numeric_id_advances_counter() {
        let src = test_state("srcB");
        let dir = abs_dir();
        let (_keep, f) = make_file();
        let f_str = f.to_string_lossy().into_owned();

        src.jobs()
            .accept_orchestration(&src, "50", "opA", &[f_str], &dir, TransferPolicy::default(), &[], "")
            .await
            .unwrap();
        let minted = src
            .jobs()
            .start_upload(&src, vec![f], "peer", &dir, TransferPolicy::default(), false)
            .await
            .unwrap();

        assert_eq!(minted, "51", "自增面必须越过纯数字回显 id: {minted}");
        let snaps = src.jobs().snapshot();
        let ids: Vec<&str> = snaps.iter().map(|s| s.id.as_str()).collect();
        assert!(ids.contains(&"50"), "回显条目必须在场: {ids:?}");
        assert_eq!(ids.len(), 2, "不得覆盖: {ids:?}");
    }

    /// 评审 Important#2:源端 done 而本地轮已死(宽限内未收口)→ 作业必须
    /// 在有界窗口落 failed(此前 `running` 永久搁浅,wait_job 无界挂起)。
    #[tokio::test]
    async fn download_done_grace_fails_stranded_job() {
        let state = test_state("opA");
        let (core, _id) = make_download_card(&state, 1);
        let job = download_job();

        // 前两拍 running,第三拍起 done;宽限 120ms 内本地无收口 → failed
        let n = std::sync::atomic::AtomicU32::new(0);
        let mut poll = || {
            let k = n.fetch_add(1, Ordering::Relaxed);
            async move {
                if k < 2 {
                    Some(("running".to_string(), String::new(), Vec::new()))
                } else {
                    Some(("done".to_string(), String::new(), Vec::new()))
                }
            }
        };
        download_wait_terminal(
            &state,
            core.clone(),
            &job,
            Duration::from_millis(40),
            Duration::from_millis(120),
            SOURCE_POLL_FAIL_BOUND,
            &mut poll,
        )
        .await;

        let snap = core.snap();
        assert_eq!(snap.state.as_str(), "failed", "搁浅作业必须落 failed: {:?}", snap.state);
        assert!(
            snap.error.as_deref().unwrap_or_default().contains("源端已完成"),
            "error 必须说明源端已完成: {:?}",
            snap.error
        );
    }

    /// 评审 Important#2 反面:源端 done 但本地在宽限内自然收口 → done,
    /// 不得被过早判失败。
    #[tokio::test]
    async fn download_local_done_beats_source_done() {
        let state = test_state("opA");
        let (core, _id) = make_download_card(&state, 1);
        let job = download_job();

        let mut poll = || async { Some(("done".to_string(), String::new(), Vec::new())) };
        let finisher = {
            let core = core.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(120)).await;
                core.finish("done", None);
            })
        };
        download_wait_terminal(
            &state,
            core.clone(),
            &job,
            Duration::from_millis(40),
            Duration::from_secs(30),
            SOURCE_POLL_FAIL_BOUND,
            &mut poll,
        )
        .await;
        finisher.await.unwrap();

        assert_eq!(core.snap().state.as_str(), "done", "宽限内自然收口必须保持 done");
    }

    /// P4a §6.1/评审焦点 2(e2e ④ 的 host 钉死面——download+收件箱哨兵
    /// 不在 host 可跑面,android cfg 分支,见 inbox_staging_e2e 拓扑注):
    /// 源端 done 且轮已 Ok 落定、进入发布窗(publishing)后,**10s 宽限
    /// 不得侵入**——注入紧宽限(60ms),三拍(>宽限)后任务必须仍
    /// publishing(既不 done——发布未落定;也不 failed——宽限只作用于
    /// 网络相);发布落定(Settled(true))后下一拍合成 done。旧病灶:无
    /// 发布门时「源端 done + 轮落定」立即合成 done(未发布先假完成);
    /// 宽限误入发布窗则三拍内假失败。
    #[tokio::test]
    async fn download_publish_window_not_killed_by_tight_grace() {
        let state = test_state("opA");
        let (core, _id) = make_download_card(&state, 1);
        let job = download_job();
        core.begin_running(false);

        // 轮 Ok 落定 + 发布开窗(原子:round_ok 与 Pending 同锁)+ 翻
        // publishing(保存中)。
        assert!(
            core.mark_round_publishing(),
            "非终态开窗必须成功"
        );
        assert_eq!(core.snap().state, "publishing", "发布窗可见态 = 保存中");

        // 驱动在独立任务:恒 done 源端 + 30ms 拍 + 60ms 紧宽限;发布窗期
        // 间不收口。
        let driver_state = state.clone();
        let driver_core = core.clone();
        let driver = tokio::spawn(async move {
            let mut poll = || async { Some(("done".to_string(), String::new(), Vec::new())) };
            download_wait_terminal(
                &driver_state,
                driver_core,
                &job,
                Duration::from_millis(30),
                Duration::from_millis(60),
                SOURCE_POLL_FAIL_BOUND,
                &mut poll,
            )
            .await;
        });
        // 三拍(≈90ms > 60ms 宽限)后仍 publishing:宽限未误杀、done 未
        // 抢跑。
        tokio::time::sleep(Duration::from_millis(100)).await;
        let snap = core.snap();
        assert_eq!(
            snap.state, "publishing",
            "发布窗内既不 done(发布未落定)也不 failed(宽限不侵入): state={}",
            snap.state
        );
        // 发布落定(协调器收尾的等价物)→ 下一拍合成 done。
        core.settle_publish(true);
        driver.await.expect("驱动任务不应 panic");
        assert_eq!(
            core.snap().state,
            "done",
            "发布落定后 done 合成放行"
        );
    }

    /// P4a T2 fix(评审 Important#1,混合重发相位切换点):相位一
    /// (republish)的 `mark_round_publishing`+`settle_publish(true)` 落定
    /// 面不得带入相位二——陈旧 `round_ok=true`+`Settled(true)` 会在「源端
    /// done 早于 B 侧轮落定」的常态序窗内把 done 合成门短路成假 done(缺
    /// 件的发布协调器因终态粘滞永不 spawn)。钉法:同构形 + 恒 done 源端
    /// + 本地无轮落定——**重置后**按宽限窗耗尽失败收口(不合成 done);
    /// **不重置**(病灶构形)同构形秒合成 done,因果对照。
    #[tokio::test]
    async fn repub_network_phase_reset_keeps_done_synthesis_gated() {
        let state = test_state("opA");
        let job = download_job();

        // 修复面:相位一落定 → 相位切换重置 → 紧宽限下源端恒 done、本地
        // 无轮落定 → done 合成门不被陈旧值放行,宽限耗尽按失败收口。
        let (core, _id) = make_download_card(&state, 1);
        core.begin_running(false);
        assert!(core.mark_round_publishing(), "相位一开窗(republish)");
        core.settle_publish(true); // 相位一发布落定
        core.reset_round_gate_for_network(); // 相位切换点(驱动同款调用)
        let mut poll = || async { Some(("done".to_string(), String::new(), Vec::new())) };
        download_wait_terminal(
            &state,
            core.clone(),
            &job,
            Duration::from_millis(30),
            Duration::from_millis(90), // 紧宽限:3-4 拍即耗尽
            SOURCE_POLL_FAIL_BOUND,
            &mut poll,
        )
        .await;
        let snap = core.snap();
        assert_eq!(
            snap.state, "failed",
            "陈旧 round_ok 不得短路 done 合成(轮未落定按宽限失败): {}",
            snap.state
        );
        assert!(
            snap.error.as_deref().unwrap_or_default().contains("宽限期"),
            "失败终因 = 宽限耗尽(本相轮未落定): {:?}",
            snap.error
        );

        // 因果对照(病灶构形,不重置):同构形下源端 done 首拍即经陈旧
        // round_ok+Settled(true) 直通 done 合成——正是修复所消灭的窗口。
        let (core2, _id2) = make_download_card(&state, 2);
        core2.begin_running(false);
        assert!(core2.mark_round_publishing());
        core2.settle_publish(true);
        let mut poll2 = || async { Some(("done".to_string(), String::new(), Vec::new())) };
        download_wait_terminal(
            &state,
            core2.clone(),
            &job,
            Duration::from_millis(30),
            Duration::from_secs(30), // 宽宽限:若门正确应等待,病灶则秒 done
            SOURCE_POLL_FAIL_BOUND,
            &mut poll2,
        )
        .await;
        assert_eq!(
            core2.snap().state,
            "done",
            "对照钉:不重置即被相位一陈旧值短路(首拍合成 done)"
        );
    }

    /// remote_copy 轮询映射(Task 8):from 端 done **即时**映射本端 done
    /// (无 download 的宽限窗语义——X 无本机数据面,from 发完 = to 已收口)。
    /// smoke 票⑤ 收口:重发显示下限——旧记录断点(字节/件数)托新卡显示
    /// 面,扫描期即显断点位(与引擎 Resume 种子同口径 max 衔接,不回跳);
    /// 终态迟到地板丢弃。
    #[tokio::test]
    async fn reinitiate_floor_seeds_display_and_drops_when_terminal() {
        let state = test_state("flr");
        let id = "flr:1".to_string();
        let meta = JobMeta {
            files_total: 10,
            bytes_total: 10_000,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: "x".into(),
            src: "s".into(),
            dst: "d".into(),
            src_job: String::new(),
        };
        let core = Arc::new(JobCore::new(
            id.clone(),
            "upload",
            meta,
            state.events(),
            state.jobs().count.clone(),
            None,
        ));
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        lock_ok(&state.jobs().map).insert(
            id.clone(),
            JobHandle {
                core: core.clone(),
                pause: PauseGate::new(),
                cancel_tx,
                task: Mutex::new(None),
                round: Mutex::new(None),
            },
        );
        core.begin_running(false); // queued → running(旧形态 0 起步)
        let mut evs = state.events().subscribe();
        // 建卡后即调(与 reinitiate 装配同位):断点 7300 字节/3 件托底
        state.jobs().reinitiate_floor(&id, 7300, 3);
        let f = evs
            .try_recv()
            .expect("地板随事件帧出门(扫描期可见断点位)");
        assert_eq!(f.method, "event.transfer", "地板帧");
        assert_eq!(f.params["bytes_done"].as_u64(), Some(7300), "字节地板");
        assert_eq!(f.params["files_done"].as_u64(), Some(3), "件数地板");
        // 终态后迟到地板:丢弃(粘滞,不回写)
        core.finish("done", None);
        let before = core_snap_bytes(&core);
        state.jobs().reinitiate_floor(&id, 9_999, 9);
        assert_eq!(core_snap_bytes(&core), before, "终态地板不生效");
    }

    fn core_snap_bytes(core: &JobCore) -> u64 {
        let m = lock_ok(&core.m);
        let s = core.snap_locked(&m);
        s.bytes_done
    }

    /// R4k 进度条根修钉:download 起卡 meta.bytes_total=0(路径发起无尺
    /// 寸),seed_total_floor 回填后快照/帧分母 = floor;终态迟到回填丢弃;
    /// 更小的回填不回退。
    #[tokio::test]
    async fn seed_total_floor_lifts_snapshot_denominator() {
        let state = test_state("tf");
        let id = "tf:1".to_string();
        let meta = JobMeta {
            files_total: 2,
            bytes_total: 0, // download 起卡真身:路径发起,总量未知
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: "x".into(),
            src: "s".into(),
            dst: "d".into(),
            src_job: String::new(),
        };
        let core = Arc::new(JobCore::new(
            id.clone(),
            "download",
            meta,
            state.events(),
            state.jobs().count.clone(),
            None,
        ));
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        lock_ok(&state.jobs().map).insert(
            id.clone(),
            JobHandle {
                core: core.clone(),
                pause: PauseGate::new(),
                cancel_tx,
                task: Mutex::new(None),
                round: Mutex::new(None),
            },
        );
        core.begin_running(false);
        let mut evs = state.events().subscribe();
        assert_eq!(core.snap().bytes_total, 0, "回填前分母恒 0(病像)");
        state.jobs().seed_total_floor(&id, 4096);
        let f = evs.try_recv().expect("回填随事件帧出门(UI 立即拿分母)");
        assert_eq!(f.method, "event.transfer", "地板帧");
        assert_eq!(f.params["bytes_total"].as_u64(), Some(4096), "分母托起");
        assert_eq!(core.snap().bytes_total, 4096, "快照同口径");
        // 更小回填:不回退(清单/多源回填不打架)
        state.jobs().seed_total_floor(&id, 100);
        assert_eq!(core.snap().bytes_total, 4096, "只增不减");
        // 终态迟到回填:丢弃
        core.finish("done", None);
        state.jobs().seed_total_floor(&id, 999_999);
        assert_eq!(core.snap().bytes_total, 4096, "终态回填不生效");
    }

    #[tokio::test]
    async fn remote_copy_poll_maps_source_done_immediately() {
        let state = test_state("opX");
        let id = "opX:7".to_string();
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: "x".into(),
            src: "srcA:/x".into(),
            dst: "dstB:/d".into(),
            src_job: String::new(),
        };
        let core = Arc::new(JobCore::new(id.clone(), "remote_copy", meta, state.events(), state.jobs().count.clone(), None));
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        lock_ok(&state.jobs().map).insert(
            id.clone(),
            JobHandle {
                core: core.clone(),
                pause: PauseGate::new(),
                cancel_tx,
                task: Mutex::new(None),
                round: Mutex::new(None),
            },
        );
        let job = RemoteCopyJob {
            from: "srcA".into(),
            paths: vec!["/x".into()],
            to: "dstB".into(),
            dir: "/d".into(),
            policy: TransferPolicy::default(),
            cut: false,
            old_rels: Vec::new(),
        };

        // 前两拍 running,第三拍起 done → 首见即收口(不等第二拍)
        let n = std::sync::atomic::AtomicU32::new(0);
        let mut poll = || {
            let k = n.fetch_add(1, Ordering::Relaxed);
            async move {
                if k < 2 {
                    Some(("running".to_string(), String::new(), Vec::new()))
                } else {
                    Some(("done".to_string(), String::new(), Vec::new()))
                }
            }
        };
        remote_copy_wait_terminal(
            &state,
            core.clone(),
            &job,
            Duration::from_millis(30),
            SOURCE_POLL_FAIL_BOUND,
            &mut poll,
        )
        .await;

        let snap = core.snap();
        assert_eq!(snap.state.as_str(), "done", "from 端 done 必须即时映射: {:?}", snap.state);
        assert!(snap.error.is_none(), "成功作业无 error: {:?}", snap.error);
    }

    /// 查询持续不可达(评审 Important:None 原为无限重试——A 中途下线即永
    /// 久 running,只有用户取消能救):连续失败超过 `fail_bound` → 本端卡片
    /// 失败收口,文案可行动。download 侧。
    #[tokio::test]
    async fn download_persistent_poll_failure_fails_card() {
        let state = test_state("opA");
        let (core, _id) = make_download_card(&state, 1);
        let job = download_job();

        // 恒 None:t0 首败计时,t120(>100ms 界)失败收口
        let mut poll = || async { None::<(String, String, Vec<String>)> };
        download_wait_terminal(
            &state,
            core.clone(),
            &job,
            Duration::from_millis(40),
            Duration::from_secs(30),
            Duration::from_millis(100),
            &mut poll,
        )
        .await;

        let snap = core.snap();
        assert_eq!(snap.state.as_str(), "failed", "持续不可达必须失败收口: {:?}", snap.state);
        assert!(
            snap.error.as_deref().unwrap_or_default().contains("持续不可达"),
            "error 必须可行动(持续不可达): {:?}",
            snap.error
        );
    }

    /// 单次瞬时失败不烧计数(归零生效):None → None → 成功查询归零 →
    /// None → None → done。时序设计(bound=100ms,tick=50ms):若归零失效,
    /// 第四拍(t150)累计 ≥100ms 已翻 failed;本测断言卡片收 done,且终态
    /// 由 finisher 给出(本地自然收口先于失败界)。
    #[tokio::test]
    async fn download_transient_poll_failure_resets_counter() {
        let state = test_state("opA");
        let (core, _id) = make_download_card(&state, 1);
        let job = download_job();

        let step = std::sync::atomic::AtomicUsize::new(0);
        let mut poll = || {
            let k = step.fetch_add(1, Ordering::Relaxed);
            async move {
                match k {
                    0 | 1 => None,
                    2 => Some(("running".to_string(), String::new(), Vec::new())), // 归零点
                    3 | 4 => None,                                     // 新窗(重置已生效)
                    _ => Some(("running".to_string(), String::new(), Vec::new())),
                }
            }
        };
        // 300ms 后本地自然收口(waiter 臂出;终态粘滞使与失败界竞速无害)
        let finisher = {
            let core = core.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                core.finish("done", None);
            })
        };
        download_wait_terminal(
            &state,
            core.clone(),
            &job,
            Duration::from_millis(50),
            Duration::from_secs(30),
            Duration::from_millis(100),
            &mut poll,
        )
        .await;
        finisher.await.unwrap();

        assert_eq!(
            core.snap().state.as_str(),
            "done",
            "瞬时失败(任一成功归零)不得翻车: {:?}",
            core.snap().state
        );
    }

    /// 查询持续不可达 → 失败收口(同 [`download_persistent_poll_failure_
    /// fails_card`],remote_copy 侧;与 download 共用同一兜底语义)。
    #[tokio::test]
    async fn remote_copy_persistent_poll_failure_fails_card() {
        let state = test_state("opX");
        let id = "opX:9".to_string();
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: "x".into(),
            src: "srcA:/x".into(),
            dst: "dstB:/d".into(),
            src_job: String::new(),
        };
        let core = Arc::new(JobCore::new(id.clone(), "remote_copy", meta, state.events(), state.jobs().count.clone(), None));
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        lock_ok(&state.jobs().map).insert(
            id.clone(),
            JobHandle {
                core: core.clone(),
                pause: PauseGate::new(),
                cancel_tx,
                task: Mutex::new(None),
                round: Mutex::new(None),
            },
        );
        let job = RemoteCopyJob {
            from: "srcA".into(),
            paths: vec!["/x".into()],
            to: "dstB".into(),
            dir: "/d".into(),
            policy: TransferPolicy::default(),
            cut: false,
            old_rels: Vec::new(),
        };

        // 恒 None:t120(>100ms 界)失败收口
        let mut poll = || async { None::<(String, String, Vec<String>)> };
        remote_copy_wait_terminal(
            &state,
            core.clone(),
            &job,
            Duration::from_millis(40),
            Duration::from_millis(100),
            &mut poll,
        )
        .await;

        let snap = core.snap();
        assert_eq!(snap.state.as_str(), "failed", "持续不可达必须失败收口: {:?}", snap.state);
        assert!(
            snap.error.as_deref().unwrap_or_default().contains("持续不可达"),
            "error 必须可行动(持续不可达): {:?}",
            snap.error
        );
    }

    /// 单次瞬时失败不烧计数(remote_copy 侧,归零设计同
    /// [`download_transient_poll_failure_resets_counter`]):若归零失效,
    /// t150 累计 ≥100ms 已翻 failed;本测断言卡片收 done。
    #[tokio::test]
    async fn remote_copy_transient_poll_failure_resets_counter() {
        let state = test_state("opX");
        let id = "opX:11".to_string();
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: "x".into(),
            src: "srcA:/x".into(),
            dst: "dstB:/d".into(),
            src_job: String::new(),
        };
        let core = Arc::new(JobCore::new(id.clone(), "remote_copy", meta, state.events(), state.jobs().count.clone(), None));
        {
            let m = lock_ok(&core.m);
            core.emit_locked(&m, None);
        }
        let (cancel_tx, _cancel_rx) = watch::channel(false);
        lock_ok(&state.jobs().map).insert(
            id.clone(),
            JobHandle {
                core: core.clone(),
                pause: PauseGate::new(),
                cancel_tx,
                task: Mutex::new(None),
                round: Mutex::new(None),
            },
        );
        let job = RemoteCopyJob {
            from: "srcA".into(),
            paths: vec!["/x".into()],
            to: "dstB".into(),
            dir: "/d".into(),
            policy: TransferPolicy::default(),
            cut: false,
            old_rels: Vec::new(),
        };

        let step = std::sync::atomic::AtomicUsize::new(0);
        let mut poll = || {
            let k = step.fetch_add(1, Ordering::Relaxed);
            async move {
                match k {
                    0 | 1 => None,
                    2 => Some(("running".to_string(), String::new(), Vec::new())), // 归零点
                    3 | 4 => None,                                     // 新窗(重置已生效)
                    _ => Some(("running".to_string(), String::new(), Vec::new())),
                }
            }
        };
        // 300ms 后本地自然收口(cancel 竞速路径之外唯一出口;粘滞无害)
        let finisher = {
            let core = core.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                core.finish("done", None);
            })
        };
        remote_copy_wait_terminal(
            &state,
            core.clone(),
            &job,
            Duration::from_millis(50),
            Duration::from_millis(100),
            &mut poll,
        )
        .await;
        finisher.await.unwrap();

        assert_eq!(
            core.snap().state.as_str(),
            "done",
            "瞬时失败(任一成功归零)不得翻车: {:?}",
            core.snap().state
        );
    }

    /// M4a-2(毒锁恢复):持锁 panic 毒化 std Mutex 后,`lock_ok` 仍必须
    /// 取到守卫并可写(Err(poisoned) → into_inner)——锁面不再因一次毒化
    /// 对所有后续访问永久 panic。
    #[test]
    fn lock_ok_recovers_poison() {
        let m = Mutex::new(1u64);
        let _hook_guard = PANIC_HOOK_LOCK.lock().unwrap();
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {})); // 预期 panic,静默输出
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // 原生 std 锁持守卫 panic → 毒化( arrange 不经被测函数)
            let _g = m.lock().unwrap();
            panic!("poison the lock");
        }))
        .is_err();
        std::panic::set_hook(prev);
        assert!(poisoned, "前置:锁必须已被毒化");
        let mut g = lock_ok(&m);
        *g += 1;
        assert_eq!(*g, 2, "毒锁恢复后必须可读写");
    }

    /// M4a-2(驱动监督):驱动 panic(以合成 panic future 代驱动本体)→
    /// `supervise_driver` 捕获 unwind 且作业未终态 → 落 failed(文案钉死
    /// 「内部错误: 传输驱动异常退出」);已终态再遇 panic 不得改写首次
    /// 终态(粘滞,不覆盖取消等先到终态)。
    #[tokio::test]
    // PANIC_HOOK_LOCK 守卫横跨两段 hook 换装间的 await:争用者仅另一条同步
    // #[test],且 #[tokio::test] 默认 current_thread 运行时,持 std 锁过
    // await 不会跨线程调度,无死锁面。
    #[allow(clippy::await_holding_lock)]
    async fn panicking_driver_marks_failed() {
        let state = test_state("opA");
        let meta = JobMeta {
            files_total: 0,
            bytes_total: 0,
            rel_sizes: HashMap::new(),
            rels: Vec::new(),
            name: "x".into(),
            src: "srcB:/x".into(),
            dst: "/dst".into(),
            src_job: String::new(),
        };
        let core = Arc::new(JobCore::new(
            "sup:1".into(),
            "download",
            meta,
            state.events(),
            state.jobs().count.clone(),
            None,
        ));
        let _hook_guard = PANIC_HOOK_LOCK.lock().unwrap();
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {})); // 预期 panic,静默输出
        supervise_driver(core.clone(), async { panic!("boom") }).await;
        std::panic::set_hook(prev);
        let snap = core.snap();
        assert_eq!(
            snap.state.as_str(),
            "failed",
            "panic 驱动必须落 failed: {:?}",
            snap.state
        );
        assert_eq!(
            snap.error.as_deref(),
            Some("内部错误: 传输驱动异常退出"),
            "文案钉死: {:?}",
            snap.error
        );
        // 已终态:再遇 panic 不改写(终态粘滞;监督不覆盖先到终态)
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        supervise_driver(core.clone(), async { panic!("again") }).await;
        std::panic::set_hook(prev);
        let snap = core.snap();
        assert_eq!(snap.state.as_str(), "failed", "终态粘滞: {:?}", snap.state);
        assert_eq!(
            snap.error.as_deref(),
            Some("内部错误: 传输驱动异常退出"),
            "首次终态文案不得被改写: {:?}",
            snap.error
        );
    }

    /// v2-P2 Task 4 ①(建卡即落盘):upload 建卡点把 queued 全字段记录写进
    /// store——name=首项末段名、rels=预扫 rel 全集、src_paths/target_dir/
    /// from/to/policy/cut/计数面齐;download 建卡点同(远端数据预扫不可为
    /// ——rels/总数为空,待 Task 8 job_query 回填)。
    #[tokio::test]
    async fn card_creation_persists_full_record() {
        let state = test_state("opA");
        let dir = abs_dir();
        let (_keep, f) = make_file();
        let policy = TransferPolicy {
            skip: vec!["杂项.tmp".into()],
            overwrite: Vec::new(),
        };
        let id = state
            .jobs()
            .start_upload(&state, vec![f.clone()], "peerB", &dir, policy, true)
            .await
            .unwrap();
        let rec = state
            .tasks()
            .get(&id)
            .expect("建卡即落盘: upload 记录必须在 store");
        assert_eq!(rec.kind, "upload");
        assert_eq!(rec.name, "a.bin", "显示名 = 首项末段名: {}", rec.name);
        assert_eq!(rec.from_dev, "opA", "upload 源端 = 本机");
        assert_eq!(rec.to_dev, "peerB");
        assert_eq!(rec.src_paths, vec![f.to_string_lossy().into_owned()]);
        assert_eq!(rec.target_dir, dir);
        assert_eq!(rec.policy_skip, vec!["杂项.tmp".to_string()]);
        assert!(rec.policy_overwrite.is_empty());
        assert!(rec.cut, "cut 语义入卡(重发原料)");
        assert_eq!(rec.rels, vec!["a.bin".to_string()], "rels = 预扫 rel 全集");
        assert_eq!(rec.files_total, 1);
        assert_eq!(rec.bytes_total, 4, "make_file 载荷 b\"data\"");
        assert_eq!(rec.files_done, 0);
        assert!(rec.created_ms > 0, "创建时刻必须落盘");
        assert_eq!(rec.finished_ms, None);
        assert!(rec.error.is_none());
        assert!(
            matches!(rec.state.as_str(), "queued" | "running" | "failed"),
            "建卡落盘态(驱动并发起步推进,不钉死某一帧): {}",
            rec.state
        );

        // download:发起端卡同样入 store;src_paths = 远端路径原样
        let id2 = state
            .jobs()
            .start_download(
                &state,
                "srcB",
                vec!["/data/远端文件.bin".into()],
                &dir,
                TransferPolicy::default(),
                false,
                &[],
            )
            .unwrap();
        let rec2 = state
            .tasks()
            .get(&id2)
            .expect("建卡即落盘: download 记录必须在 store");
        assert_eq!(rec2.kind, "download");
        assert_eq!(rec2.name, "远端文件.bin", "远端路径取末段名: {}", rec2.name);
        assert_eq!(rec2.from_dev, "srcB");
        assert_eq!(rec2.to_dev, "opA", "download 目标端 = 本机");
        assert_eq!(rec2.src_paths, vec!["/data/远端文件.bin".to_string()]);
        assert_eq!(rec2.target_dir, dir);
        assert!(
            rec2.rels.is_empty(),
            "download 预扫不可为,rels 待 job_query 回填: {:?}",
            rec2.rels
        );
        assert_eq!(rec2.files_total, 0);
        assert!(!rec2.state.is_empty(), "建卡态已落盘: {}", rec2.state);
    }

    /// v2-P2 Task 4 ②(状态翻转即时落盘):非终态翻转(running/paused)与
    /// 终态落定(state/error/finished_ms)都即时镜像进 store,不等进度节流窗。
    #[tokio::test]
    async fn state_transitions_persist_immediately() {
        let state = test_state("opA");
        let (core, id) = make_download_card(&state, 1);
        assert!(
            state.tasks().get(&id).is_none(),
            "测试直构卡不经建卡点,store 此刻应无记录"
        );
        core.begin_running(false);
        let rec = state.tasks().get(&id).expect("running 翻转即时落盘");
        assert_eq!(rec.state, "running");
        assert_eq!(rec.finished_ms, None, "非终态无终态时刻");

        core.transition("paused", None);
        assert_eq!(
            state.tasks().get(&id).unwrap().state,
            "paused",
            "暂停翻转即时落盘"
        );

        core.finish("failed", Some("对端失联".into()));
        let rec = state.tasks().get(&id).expect("终态即时落盘");
        assert_eq!(rec.state, "failed");
        assert_eq!(rec.error.as_deref(), Some("对端失联"), "失败原因入卡");
        assert!(rec.finished_ms.is_some(), "终态落定时刻必须落盘");
    }

    /// v2-P2 Task 4 ③(进度节流落盘):窗口内两次 Bytes 进度只落一次
    /// (首条即写,其后 ≥5s 窗内跳过;两次 track 间隔 ≪5s);FileDone 不受
    /// 节流约束恒写(spec §4.1「≥5s 或 FileDone」——文件粒度是中断面最后
    /// 已知值的最小有意义单位)。
    #[tokio::test]
    async fn progress_store_write_throttled_filedone_flushes() {
        let state = test_state("opA");
        let (core, id) = make_download_card(&state, 1);
        core.begin_running(false);

        // 首条进度即写
        core.track_recv(&RecvProgress::Bytes {
            rel: "a.bin",
            done: 100,
            total: 1000,
        });
        assert_eq!(state.tasks().get(&id).unwrap().bytes_done, 100);

        // 窗口内第二条:节流跳过,store 仍是首条的账(两 track 间隔 ≪5s)
        core.track_recv(&RecvProgress::Bytes {
            rel: "a.bin",
            done: 200,
            total: 1000,
        });
        assert_eq!(
            state.tasks().get(&id).unwrap().bytes_done,
            100,
            "5s 窗内第二次进度不得落盘"
        );

        // FileDone 恒写:文件粒度进度立即镜像(字节以流面总量补齐)
        core.track_recv(&RecvProgress::FileDone { rel: "a.bin" });
        let rec = state.tasks().get(&id).unwrap();
        assert_eq!(rec.files_done, 1, "FileDone 不受节流约束: {rec:?}");
        assert_eq!(rec.bytes_done, 1000, "FileDone 以累计 total 补齐字节");
    }

    /// v2-P2 Task 4 ④(transfer.list 合并):持久层打底,live 快照按 id
    /// 覆盖——live 权威盖掉同 id 的陈旧持久态;store 独有行(重启中断/
    /// 历史)照常出现;name 两侧行都并入返回 JSON。
    #[tokio::test]
    async fn transfer_list_merges_store_over_live() {
        let state = test_state("opA");
        let (core, id) = make_download_card(&state, 1);
        core.begin_running(false);
        // 同 id 的陈旧持久态(state/files_done 均陈旧:必须被 live 覆盖)
        state.tasks().upsert(&crate::taskstore::TaskRec {
            id: id.clone(),
            kind: "download".into(),
            name: "陈旧名".into(),
            state: "interrupted".into(),
            files_done: 3,
            ..Default::default()
        });
        // store 独有行:live 无此作业(重启历史),照常出现
        state.tasks().upsert(&crate::taskstore::TaskRec {
            id: "legacy:7".into(),
            kind: "upload".into(),
            name: "历史任务".into(),
            state: "interrupted".into(),
            ..Default::default()
        });

        let jobs = crate::api::transfer_list(&state)["jobs"]
            .as_array()
            .expect("jobs 数组")
            .clone();
        assert_eq!(jobs.len(), 2, "恰两条(1 live 覆盖 + 1 store 独有): {jobs:?}");
        let live = jobs
            .iter()
            .find(|j| j["id"].as_str() == Some(id.as_str()))
            .expect("live 作业必须在场");
        assert_eq!(
            live["state"].as_str(),
            Some("running"),
            "live 权威覆盖陈旧持久态(interrupted): {live}"
        );
        assert_eq!(
            live["files_done"].as_u64(),
            Some(0),
            "live 进度覆盖 store 的陈旧 3: {live}"
        );
        assert!(
            live["name"].as_str().is_some(),
            "name 字段并入 live 行: {live}"
        );
        let old = jobs
            .iter()
            .find(|j| j["id"].as_str() == Some("legacy:7"))
            .expect("store 独有行必须出现在列表");
        assert_eq!(old["state"].as_str(), Some("interrupted"));
        assert_eq!(old["name"].as_str(), Some("历史任务"));
        assert_eq!(old["kind"].as_str(), Some("upload"));
    }

    /// v2-P2 Task 4 评审 Important(id 计数器播种):重启后 Jobs 自持久层
    /// 播种 next_id——上一会话已铸造的 id(裸数字 upload 型与
    /// `<dev>:<seq>` download 型)不得被新会话重用;否则建卡 upsert 按 id
    /// 静默覆盖持久历史。断言面:①新会话首个/次个铸造 id 越过全部历史
    /// seq;②上一会话的记录内容原样保留(可辨 name 未被覆盖);③新作业
    /// 以新 id 正常入 store。
    #[tokio::test]
    async fn job_id_counter_seeded_from_store_across_restart() {
        let home = tempfile::tempdir().unwrap();
        // 上一会话的磁盘事实:seq 1..3 的持久记录(裸数字与命名空间两型
        // 都含 seq 1——未播种的会话首铸恰会撞上它们并按 id 覆盖)
        {
            let store = TaskStore::load(home.path());
            store.upsert(&TaskRec {
                id: "1".into(),
                kind: "upload".into(),
                name: "上一会话裸数字".into(),
                state: "done".into(),
                ..Default::default()
            });
            store.upsert(&TaskRec {
                id: "opA:1".into(),
                kind: "download".into(),
                name: "上一会话下载".into(),
                state: "interrupted".into(),
                ..Default::default()
            });
            store.upsert(&TaskRec {
                id: "opA:3".into(),
                kind: "remote_copy".into(),
                name: "上一会话调度".into(),
                state: "failed".into(),
                ..Default::default()
            });
        } // store 弃:重启语义 = 磁盘事实进新会话,内存面不携带

        // 新会话(重启):完整装配(store 整载 + Jobs 播种)
        let state = test_state_at("opA", home.path());
        assert_eq!(state.tasks().list().len(), 3, "前置:三条持久记录在场");

        // 新会话首铸(download 命名空间型)必须越过历史最大 seq 3
        let dir = abs_dir();
        let id1 = state
            .jobs()
            .start_download(&state, "srcB", vec!["/x".into()], &dir, TransferPolicy::default(), false, &[])
            .unwrap();
        assert_eq!(id1, "opA:4", "重启后首铸 id 不得重用历史 id: {id1}");
        // 次铸(upload 裸数字型)继续单调
        let (_keep, f) = make_file();
        let id2 = state
            .jobs()
            .start_upload(&state, vec![f], "peerB", &dir, TransferPolicy::default(), false)
            .await
            .unwrap();
        assert_eq!(id2, "5", "播种后自增面继续单调: {id2}");

        // 上一会话的记录原样保留(name 可辨:若被重铸覆盖,此断言红)
        let old = state.tasks().get("1").expect("裸数字历史记录必须在场");
        assert_eq!(old.name, "上一会话裸数字", "持久历史不得被新会话覆盖: {old:?}");
        assert_eq!(old.state, "done");
        let old2 = state.tasks().get("opA:1").expect("命名空间历史记录必须在场");
        assert_eq!(old2.name, "上一会话下载", "持久历史不得被新会话覆盖: {old2:?}");

        // 新作业以新 id 正常入 store(记录面继续滚动,不撞历史)
        assert_eq!(
            state.tasks().get(&id1).expect("新作业建卡入 store").kind,
            "download"
        );
    }

    /// v3p6 spec §5.1-4(匿名卡持久化 + 计数水位,Review Focus 4):
    /// ①上一会话的匿名 incoming 卡持久化(register_incoming 建卡即落盘,
    /// 终态写穿),重启后记录在 store(kind/name/state 原样);
    /// ②恢复面是 store 独有行(注册表不复活作业),重试轮查重
    /// ([`Jobs::find_live_incoming`])不命中持久恢复卡——重启前的轮已死,
    /// 重试 = 新卡,不得重绑陈旧卡;
    /// ③新会话 register_incoming 铸造的裸数字 id 越过全部持久记录
    /// (计数水位随落盘持久,Jobs 播种自增面;撞号即 upsert 静默覆盖
    /// 持久历史,此断言红)。
    #[tokio::test]
    async fn incoming_card_persists_and_counter_watermark_across_restart() {
        let home = tempfile::tempdir().unwrap();
        // 上一会话:真路径建匿名卡 → 终态(记录持久)
        {
            let state = test_state_at("recvA", home.path());
            let id = state.jobs().register_incoming(
                &state,
                "srcB",
                std::path::Path::new(&abs_dir()),
                "报告.pdf",
                "9",
            );
            assert_eq!(id, "1", "空注册表首张匿名卡 = 裸数字 1");
            assert!(
                state
                    .jobs()
                    .finish_incoming(&id, "done", None),
                "终态收口命中"
            );
            let rec = state.tasks().get("1").expect("匿名卡建卡即持久");
            assert_eq!(rec.kind, "incoming");
            assert_eq!(rec.name, "报告.pdf", "显示名采纳来件代表名");
        } // state 弃:重启语义 = 磁盘事实进新会话

        // 新会话(重启):完整装配(store 整载 + Jobs 水位播种)
        let state = test_state_at("recvA", home.path());
        let rec = state.tasks().get("1").expect("匿名卡记录跨重启在场");
        assert_eq!(rec.state, "done", "终态记录重启照旧");
        assert_eq!(rec.from_dev, "srcB");
        assert_eq!(rec.to_dev, abs_dir());

        // 重试轮查重:恢复卡不在注册表(非终态才可重绑,恢复面根本无
        // live 面)→ 恒 None——重启前的轮已死,重试 = 新卡
        assert_eq!(
            state.jobs().find_live_incoming("9", "srcB"),
            None,
            "持久恢复卡不得被重试轮重绑"
        );

        // 新来件:铸造 id 越过持久记录(不撞号)
        let id2 = state.jobs().register_incoming(
            &state,
            "srcB",
            std::path::Path::new(&abs_dir()),
            "另一.pdf",
            "10",
        );
        assert_eq!(
            id2, "2",
            "重启后新匿名卡 id 不得复用持久记录 id(水位播种): {id2}"
        );
    }

    /// v2-P2 Task 6 ①(重发资格门):已完成(done)与进行中(running)记
    /// 录拒绝重新发起(queued/paused/cancelled 同门拒绝);被拒不摘记录;
    /// 不存在的 id 报「任务不存在」。
    #[tokio::test]
    async fn reinitiate_rejects_done_and_running() {
        let state = test_state("opA");
        let dir = abs_dir();
        for (id, st) in [
            ("1", "done"),
            ("2", "running"),
            ("3", "queued"),
            ("4", "paused"),
            ("5", "cancelled"),
        ] {
            state.tasks().upsert(&TaskRec {
                id: id.into(),
                kind: "upload".into(),
                name: "x".into(),
                to_dev: "peerB".into(),
                target_dir: dir.clone(),
                src_paths: vec!["/x".into()],
                state: st.into(),
                ..Default::default()
            });
        }
        for (id, st) in [
            ("1", "done"),
            ("2", "running"),
            ("3", "queued"),
            ("4", "paused"),
            ("5", "cancelled"),
        ] {
            let err = state.jobs().reinitiate(&state, id).await.unwrap_err();
            assert!(
                err.contains("不可重新发起"),
                "{st} 记录必须拒绝重发: {err}"
            );
            assert!(
                state.tasks().get(id).is_some(),
                "{st} 被拒不摘记录"
            );
        }
        let err = state.jobs().reinitiate(&state, "99").await.unwrap_err();
        assert!(err.contains("任务不存在"), "缺失 id 必须报不存在: {err}");
    }

    /// v2-P2 Task 6 ②(翻新换新 id,陈旧同号无撞):注册表预插旧 id "1"
    /// 的终态卡(显式回显 id 面的等价构形——对端/本面注册表持旧号;手构
    /// 无驱动卡钉死时序,真驱动的落败时序不定),失败记录重发必须铸造
    /// **新** id:不拒、不撞(计数器自 store 播种前推,同号再插入会静默
    /// 覆盖旧驱动句柄致作业孤儿化);旧终态条目随摘旧同步逐出(终审修复
    /// #2 的单元面,e2e `reinitiate_upload_resume_and_missing` 钉行面),
    /// 新记录以原参数翻新。
    #[tokio::test]
    async fn reinitiate_upload_survives_stale_peer_job_id() {
        // 记录先于会话落盘(cross-session 真构形):Jobs 自 store 播种计数
        // 器,翻新铸造的新 id 高于旧号;源文件真实在场(重发 partial 预检
        // 要能扫到内容)
        let home = tempfile::tempdir().unwrap();
        let src = home.path().join("a.bin");
        std::fs::write(&src, b"data").unwrap();
        {
            let store = TaskStore::load(home.path());
            store.upsert(&TaskRec {
                id: "1".into(),
                kind: "upload".into(),
                name: "a.bin".into(),
                from_dev: "opA".into(),
                to_dev: "peerB".into(),
                src_paths: vec![src.to_string_lossy().into_owned()],
                target_dir: abs_dir(),
                rels: vec!["a.bin".into()],
                state: "failed".into(),
                ..Default::default()
            });
        }
        let state = test_state_at("opA", home.path());
        let dir = abs_dir();

        // 预插旧 id "1" 进注册表:终态 failed 卡,手构无驱动(store=None,
        // 同编排回显口径)——同会话重发的真实构形即 failed live 行在场
        {
            let meta = JobMeta {
                files_total: 1,
                bytes_total: 4,
                rel_sizes: HashMap::new(),
                rels: vec!["a.bin".into()],
                name: "a.bin".into(),
                src: src.to_string_lossy().into_owned(),
                dst: format!("peerB:{dir}"),
                src_job: String::new(),
            };
            let core = Arc::new(JobCore::new(
                "1".into(),
                "upload",
                meta,
                state.events(),
                state.jobs().count.clone(),
                None,
            ));
            core.finish("failed", None);
            let (cancel_tx, _cancel_rx) = watch::channel(false);
            state.jobs().insert_job(
                "1".into(),
                JobHandle {
                    core,
                    pause: PauseGate::new(),
                    cancel_tx,
                    task: Mutex::new(None),
                    round: Mutex::new(None),
                },
            );
        }

        let new_id = state.jobs().reinitiate(&state, "1").await.unwrap();
        assert_ne!(new_id, "1", "翻新必须换新 id: {new_id}");

        // 注册表:旧终态条目随摘旧同步逐出(行随记录走,终审修复#2),
        // 恰剩新翻新作业——mint 高于旧号,从未覆盖旧条目
        let snaps = state.jobs().snapshot();
        let ids: Vec<&str> = snaps.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![new_id.as_str()],
            "旧终态条目已逐出,恰剩新作业: {ids:?}"
        );

        // 持久面:旧记录摘除,新记录以原参数翻新(src_paths 原样携带,
        // rels = 新预扫集)
        assert!(state.tasks().get("1").is_none(), "旧记录必须摘除");
        let rec = state.tasks().get(&new_id).expect("翻新记录必须在 store");
        assert_eq!(rec.kind, "upload");
        assert_eq!(rec.to_dev, "peerB");
        assert_eq!(rec.target_dir, dir);
        assert_eq!(
            rec.src_paths,
            vec![src.to_string_lossy().into_owned()],
            "原参数(重发原料)不缩水"
        );
        assert_eq!(rec.rels, vec!["a.bin".to_string()], "新卡 rels = 新预扫集");
    }

    /// v2-P2 Task 8(reinitiate 幂等门,评审 carry):`store.get` 返回克隆,
    /// 双双过校验门的并发重发不得各造一个并行驱动——`remove` 的命中返回值
    /// 是唯一原子裁决,败者按存在性报错。用**真线程**并发(tokio 任务协作
    /// 式调度不会在无 await 的临界区内让位,缝打不开;OS 线程任意抢占才能
    /// 真踩 get→remove 窗):两路同 id 重发,恰一路 Ok;持久面旧记录摘除、
    /// 恰一张新卡。
    #[test]
    fn reinitiate_concurrent_calls_mint_exactly_one_job() {
        // 记录先于会话落盘(cross-session 真构形):Jobs 自 store 播种计数
        // 器,胜者铸造的新 id 高于旧号(同号再插会静默覆盖、驱动孤儿化)。
        // 源文件真实在场:重发 partial 预检要能扫到内容(全缺失 = 「无可
        // 传内容」拒绝,胜者也会失败)。
        let home = tempfile::tempdir().unwrap();
        let src = home.path().join("a.bin");
        std::fs::write(&src, b"data").unwrap();
        {
            let store = TaskStore::load(home.path());
            store.upsert(&TaskRec {
                id: "1".into(),
                kind: "upload".into(),
                name: "a.bin".into(),
                from_dev: "opA".into(),
                to_dev: "peerB".into(),
                src_paths: vec![src.to_string_lossy().into_owned()],
                target_dir: abs_dir(),
                rels: vec!["a.bin".into()],
                state: "failed".into(),
                ..Default::default()
            });
        }
        let state = test_state_at("opA", home.path());

        let rt = || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
        };
        // 屏障对齐:两线程同时进 reinitiate,最大化踩窗概率
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let (s1, s2) = (state.clone(), state.clone());
        let (bar1, bar2) = (barrier.clone(), barrier.clone());
        let t1 = std::thread::spawn(move || {
            rt().block_on(async {
                bar1.wait();
                s1.jobs().reinitiate(&s1, "1").await
            })
        });
        let t2 = std::thread::spawn(move || {
            rt().block_on(async {
                bar2.wait();
                s2.jobs().reinitiate(&s2, "1").await
            })
        });
        let (r1, r2) = (t1.join().unwrap(), t2.join().unwrap());

        match (r1, r2) {
            (Ok(a), Err(e)) | (Err(e), Ok(a)) => {
                assert!(
                    e.contains("任务不存在"),
                    "败者必须按存在性报错(已被并发重发摘走): {e}"
                );
                assert!(a != "1", "翻新必须换新 id: {a}");
                assert!(state.tasks().get("1").is_none(), "旧记录必须被胜者摘除");
                let recs = state.tasks().list();
                assert_eq!(recs.len(), 1, "持久面恰一张新卡(不得重复建卡): {recs:?}");
                assert_eq!(recs[0].id, a, "新卡 id = 胜者铸造 id");
                assert_eq!(recs[0].kind, "upload");
            }
            (Ok(a), Ok(b)) => panic!("并发重发不得双双成功(幂等门失守): {a} / {b}"),
            (Err(x), Err(y)) => panic!("并发重发不得双双失败: {x} / {y}"),
        }
    }

    /// 终审修复(Important#1):摘旧成功而重发起动失败不得吞记录。全部源
    /// 文件已消失 → partial 预检 present 空 → 「无可传内容」Err——原记录
    /// 必须原样回插(记录不自动删除,spec 裁定 6;否则记录无声蒸发,对端
    /// .mtdss 残留也失去清除入口),状态保持 failed 等用户重试。
    #[tokio::test]
    async fn reinitiate_all_sources_missing_keeps_record() {
        // 记录先于会话落盘(cross-session 真构形);源路径指向随后消失的
        // 文件(src_paths/rels 非空 = partial 预检模式,全缺失收进 missing)
        let home = tempfile::tempdir().unwrap();
        let src = home.path().join("gone.bin");
        std::fs::write(&src, b"data").unwrap();
        {
            let store = TaskStore::load(home.path());
            store.upsert(&TaskRec {
                id: "1".into(),
                kind: "upload".into(),
                name: "gone.bin".into(),
                from_dev: "opA".into(),
                to_dev: "peerB".into(),
                src_paths: vec![src.to_string_lossy().into_owned()],
                target_dir: abs_dir(),
                rels: vec!["gone.bin".into()],
                state: "failed".into(),
                ..Default::default()
            });
        }
        let state = test_state_at("opA", home.path());
        std::fs::remove_file(&src).unwrap();

        let err = state.jobs().reinitiate(&state, "1").await.unwrap_err();
        assert!(err.contains("无可传内容"), "全源缺失按既有口径拒绝: {err}");
        let rec = state
            .tasks()
            .get("1")
            .expect("起动失败的记录必须回插,不得吞掉");
        assert_eq!(rec.state, "failed", "回插记录保持原状态: {rec:?}");
        assert_eq!(
            rec.src_paths,
            vec![src.to_string_lossy().into_owned()],
            "回插记录原样(重发原料不缩水)"
        );
        assert_eq!(rec.rels, vec!["gone.bin".to_string()], "回插记录原样");
    }

    /// v2-P2 Task 8(download 分支):失败 download 记录重发 = 翻新换新 id
    /// (本端命名空间铸造)+ 原参数原样(from/to/paths/dir/policy/cut);
    /// 新卡 rels 空(待重发轮 job_query 回填,旧集已携进驱动编排面——全真
    /// 断言在 e2e `reinitiate_download_resume`);cancelled 记录仍拒(仅
    /// failed/interrupted,同 T6 门),被拒不摘记录。
    #[tokio::test]
    async fn reinitiate_download_renews_with_original_params() {
        // 记录先于会话落盘(cross-session 真构形):计数器自 store 播种,
        // 翻新铸造的新 id 高于旧号(会话内直构高序号记录会撞号回写旧 id)
        let home = tempfile::tempdir().unwrap();
        {
            let store = TaskStore::load(home.path());
            store.upsert(&TaskRec {
                id: "opA:1".into(),
                kind: "download".into(),
                name: "a.bin".into(),
                from_dev: "srcB".into(),
                to_dev: "opA".into(),
                src_paths: vec!["/data/a.bin".into(), "/data/b.bin".into()],
                target_dir: abs_dir(),
                policy_skip: vec!["杂.tmp".into()],
                cut: true,
                rels: vec!["a.bin".into(), "b.bin".into()],
                state: "failed".into(),
                ..Default::default()
            });
        }
        let state = test_state_at("opA", home.path());
        let dir = abs_dir();
        // cancelled 同门拒
        store_cancelled_download(&state, "opA:9", &dir);
        let err = state.jobs().reinitiate(&state, "opA:9").await.unwrap_err();
        assert!(err.contains("不可重新发起"), "cancelled download 必须拒: {err}");
        assert!(state.tasks().get("opA:9").is_some(), "被拒不摘记录");

        // failed 记录重发:翻新 + 原参数
        let new_id = state.jobs().reinitiate(&state, "opA:1").await.unwrap();
        assert_ne!(new_id, "opA:1", "翻新必须换新 id: {new_id}");
        assert!(
            new_id.starts_with("opA:"),
            "新 id 必须带本端命名空间(`<本机>:<序号>`): {new_id}"
        );
        assert!(state.tasks().get("opA:1").is_none(), "旧记录摘除");
        let rec = state.tasks().get(&new_id).expect("翻新记录在场");
        assert_eq!(rec.kind, "download");
        assert_eq!(rec.from_dev, "srcB", "原参数:源端");
        assert_eq!(rec.to_dev, "opA", "原参数:目标端 = 本机");
        assert_eq!(
            rec.src_paths,
            vec!["/data/a.bin".to_string(), "/data/b.bin".to_string()],
            "原参数:源路径(重发原料)不缩水"
        );
        assert_eq!(rec.target_dir, dir, "原参数:目标目录");
        assert_eq!(rec.policy_skip, vec!["杂.tmp".to_string()], "原参数:策略");
        assert!(rec.cut, "原参数:cut");
        assert!(
            rec.rels.is_empty(),
            "download 建卡 rels 空,待重发轮 job_query 回填: {:?}",
            rec.rels
        );
    }

    /// v2-P2 Task 8(remote_copy 分支):interrupted 记录重发 = 翻新换新 id
    /// + 原参数(from/to/paths/dir/cut);新卡 rels 空待回填。
    #[tokio::test]
    async fn reinitiate_remote_copy_renews_with_original_params() {
        // 记录先于会话落盘(cross-session 真构形,同 download 分支口径)
        let home = tempfile::tempdir().unwrap();
        {
            let store = TaskStore::load(home.path());
            store.upsert(&TaskRec {
                id: "opX:3".into(),
                kind: "remote_copy".into(),
                name: "a.bin".into(),
                from_dev: "srcA".into(),
                to_dev: "dstB".into(),
                src_paths: vec!["/data/a.bin".into()],
                target_dir: abs_dir(),
                cut: true,
                rels: vec!["a.bin".into()],
                state: "interrupted".into(),
                ..Default::default()
            });
        }
        let state = test_state_at("opX", home.path());
        let dir = abs_dir();
        let new_id = state.jobs().reinitiate(&state, "opX:3").await.unwrap();
        assert_ne!(new_id, "opX:3", "翻新必须换新 id: {new_id}");
        assert!(
            new_id.starts_with("opX:"),
            "新 id 必须带本端命名空间(`<本机>:<序号>`): {new_id}"
        );
        assert!(state.tasks().get("opX:3").is_none(), "旧记录摘除");
        let rec = state.tasks().get(&new_id).expect("翻新记录在场");
        assert_eq!(rec.kind, "remote_copy");
        assert_eq!(rec.from_dev, "srcA", "原参数:from");
        assert_eq!(rec.to_dev, "dstB", "原参数:to");
        assert_eq!(rec.src_paths, vec!["/data/a.bin".to_string()], "原参数:源路径");
        assert_eq!(rec.target_dir, dir, "原参数:目标目录");
        assert!(rec.cut, "原参数:cut");
        assert!(
            rec.rels.is_empty(),
            "remote_copy 建卡 rels 空,待重发轮 job_query 回填: {:?}",
            rec.rels
        );
    }

    /// P4a T2(收件箱重发分区,spec §6.3 裁定 3):republish-only 的资格门
    /// ——**cancelled 亦放行**(republish 资格=暂存记录 done,不限显示态;
    /// P2「cancelled 拒」约束网络重发);纯本地重发布全程零 ctrl 面(免
    /// 登录语义由 republish-only 分支承载,登录态下同样零对端),驱动直收
    /// 口 done;翻新记录携带 rels 全集(分区语义,后续重发可再分区)。
    #[tokio::test]
    async fn reinitiate_inbox_republish_only_allows_cancelled_and_publishes() {
        // 暂存记录先落盘:done 未 published + 终件在场(分区 staged 判据)
        let home = tempfile::tempdir().unwrap();
        put_inbox_staged(home.path(), "a.bin");
        // 记录先于会话落盘(cross-session 真构形):cancelled + 收件箱哨兵
        {
            let store = TaskStore::load(home.path());
            store.upsert(&TaskRec {
                id: "opA:1".into(),
                kind: "download".into(),
                name: "a.bin".into(),
                from_dev: "srcB".into(),
                to_dev: "opA".into(),
                src_paths: vec!["/data/a.bin".into()],
                target_dir: "inbox".into(),
                rels: vec!["a.bin".into()],
                state: "cancelled".into(),
                ..Default::default()
            });
        }
        let state = test_state_at("opA", home.path());

        // 伪 App:订阅事件面,fs.publish 到达即经 0x05 应答 ok(host 直驱,
        // 不触 fdpass——answer_publish 是查询面的直驱入口)
        let queries = state.jobs().dest_queries().clone();
        let mut evs = state.events().subscribe();
        let answerer = tokio::spawn(async move {
            while let Ok(ev) = evs.recv().await {
                if ev.method == EV_PUBLISH {
                    let id = ev.params["request_id"].as_u64().unwrap();
                    assert!(
                        queries.answer_publish(id, true, None),
                        "0x05 应答必须被受理(等待方在册)"
                    );
                }
            }
        });

        // cancelled + republish-only → 放行(评审钉死的资格门语义)
        let new_id = state.jobs().reinitiate(&state, "opA:1").await.unwrap();
        assert_ne!(new_id, "opA:1", "翻新必须换新 id: {new_id}");
        assert!(new_id.starts_with("opA:"), "命名空间沿 download 口径: {new_id}");
        assert!(state.tasks().get("opA:1").is_none(), "旧记录摘除");
        let rec = state.tasks().get(&new_id).expect("翻新记录在场");
        assert_eq!(rec.kind, "download");
        assert_eq!(rec.target_dir, "inbox", "原参数:收件箱哨兵");
        assert_eq!(rec.rels, vec!["a.bin".to_string()], "rels 全集携带(分区语义)");

        // 纯本地重发布到 done(零网络相:srcB 不存在且无信令,网络相若被
        // 误起,任务只可能 failed——done 即纯本地的证据)
        let fin = state.jobs().wait(&new_id).await.expect("等终态");
        assert_eq!(fin.state, "done", "republish-only 驱动直接收口: {:?}", fin.state);
        assert_eq!(fin.bytes_done, 0, "零网络字节");

        // 发布落定面:暂存终件删除 + 记录打 published(settle_published)
        let staging = home.path().join(crate::inbox_dest::STAGING_DIR);
        assert!(!staging.join("a.bin").exists(), "发布后暂存终件删除");
        let rec_path = staging
            .join(mtdss_core::transport::intake::INTAKE_DIR)
            .join(format!(
                "{}.json",
                mtdss_core::transport::intake::record_key("a.bin")
            ));
        let rec_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(rec_path).unwrap()).unwrap();
        assert_eq!(
            rec_json["published"].as_bool(),
            Some(true),
            "记录打 published(Skip 锚,§6.2): {rec_json}"
        );
        answerer.abort();
    }

    /// P4a T2(分区资格门的反面):混合集(staged+missing)下 cancelled 仍
    /// 拒(网络相不得因发布分流而复活,P2 门);failed 正常翻新。
    #[tokio::test]
    async fn reinitiate_inbox_mixed_still_rejects_cancelled() {
        let home = tempfile::tempdir().unwrap();
        put_inbox_staged(home.path(), "a.bin"); // staged
        // "b.bin" 无任何记录 → missing
        {
            let store = TaskStore::load(home.path());
            for (id, st) in [("opA:1", "cancelled"), ("opA:2", "failed")] {
                store.upsert(&TaskRec {
                    id: id.into(),
                    kind: "download".into(),
                    name: "x".into(),
                    from_dev: "srcB".into(),
                    to_dev: "opA".into(),
                    src_paths: vec!["/data/a.bin".into(), "/data/b.bin".into()],
                    target_dir: "inbox".into(),
                    rels: vec!["a.bin".into(), "b.bin".into()],
                    state: st.into(),
                    ..Default::default()
                });
            }
        }
        let state = test_state_at("opA", home.path());

        // cancelled + 混合集 → 拒(网络相在,P2 门把关),被拒不摘记录
        let err = state.jobs().reinitiate(&state, "opA:1").await.unwrap_err();
        assert!(
            err.contains("不可重新发起"),
            "cancelled + 混合集必须拒(网络相不得复活): {err}"
        );
        assert!(state.tasks().get("opA:1").is_some(), "被拒不摘记录");

        // failed + 混合集 → 翻新(republish 相 + 网络相同一新 job);记录
        // rels 全集携带。网络相(srcB 无信令)异步自败,不在此等待终态。
        let new_id = state.jobs().reinitiate(&state, "opA:2").await.unwrap();
        assert_ne!(new_id, "opA:2");
        assert!(state.tasks().get("opA:2").is_none(), "旧记录摘除");
        let rec = state.tasks().get(&new_id).expect("翻新记录在场");
        assert_eq!(
            rec.rels,
            vec!["a.bin".to_string(), "b.bin".to_string()],
            "rels 全集携带(后续重发可再分区)"
        );
    }

    /// 落一份收件箱暂存记录 + 终件(重发分区单测的构形件:done 未
    /// published、终件在场 = staged 判据)。字节面与 intake FileRecord 一致。
    fn put_inbox_staged(home: &std::path::Path, rel: &str) {
        let staging = home.join(crate::inbox_dest::STAGING_DIR);
        std::fs::create_dir_all(staging.join(mtdss_core::transport::intake::INTAKE_DIR)).unwrap();
        let v = serde_json::json!({
            "rel": rel,
            "size": 8,
            "sha256": format!("{:064}", 0),
            "chunk_count": 1,
            "bitmap": "01",
            "done": true,
            "final_rel": rel,
            "published": false,
        });
        let key = mtdss_core::transport::intake::record_key(rel);
        std::fs::write(
            staging
                .join(mtdss_core::transport::intake::INTAKE_DIR)
                .join(format!("{key}.json")),
            serde_json::to_vec(&v).unwrap(),
        )
        .unwrap();
        std::fs::write(staging.join(rel), b"staged!!").unwrap();
    }

    /// 直构一张 cancelled download 记录(reinitiate 拒门的构形件)。
    fn store_cancelled_download(state: &Arc<DaemonState>, id: &str, dir: &str) {
        state.tasks().upsert(&TaskRec {
            id: id.into(),
            kind: "download".into(),
            name: "x".into(),
            from_dev: "srcB".into(),
            to_dev: "opA".into(),
            src_paths: vec!["/x".into()],
            target_dir: dir.into(),
            state: "cancelled".into(),
            ..Default::default()
        });
    }

    /// v2-P2 Task 8(rels 回填,spec §4.1):job_query 轮询回带 rels 非空 →
    /// 写回 store 记录(重发 diff 的「全集」原料);其后空集稳态不冲掉已
    /// 回填值;终态收口的 store_sync 读改写保留回填面。
    #[tokio::test]
    async fn download_poll_backfills_rels_to_store() {
        let state = test_state("opA");
        let (core, id) = make_download_card(&state, 1);
        core.begin_running(false);
        // 建卡(生产路径 start_download 建卡;此处直构等价记录面——直构卡
        // 不经建卡点,store 起初无记录,回填面读改写需记录在场)
        state.tasks().upsert(&TaskRec {
            id: id.clone(),
            kind: "download".into(),
            name: "x".into(),
            state: "running".into(),
            ..Default::default()
        });

        // 首拍回填非空 rels,其后空集(稳态)
        let step = std::sync::atomic::AtomicU32::new(0);
        let mut poll = || {
            let k = step.fetch_add(1, Ordering::Relaxed);
            async move {
                if k == 0 {
                    Some((
                        "running".to_string(),
                        String::new(),
                        vec!["a.bin".to_string(), "d/b.bin".to_string()],
                    ))
                } else {
                    Some(("running".to_string(), String::new(), Vec::new()))
                }
            }
        };
        // 150ms 后本地自然收口(waiter 臂;终态 store_sync 保留回填面)
        let finisher = {
            let core = core.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                core.finish("done", None);
            })
        };
        download_wait_terminal(
            &state,
            core,
            &download_job(),
            Duration::from_millis(40),
            Duration::from_secs(30),
            SOURCE_POLL_FAIL_BOUND,
            &mut poll,
        )
        .await;
        finisher.await.unwrap();

        let rec = state.tasks().get(&id).expect("记录在场");
        assert_eq!(
            rec.rels,
            vec!["a.bin".to_string(), "d/b.bin".to_string()],
            "轮询回带非空 rels 必须回填 store: {:?}",
            rec.rels
        );
        assert_eq!(rec.state, "done", "终态收口不受回填影响");
    }

    /// v2-P2 Task 7 ①(download 分支,本地残留面):download 记录的清除本地
    /// 清目标目录 `.mtdss` 的记录与 `.part`(恒可执行,不依赖对端——单测台
    /// 无对端 devices,若误走对端臂会得 PeerOffline 红灯),记录随删。
    #[tokio::test]
    async fn clear_download_cleans_local_intake_and_removes_record() {
        use mtdss_core::transport::intake::{INTAKE_DIR, part_path, record_path};
        let state = test_state("opA");
        let out = tempfile::tempdir().unwrap();
        // 手工放一份身份吻合的接收记录 + `.part`(字段面与 FileRecord 一致,
        // 身份终审 rec.rel == rel 才会删)
        let rel = "docs/a.bin";
        let rec = serde_json::json!({
            "rel": rel,
            "size": 1,
            "sha256": format!("{:064}", 0),
            "chunk_count": 1,
            "bitmap": "00",
            "done": false,
            "final_rel": serde_json::Value::Null,
        });
        std::fs::create_dir_all(out.path().join(INTAKE_DIR)).unwrap();
        std::fs::write(record_path(out.path(), rel), serde_json::to_vec(&rec).unwrap()).unwrap();
        std::fs::write(part_path(out.path(), rel), b"junk").unwrap();

        state.tasks().upsert(&TaskRec {
            id: "opA:1".into(),
            kind: "download".into(),
            name: "a.bin".into(),
            from_dev: "srcB".into(),
            to_dev: "opA".into(),
            target_dir: out.path().to_string_lossy().into_owned(),
            rels: vec![rel.into()],
            state: "interrupted".into(),
            ..Default::default()
        });

        state.jobs().clear(&state, "opA:1").await.unwrap();
        assert!(!record_path(out.path(), rel).exists(), "记录须被本地清");
        assert!(!part_path(out.path(), rel).exists(), ".part 须被本地清");
        assert!(state.tasks().get("opA:1").is_none(), "记录须随清摘除");
    }

    /// v2-P2 Task 7 ②(upload 离线):对端不在 devices 快照(单测台无在线
    /// 面)→ PeerOffline,记录保留可重试。
    #[tokio::test]
    async fn clear_upload_offline_keeps_record() {
        let state = test_state("opA");
        state.tasks().upsert(&TaskRec {
            id: "1".into(),
            kind: "upload".into(),
            name: "a.bin".into(),
            to_dev: "peerB".into(),
            target_dir: abs_dir(),
            rels: vec!["a.bin".into()],
            state: "failed".into(),
            ..Default::default()
        });
        let err = state.jobs().clear(&state, "1").await.unwrap_err();
        assert!(
            matches!(err, ClearErr::PeerOffline(_)),
            "离线必须 PeerOffline: {err:?}"
        );
        assert!(state.tasks().get("1").is_some(), "离线失败记录必须保留");
    }

    /// v2-P2 Task 7 ③(门面;v2-P5 T5b Ruling K 反转 done 面):终态均
    /// 可清——done upload 走对端臂(离线 PeerOffline 保留可重试,与
    /// failed/cancelled 同口径);缺失 id 报不存在;rels 为空直接删记录
    /// (无可清面短路在 ctrl 之前,离线对端也放行)。
    #[tokio::test]
    async fn clear_gates_done_missing_and_empty_rels() {
        let state = test_state("opA");
        state.tasks().upsert(&TaskRec {
            id: "1".into(),
            kind: "upload".into(),
            name: "a.bin".into(),
            to_dev: "peerB".into(),
            target_dir: abs_dir(),
            rels: vec!["a.bin".into()],
            state: "done".into(),
            ..Default::default()
        });
        let err = state.jobs().clear(&state, "1").await.unwrap_err();
        assert!(
            matches!(err, ClearErr::PeerOffline(_)),
            "done 不再特拒:对端臂离线 = PeerOffline(与 failed 同口径): {err:?}"
        );
        assert!(state.tasks().get("1").is_some(), "对端离线记录保留可重试");

        // done + 空 rels:无可清面直接删记录(清除已完成的主路径)。
        state.tasks().upsert(&TaskRec {
            id: "3".into(),
            kind: "download".into(),
            name: "c.bin".into(),
            from_dev: "peerB".into(),
            to_dev: "opA".into(),
            target_dir: abs_dir(),
            rels: Vec::new(),
            state: "done".into(),
            ..Default::default()
        });
        state.jobs().clear(&state, "3").await.unwrap();
        assert!(state.tasks().get("3").is_none(), "done 空残留面直接删记录");

        let err = state.jobs().clear(&state, "99").await.unwrap_err();
        assert!(
            matches!(&err, ClearErr::Other(m) if m.contains("任务不存在")),
            "缺失 id 报不存在: {err:?}"
        );

        // rels 为空:直接删记录,不触网络(离线对端不构成障碍)
        state.tasks().upsert(&TaskRec {
            id: "2".into(),
            kind: "upload".into(),
            name: "b.bin".into(),
            to_dev: "peerB".into(),
            target_dir: abs_dir(),
            rels: Vec::new(),
            state: "cancelled".into(),
            ..Default::default()
        });
        state.jobs().clear(&state, "2").await.unwrap();
        assert!(state.tasks().get("2").is_none(), "无可清面直接删记录");
    }

    /// v2-P2 Task 7 ④(live 态门,评审 Important 修复):queued/running/
    /// paused 一律拒清(进行中清除会搅在途传输面,且 store.remove 后驱动
    /// 回写经 store_sync 重建记录——Ok 而清除效果不持久);P4a 增
    /// publishing(发布窗:清除会搅协调器的暂存件/记录簿记)。门的位置
    /// 钉死:在空 rels 短路**之前**——rels 为空的 download 记录(当期建卡
    /// 恒空,门放短路之后会被绕过)同样被拒。被拒记录保留,取消或等待
    /// 终态后再清。
    #[tokio::test]
    async fn clear_rejects_live_states_before_empty_rels_shortcircuit() {
        let state = test_state("opA");
        for (id, st) in [("1", "queued"), ("2", "running"), ("3", "paused"), ("4", "publishing")] {
            state.tasks().upsert(&TaskRec {
                id: id.into(),
                kind: "download".into(), // 门在分臂之前,kind 无碍
                name: "x".into(),
                to_dev: "peerB".into(),
                target_dir: abs_dir(),
                rels: Vec::new(), // 空 rels:若门位置错误,此例会走短路误 Ok
                state: st.into(),
                ..Default::default()
            });
            let err = state.jobs().clear(&state, id).await.unwrap_err();
            assert!(
                matches!(&err, ClearErr::Other(m) if m.contains("任务进行中")),
                "{st} 记录必须拒清: {err:?}"
            );
            assert!(
                state.tasks().get(id).is_some(),
                "{st} 被拒后记录必须保留"
            );
        }
    }
}

/// 授权根守卫的发送面测试(v2-P5 T2,spec §3):send 源读取路径的收口
/// 矩阵——集内放行(直达登录检查)、集外/`..` 逃逸拒绝(先于登录检查)。
/// 独立 mod:与主 tests 的已登录态反着来,未登录态恰好把「守卫放行」的
/// 断言钉在登录检查的业务文案上,无需真网络面。
#[cfg(test)]
mod roots_guard_tests {
    use super::*;
    use std::path::PathBuf;

    /// 守卫测试态:独立临时 home,授权根 = `{home}/inbox`(iOS 形态的
    /// 收件箱注入同款);返回 (state, TempDir 保活)。未登录——守卫放行
    /// 的路径会落到「未登录」业务错,拒绝的路径落到守卫文案。
    async fn state_with_inbox_root() -> (Arc<DaemonState>, tempfile::TempDir) {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("inbox")).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(16);
        #[cfg(windows)]
        let update = std::sync::Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        #[cfg(not(windows))]
        let update = ();
        let state = DaemonState::load(
            home.path(),
            home.path().join("inbox"),
            Some(vec![home.path().join("inbox")]),
            crate::inbox_dest::staging_dir(home.path()),
            // 测试台默认无发布面(桌面;哨兵回退语义)
            false,
            // 测试态无照片桥(R7;照片臂整体不进,行为不变)
            false,
            Default::default(),
            Default::default(),
            crate::ctrl::ctrl_default_tuning(),
            events,
            update,
        )
        .unwrap();
        (Arc::new(state), home)
    }

    /// 集内源放行:守卫直过,落到既有「未登录」业务检查(守卫若误拒,
    /// 文案不会是未登录,本例红)。
    #[tokio::test]
    async fn send_source_inside_root_reaches_login_check() {
        let (state, home) = state_with_inbox_root().await;
        let src = home.path().join("inbox").join("ok.txt");
        std::fs::write(&src, b"x").unwrap();
        let err = state
            .jobs()
            .start_upload(
                &state,
                vec![src],
                "dev-x",
                "/tmp/dest-x",
                Default::default(),
                false,
            )
            .await
            .unwrap_err();
        assert!(err.contains("未登录"), "集内源应过守卫直达登录检查: {err}");
    }

    /// 集外源拒绝:守卫先于登录检查收口(授权集形态下,集外路径即使未
    /// 登录也不泄露校验次序信息——先拒路径)。
    #[tokio::test]
    async fn send_source_outside_root_rejected() {
        let (state, home) = state_with_inbox_root().await;
        let src = home.path().join("evil.txt");
        std::fs::write(&src, b"x").unwrap();
        let err = state
            .jobs()
            .start_upload(
                &state,
                vec![src],
                "dev-x",
                "/tmp/dest-x",
                Default::default(),
                false,
            )
            .await
            .unwrap_err();
        assert!(err.contains("授权"), "集外源应被守卫拒绝: {err}");
    }

    /// `..` 逃逸拒绝:形似集内(`{root}/../evil`)的路径词法规范化后落
    /// 集外,必拒(spec §3 手法:规范化 + 前缀判定,拒绝集外)。
    #[tokio::test]
    async fn send_source_dotdot_escape_rejected() {
        let (state, home) = state_with_inbox_root().await;
        let src: PathBuf = home.path().join("inbox").join("../evil.txt");
        std::fs::write(home.path().join("evil.txt"), b"x").unwrap();
        let err = state
            .jobs()
            .start_upload(
                &state,
                vec![src],
                "dev-x",
                "/tmp/dest-x",
                Default::default(),
                false,
            )
            .await
            .unwrap_err();
        assert!(err.contains("授权"), "`..` 逃逸应被守卫拒绝: {err}");
    }

    // ---------- seek 源桥(V4-1 T8;unix 门——fd 交付面) ----------

    /// 单桥快装:短超时(测试窗)的 SeekBridge + 事件收端句柄。
    #[cfg(unix)]
    fn seek_bridge() -> (Arc<SeekBridge>, tokio::sync::broadcast::Receiver<EventFrame>) {
        let (events, rx) = tokio::sync::broadcast::channel(16);
        (
            Arc::new(SeekBridge::with_timeout(events, Duration::from_millis(200))),
            rx,
        )
    }

    /// open 交付面:登记 → 广播 fs.request_seek(path 全量 vpath)→ 0x0D
    /// 交付 fd → Ok(File);登记先于广播(事件落地即必有等待方)。
    #[cfg(unix)]
    #[tokio::test]
    async fn seek_bridge_open_delivers_fd() {
        let (bridge, mut rx) = seek_bridge();
        let waiter = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/x.bin").await })
        };
        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.method, "fs.request_seek", "事件名钉面(daemon/App 同串)");
        assert_eq!(ev.params["path"], "/收件箱/x.bin");
        let id = ev.params["request_id"].as_u64().unwrap();
        let (pipe_tx, pipe_rx) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(pipe_tx); // 读端作为 fd 交付(seekable 探测归 source 面,桥不管)
        assert!(bridge.deliver(id, pipe_rx.into()), "交付应命中等待方");
        let file = waiter.await.unwrap().expect("交付后 open 应落定");
        let meta = file.metadata().unwrap();
        let _ = meta;
    }

    /// 拒开面(无 fd 的 0x0D):Err 携 App 词面,立即落定不等超时;未知
    /// id(已超时/已交付)拒收 = false。
    #[cfg(unix)]
    #[tokio::test]
    async fn seek_bridge_refuse_and_unknown_id() {
        let (bridge, mut rx) = seek_bridge();
        let wait_refuse = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/x.bin").await })
        };
        let ev = rx.recv().await.unwrap();
        assert!(
            bridge.refuse(ev.params["request_id"].as_u64().unwrap(), "文档不可开"),
            "拒开应命中等待方"
        );
        let err = wait_refuse.await.unwrap().expect_err("拒开必 Err");
        assert!(err.to_string().contains("文档不可开"), "词面透传: {err}");

        // 未知 id:deliver/refuse 都 false(调用方 ack ok:false)
        assert!(!bridge.deliver(9_999, pipe_owned()), "未知 id 拒 fd");
        assert!(!bridge.refuse(9_999, "晚到"), "未知 id 拒拒开");
    }

    /// 超时面:等待窗过即 Err;迟到的 fd 按未知 id 拒(pending 表不积陈项)。
    #[cfg(unix)]
    #[tokio::test]
    async fn seek_bridge_timeout_drops_pending() {
        let (bridge, mut rx) = seek_bridge();
        let wait = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/x.bin").await })
        };
        let ev = rx.recv().await.unwrap();
        let id = ev.params["request_id"].as_u64().unwrap();
        let err = wait.await.unwrap().expect_err("超窗必 Err");
        assert!(err.to_string().contains("超时"), "超时词面: {err}");
        assert!(!bridge.deliver(id, pipe_owned()), "迟到 fd 按未知 id 拒");
    }

    /// 无订阅快失败(照片桥 export 同口径):无 IPC 客户端连着时 open
    /// 立即 Err,不进等待窗(读面即时落导出回退,不挂 10s)。
    #[cfg(unix)]
    #[tokio::test]
    async fn seek_bridge_no_receiver_fails_fast() {
        // `_` 即弃:收端不存活,receiver_count = 0(快败面)
        let (events, _) = tokio::sync::broadcast::channel(16);
        let bridge = Arc::new(SeekBridge::with_timeout(events, Duration::from_millis(200)));
        let err = bridge.open("/收件箱/x.bin").await.expect_err("无订阅必快败");
        assert!(err.to_string().contains("应用未连接"), "快败词面: {err}");
    }

    /// 测试用 pipe fd 工厂。
    #[cfg(unix)]
    fn pipe_owned() -> std::os::fd::OwnedFd {
        let (_tx, rx) = std::os::unix::net::UnixStream::pair().unwrap();
        rx.into()
    }

    // ---------- 缩略图桥(V4-1 T9;unix 门——fdpass 通道面) ----------

    /// 单桥快装:短超时(测试窗)的 ThumbBridge + 事件收端句柄。
    #[cfg(unix)]
    fn thumb_bridge() -> (Arc<ThumbBridge>, tokio::sync::broadcast::Receiver<EventFrame>) {
        let (events, rx) = tokio::sync::broadcast::channel(16);
        (
            Arc::new(ThumbBridge::with_timeout(
                events,
                Duration::from_millis(200),
                std::env::temp_dir(),
            )),
            rx,
        )
    }

    /// open 交付面:登记 → 广播 fs.request_thumb(全量 vpath + w)→ 0x0B
    /// `{ok,path}` 交付路径;登记先于广播(事件落地即必有等待方)。
    #[cfg(unix)]
    #[tokio::test]
    async fn thumb_bridge_open_delivers_path() {
        let (bridge, mut rx) = thumb_bridge();
        let waiter = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/x.jpg", 64).await })
        };
        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.method, "fs.request_thumb", "事件名钉面(daemon/App 同串)");
        assert_eq!(ev.params["path"], "/收件箱/x.jpg");
        assert_eq!(ev.params["w"], 64, "降采样参数原样广播(引擎面已钳制)");
        let id = ev.params["request_id"].as_u64().unwrap();
        assert!(
            bridge.deliver(id, json!({"ok": true, "jpeg_b64": "QUJD", "request_id": id})),
            "交付应命中等待方"
        );
        // field r26f 修3(测试随约):0x0B 内联 jpeg_b64 解码回字节
        let bytes = waiter.await.unwrap().expect("交付后 open 应落定");
        assert_eq!(bytes, b"ABC".to_vec(), "内联 jpeg_b64 = base64 解码字节");

        // legacy path 臂(旧 App 过渡窗,r26f 修3 兼容保留):真临时件读回
        let waiter2 = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/y.jpg", 64).await })
        };
        let ev2 = rx.recv().await.unwrap();
        let id2 = ev2.params["request_id"].as_u64().unwrap();
        // 前缀 fail-closed:legacy path 须落 {home}/thumb-serve(helper 的
        // home = temp_dir)
        let serve = std::env::temp_dir().join("thumb-serve");
        std::fs::create_dir_all(&serve).unwrap();
        let tmp = serve.join(format!("mtdss-thumb-legacy-{id2}.jpg"));
        std::fs::write(&tmp, b"LEGACY").unwrap();
        assert!(
            bridge.deliver(
                id2,
                json!({"ok": true, "path": tmp.to_string_lossy(), "request_id": id2}),
            ),
            "legacy path 交付应命中等待方"
        );
        let bytes2 = waiter2.await.unwrap().expect("legacy path 交付后 open 应落定");
        assert_eq!(bytes2, b"LEGACY".to_vec(), "legacy path = 文件读回字节");
        let _ = std::fs::remove_file(&tmp);
    }

    /// 拒答面(无 path 的 0x0B):Err 携 App 词面,立即落定不等超时;未知
    /// id(已超时/已应答)拒收 = false。
    #[cfg(unix)]
    #[tokio::test]
    async fn thumb_bridge_refuse_and_unknown_id() {
        let (bridge, mut rx) = thumb_bridge();
        let waiter = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/x.jpg", 64).await })
        };
        let ev = rx.recv().await.unwrap();
        let id = ev.params["request_id"].as_u64().unwrap();
        assert!(
            bridge.deliver(id, json!({"error": "无法解码", "ok": false, "request_id": id})),
            "拒答应命中等待方"
        );
        let err = waiter.await.unwrap().expect_err("拒答必 Err");
        assert!(err.contains("无法解码"), "词面透传: {err}");

        // 未知 id:deliver = false(调用方 ack ok:false)
        assert!(!bridge.deliver(9_999, json!({"ok": true, "path": "/x", "request_id": 9999})), "未知 id 拒");
    }

    /// 应答畸形(ok 缺 / path 缺)= Err 交付(桥异常词面,坏形不炸桥)。
    #[cfg(unix)]
    #[tokio::test]
    async fn thumb_bridge_malformed_reply_is_err() {
        let (bridge, mut rx) = thumb_bridge();
        let w1 = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/a.jpg", 64).await })
        };
        let ev = rx.recv().await.unwrap();
        let id = ev.params["request_id"].as_u64().unwrap();
        assert!(bridge.deliver(id, json!({"request_id": id})), "畸形一交付");
        let err = w1.await.unwrap().expect_err("缺 ok 必 Err");
        assert!(err.contains("缺 ok"), "桥异常词面: {err}");

        let w2 = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/b.jpg", 64).await })
        };
        let ev = rx.recv().await.unwrap();
        let id = ev.params["request_id"].as_u64().unwrap();
        assert!(bridge.deliver(id, json!({"ok": true, "request_id": id})), "畸形二交付");
        let err = w2.await.unwrap().expect_err("缺载荷必 Err");
        assert!(err.contains("缺 jpeg_b64/path"), "桥异常词面(r26f 修3 后约): {err}");
    }

    /// 超时面:等待窗过即 Err;迟到的应答按未知 id 拒(pending 表不积陈项)。
    #[cfg(unix)]
    #[tokio::test]
    async fn thumb_bridge_timeout_drops_pending() {
        let (bridge, mut rx) = thumb_bridge();
        let waiter = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/x.jpg", 64).await })
        };
        let ev = rx.recv().await.unwrap();
        let id = ev.params["request_id"].as_u64().unwrap();
        let err = waiter.await.unwrap().expect_err("超窗必 Err");
        assert!(err.contains("超时"), "超时词面: {err}");
        assert!(
            !bridge.deliver(id, json!({"ok": true, "path": "/x", "request_id": id})),
            "迟到应答按未知 id 拒"
        );
    }

    /// 无订阅快失败(SeekBridge/照片桥同口径):无 IPC 客户端连着时 open
    /// 立即 Err,不进等待窗(引擎面即时落回退,不挂 10s)。
    #[cfg(unix)]
    #[tokio::test]
    async fn thumb_bridge_no_receiver_fails_fast() {
        // `_` 即弃:收端不存活,receiver_count = 0(快败面)
        let (events, _) = tokio::sync::broadcast::channel(16);
        let bridge = Arc::new(ThumbBridge::with_timeout(
            events,
            Duration::from_millis(200),
            std::env::temp_dir(),
        ));
        let err = bridge.open("/收件箱/x.jpg", 64).await.expect_err("无订阅必快败");
        assert!(err.contains("应用未连接"), "快败词面: {err}");
    }

    // ---------- 转码控制桥(V4-1 T13;unix 门——fdpass 通道面) ----------

    /// 单桥快装:短超时(测试窗)的 RenditionBridge + 事件收端句柄。
    #[cfg(unix)]
    fn rendition_bridge() -> (Arc<RenditionBridge>, tokio::sync::broadcast::Receiver<EventFrame>) {
        let (events, rx) = tokio::sync::broadcast::channel(16);
        (
            Arc::new(RenditionBridge::with_timeout(events, Duration::from_millis(500))),
            rx,
        )
    }

    /// open 交付面:登记 → 广播 fs.rendition_open(vpath + start_at 原样)
    /// → 0x0C `{ok,request_id}` 回执 → Ok(session = request_id);段回告
    /// `{index,ok,path}` 记账按会话可查。
    #[cfg(unix)]
    #[tokio::test]
    async fn rendition_bridge_open_delivers_ack_and_segments() {
        let (bridge, mut rx) = rendition_bridge();
        let waiter = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/movie.mp4", 12_345).await })
        };
        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.method, "fs.rendition_open", "事件名钉面(daemon/App 同串)");
        assert_eq!(ev.params["path"], "/收件箱/movie.mp4");
        assert_eq!(ev.params["start_at"], 12_345, "起点毫秒原样广播(seek=重开会话原料)");
        let id = ev.params["request_id"].as_u64().unwrap();
        assert!(
            bridge.deliver(id, &json!({ "ok": true, "request_id": id })),
            "回执应命中等待方"
        );
        let (session, duration) = waiter.await.unwrap().expect("回执后 open 应落定");
        assert_eq!(session, id, "会话键 = open 的 request_id");
        assert_eq!(duration, 0, "缺省 duration_ms = 0(旧 App 形)");

        // r29:回执携 duration_ms → open 返回元组右值
        {
            let w2 = {
                let bridge = bridge.clone();
                tokio::spawn(async move { bridge.open("/收件箱/m2.mp4", 0).await })
            };
            let ev2 = rx.recv().await.unwrap();
            let id2 = ev2.params["request_id"].as_u64().unwrap();
            assert!(
                bridge.deliver(
                    id2,
                    &json!({ "duration_ms": 26_000, "ok": true, "request_id": id2 }),
                ),
                "携时长回执应受理"
            );
            let (s2, d2) = w2.await.unwrap().expect("携时长 open 落定");
            assert_eq!((s2, d2), (id2, 26_000), "duration_ms 透传");
        }

        // 段回告记账(index 0 = init,T12 段序)
        assert!(
            bridge.deliver(session, &json!({ "index": 0, "ok": true, "path": "/t/s/0.m4s", "request_id": session })),
            "段回告应受理"
        );
        assert!(
            bridge.deliver(session, &json!({ "index": 1, "ok": true, "path": "/t/s/1.m4s", "request_id": session })),
            "段回告应受理"
        );
        assert_eq!(
            bridge.segment_path(session, 0),
            Some(std::path::PathBuf::from("/t/s/0.m4s")),
            "init 段路径在册"
        );
        assert!(bridge.segment_path(session, 1).is_some(), "内容段路径在册");
        assert_eq!(bridge.segment_path(session, 2), None, "未回告段不在册");

        // field 修(0x0C eof 形):管线自然完毕通知 → 会话完毕面;越界段
        // 此后由 AndroidTranscoder 判段越界(非未就绪);未知会话 eof 拒
        assert!(!bridge.is_complete(session), "完毕前 false");
        assert!(
            bridge.deliver(session, &json!({ "eof": true, "ok": true, "request_id": session })),
            "eof 通知应受理(会话在册)"
        );
        assert!(bridge.is_complete(session), "eof 后会话完毕");
        assert!(
            !bridge.deliver(9_876, &json!({ "eof": true, "ok": true, "request_id": 9876 })),
            "未知会话 eof 拒"
        );
    }

    /// 拒答/超时面:0x0C ok:false(App 词面)在待答窗内 = open Err 透传;
    /// 超窗即 Err,迟到的回执/段帧按未知 id/session 拒(deliver = false)。
    #[cfg(unix)]
    #[tokio::test]
    async fn rendition_bridge_refuse_timeout_and_unknown() {
        let (bridge, mut rx) = rendition_bridge();
        let wait_refuse = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/movie.mp4", 0).await })
        };
        let ev = rx.recv().await.unwrap();
        let id = ev.params["request_id"].as_u64().unwrap();
        assert!(
            bridge.deliver(id, &json!({ "error": "无此相册", "ok": false, "request_id": id })),
            "拒答应命中等待方"
        );
        let err = wait_refuse.await.unwrap().expect_err("拒答必 Err");
        assert!(err.contains("无此相册"), "词面透传: {err}");

        // 超时面(注入 500ms 窗)
        let wait_timeout = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/movie.mp4", 0).await })
        };
        let ev = rx.recv().await.unwrap();
        let id2 = ev.params["request_id"].as_u64().unwrap();
        let err = wait_timeout.await.unwrap().expect_err("超窗必 Err");
        assert!(err.contains("超时"), "超时词面: {err}");
        assert!(
            !bridge.deliver(id2, &json!({ "ok": true, "request_id": id2 })),
            "迟到回执按未知 id 拒"
        );
        assert!(
            !bridge.deliver(id2, &json!({ "index": 0, "ok": true, "path": "/x", "request_id": id2 })),
            "迟到段帧按未知会话记账拒收(ack ok:false 面)"
        );
    }

    /// 管线失败标记:ok:false 在 open 待答窗外 = 失败标记(session =
    /// request_id),failure() 可查;畸形帧(缺 ok)= 拒收不标记。
    #[cfg(unix)]
    #[tokio::test]
    async fn rendition_bridge_failure_marks_session() {
        let (bridge, mut rx) = rendition_bridge();
        let waiter = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/movie.mp4", 0).await })
        };
        let ev = rx.recv().await.unwrap();
        let id = ev.params["request_id"].as_u64().unwrap();
        assert!(bridge.deliver(id, &json!({ "ok": true, "request_id": id })));
        let (session, _duration) = waiter.await.unwrap().unwrap();

        assert!(bridge.failure(session).is_none(), "受理时无失败标记");
        assert!(
            bridge.deliver(session, &json!({ "error": "编码器失败", "ok": false, "request_id": session })),
            "管线失败帧受理(打标记)"
        );
        assert_eq!(
            bridge.failure(session).as_deref(),
            Some("编码器失败"),
            "失败标记 = App 词面"
        );
        // 畸形帧(缺 ok):拒收,不打标记不清账
        assert!(!bridge.deliver(session, &json!({ "index": 0, "request_id": session })), "缺 ok 拒收");
        assert_eq!(
            bridge.segment_records(),
            0,
            "畸形帧不改记账面"
        );
    }

    /// cancel 面(发后即忘):广播 fs.rendition_cancel {request_id, session}
    /// + 摘该会话段记账/失败标记;未知 session 幂等照成(无记账可摘)。
    #[cfg(unix)]
    #[tokio::test]
    async fn rendition_bridge_cancel_broadcasts_and_prunes() {
        let (bridge, mut rx) = rendition_bridge();
        let waiter = {
            let bridge = bridge.clone();
            tokio::spawn(async move { bridge.open("/收件箱/movie.mp4", 0).await })
        };
        let ev = rx.recv().await.unwrap();
        let id = ev.params["request_id"].as_u64().unwrap();
        assert!(bridge.deliver(id, &json!({ "ok": true, "request_id": id })));
        let (session, _duration) = waiter.await.unwrap().unwrap();
        assert!(
            bridge.deliver(session, &json!({ "index": 0, "ok": true, "path": "/t/0.m4s", "request_id": session })),
            "段回告在册"
        );
        assert!(
            bridge.deliver(session, &json!({ "error": "坏", "ok": false, "request_id": session })),
            "失败标记在场"
        );

        bridge.cancel(session);
        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.method, "fs.rendition_cancel", "取消事件名钉面");
        assert_eq!(ev.params["session"], session, "会话键原样回传(App 侧路由)");
        assert_eq!(bridge.segment_path(session, 0), None, "cancel 摘段记账");
        assert_eq!(bridge.failure(session), None, "cancel 摘失败标记");
        assert_eq!(bridge.segment_records(), 0, "无孤儿记账残留");
    }

    /// 无订阅快失败(SeekBridge/ThumbBridge 同口径):无 IPC 客户端连着时
    /// open 立即 Err(工厂落 None → unsupported → 查看端回退原流)。
    #[cfg(unix)]
    #[tokio::test]
    async fn rendition_bridge_no_receiver_fails_fast() {
        // `_` 即弃:收端不存活,receiver_count = 0(快败面)
        let (events, _) = tokio::sync::broadcast::channel(16);
        let bridge = Arc::new(RenditionBridge::with_timeout(events, Duration::from_millis(200)));
        let err = bridge
            .open("/收件箱/movie.mp4", 0)
            .await
            .expect_err("无订阅必快败");
        assert!(err.contains("应用未连接"), "快败词面: {err}");
    }
}
