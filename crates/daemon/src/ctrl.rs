//! 控制通道(发起端连接池 + 响应端常驻循环,Task 4/M3b)。
//!
//! 远程浏览与操作(list/stat/delete/move/copy)走与传输面同一套信令枢纽
//! 与打洞原语,只是消息语义换成 CtrlConnect/CtrlAccept(与
//! ConnectRequest/ConnectAccept 平行的变体,常驻接收按变体过滤,互不
//! 串扰)与会话内 QUIC 请求-响应
//! (`transport::ctrl::send_request/serve_conn`,每请求一条独立双向流)。
//!
//! V3-5 Stage B(传输复用,连接级 mux 协商):新新对端的池内**直连**走
//! 流类型标签——CtrlConnect 携 mux:true、CtrlAccept 解对端应答位
//! (proto3 只增不改号,旧端互通无感);入池位与发送位 = 协商位 ∧ 直连
//! ([`pool_mux`]/[`request_send_mode`],中继兜底连接恒裸——响应端中继
//! 臂是裸 serve,发 tagged 即互破)。serve 挂载点三处(request 收口/
//! ensure_warm/respond_session 含 decline 臂)统一 [`serve_pooled`] 分流:
//! mux 直连走 `mux::serve_conn_mux` 标签分派(TAG_TRANSFER 臂 T4 接管),
//! 旧端条目/中继连接照旧裸 serve_conn,帧格式逐字节不变。
//!
//! 发起端([`CtrlPool`]):本机请求短路 core fs 直调(fs 调用一律经
//! [`blocking_fs`] 落阻塞线程池——std-fs 的根卷枚举/整树复制/回收删除是
//! 毫秒~秒级阻塞调用,直跑会占死异步 worker,M3b 携带债随本任务清偿);
//! 目录快照离线预检先于任何打洞(快速失败 code 3);per-device 单飞锁让
//! 并发首查不双打洞(不同设备互不阻塞);连接缓存按 `conn.closed()` 惰性
//! 驱逐(15s keep-alive 保活直连,[`ctrl_default_tuning`] 60s 空闲上界
//! 治理静默死链),请求级失败按 [`request_failure_action`](活性 ∨ presence
//! 双缝合成 [`classify_failure`],spec §3.1(6)):
//! 请求超时不拆暖连接(错误照常上抛,15s 请求上界本就是给慢盘大目录枚举
//! 的余量,超时拆连会把两端长连同时拆掉),仅连接级死亡(或对端已离线的
//! 池内僵尸)才驱逐后整程重试
//! 恰一次;**验证缝**(V3-5 回归修复,spec §3.1(6) presence 缝盲区的补口):
//! 复用连接超时且对端在线时另打新连接重发恰一次自证——答上即旧条目系对
//! 端重启/中继巡杀遗物,驱旧换新;重发也超时即慢盘真超时,上抛原始错误、
//! 暖连接不动;重拨即败即上抛拨号新错误(中继终局文案/punch 诊断如实显
//! 形)。
//! 登出时 [`CtrlPool::reset`] 清池拆卸
//! (连接显式 close,对端即刻见关)。端点随连接一并入池(条目持锚)。
//! V3-5 起入池连接**双职责**:发起端对新打的直连挂分离 serve 任务
//! (spec §3.1(3)「单侧主动即暖双方」的另一半——对端暖池命中后反向
//! 浏览免打洞,反向请求由本端 serve 应答);驱逐/登出显式 close 恢复
//! 「驱逐=连接关」确定性(serve 任务持克隆,条目 drop 不再是末柄)。
//!
//! 响应端([`responder_loop`]):常驻消费枢纽的 CtrlConnect 定向通道
//! (随代际安装即存在,取件晚于上线的窗口里来件在缓冲排队),每条
//! CtrlConnect(按 sid 去重,重发噪声不重复起会话)spawn 一个会话任务
//! (多会话并发互不拖累);会话按对端来的方向天然定为响应侧,编舞按
//! brief 钉的顺序:CtrlAccept → 双方各自建端点 → 互发 Candidates →
//! punch → serve_conn(V3-5 起直连响应**入池**:[`CtrlPool::warm_insert`]
//! 留活弃新——池内已有该对端活连接则保留现有,当次连接限时服务窗后关,
//! 单侧主动即暖双方;中继连接照旧不入池,60s 空闲自灭防配额吃穿)。请求
//! 分发([`handle_ctrl_request`],async handler)
//! 把 List/Stat/Delete/Move/Copy 映射 core fs(fs 调用一律 spawn_blocking
//! 见上),version 不符回 UNSUPPORTED_VERSION,FsError 原码透传(截断
//! 标志原样携带,批量逐条失败表随响应携带);CleanupOutbox(v2-P2
//! spec §5.3)在 dir 同口径校验后跑 `intake::cleanup_rels` 清对端隐藏区。
//!
//! v2-P1c 第二刀:两处打洞点位([`CtrlPool::dial_session`] 发起方与
//! [`respond_session`] 响应方)的 punch 段均接入 connect-with-fallback
//! (与传输面同参同错误映射)——直连穷尽且中继资格在手时自动走服务端
//! 中继,ctrl 通道全 RPC 面随 [`CtrlPool::request`] 获得兜底;V3-5 起同一
//! 发起方编舞收敛于 [`CtrlPool::dial_session`] 并带 direct-only 变体
//! ([`punch_selector`]):预热路径只直连,打不通即失败,不烧服务端中继
//! (spec V3-5 §3.1(4))。

use crate::fallback::{self, FallbackErr, FallbackRole, RelayPurpose};
use crate::flow;
use crate::hub::wait_signal;
use crate::jobs::check_policy_limits;
use crate::state::DaemonState;
use ed25519_dalek::VerifyingKey;
use mtdss_core::signaling::envelope::{seal, SignalBody};
use mtdss_core::transport::ctrl::{
    send_request, send_request_streaming, send_request_streaming_tagged, send_request_tagged,
    serve_conn, CtrlStreamOutcome,
};
use mtdss_core::transport::punch;
use mtdss_proto::ctrl::{CtrlRequest, CtrlResponse};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// ctrl 直连默认调优(V3-5 调优值化):15s QUIC keep-alive PING 保池内
/// 空闲连接长活(每次冷浏览不再重打洞),60s 空闲上界降格为纯死链检测
/// (心跳在喂,正常永不触达),MTU 1452 直连安全值。`pub` 供 lib 装配与
/// flow 的 env 推导共用;数值可经 env 旋钮族实机调(`MTDSS_TEST_CTRL_*`,
/// 见 flow)。
pub const fn ctrl_default_tuning() -> mtdss_core::transport::endpoint::TransportTuning {
    mtdss_core::transport::endpoint::TransportTuning {
        keep_alive_interval: Some(Duration::from_secs(15)),
        max_idle_timeout: Duration::from_secs(60),
        max_mtu: 1452,
    }
}

/// ctrl 中继路径调优:绝不心跳保活(keep-alive None——中继会话吃服务器
/// 配额,PING 帧整报文计费[QuotaLedger 整报含头双向同价]),复用窗=空闲窗
/// (用户裁定 2026-11-15:60s 太短,浏览对端时进目录频繁重付全套建连;
/// 300s 窗内池命中即复用零重建,超窗静默一次重付属设计语义)。服务端
/// ctrl 面会话回收同步 360s(>客户端窗,保证客户端活连接恒有活会话;
/// 旧服务端 120s 窗=退化为今行为,notify 后干净重拨,部署序容忍)。
/// MTU 1400 中继线路界。
/// fallback 的 relay_dial 以本值整份覆写互拨调优(端点+拨号双保险)。
pub const fn ctrl_relay_tuning() -> mtdss_core::transport::endpoint::TransportTuning {
    mtdss_core::transport::endpoint::TransportTuning {
        keep_alive_interval: None,
        max_idle_timeout: Duration::from_secs(300),
        max_mtu: 1400,
    }
}

/// 发起端单次 ctrl 请求-响应往返上界(打洞已另算;覆盖慢盘大目录枚举的
/// 合理余量,对端死链靠 QUIC 连接关闭/超时显形)。
const CTRL_SEND_TIMEOUT: Duration = Duration::from_secs(15);
/// **池命中臂**的请求预算(V3-5 实机场发现①修复,2026-11-10):暖连接上的
/// 请求正常是亚秒级(实机两万项目录枚举 338ms,15 倍余量);静默 1-2 分钟后
/// 中间网络设备静默掐 UDP 流,首请求落在僵尸/冷路径上时烧满 15s 才触发验证
/// 重拨,首击体感 ~20s。收到 5s:5s 无应答即判异常进验证缝(拨号包本身是
/// 路径探针,新连接秒通)——僵尸烧与冷路径重传两模式的首击代价都收敛到
/// ~5s+拨号。新拨臂与验证缝重发维持 15s(慢盘大目录首列的余量归它们)。
const POOL_HIT_SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// 预览流**建立期**总闸(V4-1b T6,建票票源 r70g follow-up):远端读
/// (preview_read_range/rendition open)的拨号+首帧 setup 段全程 ≤20s——
/// 拨号链各段有界(REST 15s + CtrlAccept 3×2.5s + 打洞 10s + 中继兜底
/// 链)但无总闸,端网 churn 下段间叠加可 >40s,客户端(安卓 45s 取数看
/// 门狗)才兜住 = 引擎先败面缺位。总闸只罩 outcome 返回前,**流本体消费
/// 不在窗内**(慢流/慢盘大段不受掐);照片 list 走 `request` 面非本缝,
/// photo_list_budget 300s 分档面不受影响。锚测试 `preview_setup_budget_...`。
pub(crate) const PREVIEW_SETUP_BUDGET: Duration = Duration::from_secs(20);
/// 建立期超界稳定词(客户端错误面直显;勿与既有词共形)。
const PREVIEW_SETUP_TIMEOUT_WORD: &str = "预览通道建立超界";

/// r67 #6:照片虚拟根 list 请求的池命中预算——[/照片图库] 首段 = 300s
/// (照片桥大列表,与 photo.rs LIST_TIMEOUT 同口径),其余 5s 快检不变。
fn photo_list_budget(req: &CtrlRequest) -> Duration {
    use mtdss_proto::ctrl::ctrl_request::Body as Req;
    if let Some(Req::List(l)) = req.body.as_ref() {
        if l.path.starts_with(crate::photo::PHOTO_ROOT) {
            return Duration::from_secs(300);
        }
    }
    POOL_HIT_SEND_TIMEOUT
}

/// CtrlAccept 单次等待窗口:CtrlConnect 本身已由枢纽定向通道保帧(随代际
/// 安装即存在,不存在「订阅前丢弃」窗),但响应端会话任务仍可能有启动
/// 开销(身份加载/目录缓存未命中),Accept 晚到时发起端短窗重发同一
/// CtrlConnect 兜底——任一次等到即过,多余会话随 ctrl 调优空闲上界
/// 自灭(见 [`respond_session`] 注)。
const CTRL_ACCEPT_WINDOW: Duration = Duration::from_millis(2500);
/// CtrlAccept 重发上限(同一会话 id;总预算 3×2.5s ≈ 8s,与请求级 15s
/// 上界相加仍满足被杀对端场景 ≤30s 的有界失败约束;第二刀兜底接入后整程
/// 最坏上界再叠直连 10s + 分配 10s + 互拨 10s,值均不动)。
const CTRL_ACCEPT_ATTEMPTS: u32 = 3;
/// CtrlAccept 重发间隔(窗口之间的小歇,给响应端留建端点的时间)。
const CTRL_ACCEPT_RETRY_PACE: Duration = Duration::from_millis(400);

/// ctrl 打洞参数(与传输面同规格:budget 10s / 握手 2s,调优按调用面:
/// 发起端取池字段,响应端取响应方池)。
fn ctrl_punch(tuning: mtdss_core::transport::endpoint::TransportTuning) -> punch::PunchConfig {
    punch::PunchConfig {
        budget: Duration::from_secs(10),
        handshake_timeout: Duration::from_secs(2),
        tuning,
    }
}

/// 控制通道错误。RPC 面的码位映射见 [`CtrlErr::rpc`](对端 FsError 的
/// 「远端: 」前缀也收口在那,本枚举只存原文)。
#[derive(Debug)]
pub(crate) enum CtrlErr {
    /// 对端离线(目录快照 online=false/无快照)→ RPC code 3。
    PeerOffline(String),
    /// 打洞失败(punch_err 诊断全文,含本侧 NAT 标签)→ code 1。
    Punch(String),
    /// 对端 FsError(CtrlError 透传;code 即 fs 稳定码)→ code 1。
    Peer { code: String, message: String },
    /// 信令等待/请求往返超时 → code 1。
    Timeout(String),
    /// 其余本地错误 → code 1。
    Internal(String),
}

impl CtrlErr {
    /// RPC 映射(占位契约,Task 5 沿用):离线 code 3;其余 code 1;对端
    /// 错误格式「远端: {code} {message}」,本地错误诊断全文透传。
    pub(crate) fn rpc(&self) -> (i64, String) {
        const RPC_PEER_OFFLINE: i64 = 3;
        match self {
            CtrlErr::PeerOffline(m) => (RPC_PEER_OFFLINE, m.clone()),
            CtrlErr::Peer { code, message } => (1, format!("远端: {code} {message}")),
            CtrlErr::Punch(m) | CtrlErr::Timeout(m) | CtrlErr::Internal(m) => (1, m.clone()),
        }
    }

    /// 稳定码投影(V4-1 T12,查看端装配的消费面):对端 CtrlError 的
    /// 稳定词原样透传(unsupported → 回退原流+海报;NOT_FOUND → 会话
    /// 重开/段尽探测);本地臂按类归词(离线/超时/本地)。与 rpc() 并列:
    /// rpc 面向 UI 错误码,本面向机器可判的稳定词分流。消费面 =
    /// rendition 查看端装配(T15 生产臂挂入;本任务测试面已消费)。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn stable(&self) -> (String, String) {
        match self {
            CtrlErr::Peer { code, message } => (code.clone(), message.clone()),
            CtrlErr::PeerOffline(m) => ("peer_offline".into(), m.clone()),
            CtrlErr::Punch(m) | CtrlErr::Timeout(m) => ("timeout".into(), m.clone()),
            CtrlErr::Internal(m) => ("INTERNAL".into(), m.clone()),
        }
    }
}

// ---------- 发起端连接池 ----------

/// 本机保留别名(api `list`/`stat`/`delete` 的 `device` 参数取此值即视为
/// 本机,无需会话):未登录时本机 device_id 不存在(state.self_device_id
/// 为 None),iOS 未登录收件箱浏览(T13b 修#4)以 `device="self"` 走本机
/// 短路。真实 device_id 是服务器侧 SHA-256 十六进制前缀(32 位十六进制),
/// 与保留字无撞面;已登录时真实 id 短路语义不变。仅浏览/本机删三臂收口
/// (move/copy/orchestrate 留真实 id 面——iOS 本地浏览动作集只有查看与删)。
pub(crate) const SELF_DEVICE_ALIAS: &str = "self";

/// 本机判定:保留别名或已登录的真实 device_id。
pub(crate) fn is_self(state: &DaemonState, device: &str) -> bool {
    device == SELF_DEVICE_ALIAS || state.self_device_id().as_deref() == Some(device)
}

/// 互拨段形态(V3-5 direct-only 变体的分流判定):[`CtrlPool::dial_session`]
/// 按调用场景在「connect-with-fallback」与「纯直连」之间二选一。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PunchMode {
    /// connect_with_fallback(现状语义:直连穷尽且中继资格在手走服务端
    /// 中继;请求路径)。
    WithFallback,
    /// punch_connect 纯直连,失败即失败——预热 direct-only 变体(spec
    /// V3-5 §3.1(4):warm 打不通即失败进冷却,不烧服务端中继)。
    DirectOnly,
}

/// 互拨段选择器(纯函数,单测 [`tests::punch_selector_pins_both_arms`] 钉
/// 两臂):allow_relay=true → WithFallback(请求路径行为不变),false →
/// DirectOnly(预热路径绝不烧服务端中继)。
fn punch_selector(allow_relay: bool) -> PunchMode {
    if allow_relay {
        PunchMode::WithFallback
    } else {
        PunchMode::DirectOnly
    }
}

/// 入池 mux 位合成式(V3-5 Stage B T3,纯函数,单测
/// [`tests::pooled_mux_flag_requires_direct`] 钉穷举四组合,Review Focus
/// 1):**协商位 ∧ 直连**——协商成功(mux 新端互认)但走中继兜底的连接
/// 绝不入标签模式:中继臂 serve 是裸 serve_conn(不入池、无心跳 60s 自
/// 灭),发起端若按协商位发 tagged 帧,对端裸 serve 把标签字节当长度前缀
/// 读,互破。`negotiated` = 对端 CtrlAccept.mux(旧端 proto3 缺省 false);
/// `relay_is_some` = 本次互拨的中继标记。
fn pool_mux(negotiated: bool, relay_is_some: bool) -> bool {
    negotiated && !relay_is_some
}

/// 请求发送模式判定(纯函数,单测
/// [`tests::request_send_mode_pins_tagged_only_for_direct_mux`] 钉两臂):
/// true = [`send_request_tagged`](池内 mux 直连上的标签模式),false = 裸
/// [`send_request`](中继连接、旧端条目——接收端都是裸 serve)。request()
/// 三处发送点(池命中臂按条目位、新拨/验证缝重发按 dial_session 返回的
/// 协商位)统一过本缝,不 inline 复制——判定与 [`pool_mux`] 同式但语义
/// 各别:前者算入池存储位,后者算当次发送位(新拨臂在入池前就要先选)。
fn request_send_mode(mux: bool, relay_is_some: bool) -> bool {
    mux && !relay_is_some
}

/// 请求失败语义的两种处置(V3-5 Task 4,spec §3.1(6)):超时不拆暖连接,
/// 仅连接级死亡才驱逐重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureAction {
    /// 连接仍活:请求失败(典型 = 15s 请求上界,慢盘大目录枚举的余量耗尽)
    /// 不拆连接——错误照常上抛,暖连接留池继续服务后续请求。
    Surface,
    /// 连接已死(连接级错误):驱逐后整程重试恰一次(现状契约)。
    EvictAndRetry,
}

/// 失败分派基础缝(单测 `request_timeout_keeps_warm_conn` 钉两臂):
/// send_request 失败后连接活性复查 `conn_alive_after` → 活 =
/// [`FailureAction::Surface`] 不拆;死 = [`FailureAction::EvictAndRetry`]。
/// request() 经上层合成缝 [`request_failure_action`] 消费本函数(活性 ∨
/// presence 双缝合成),不 inline 复制策略——请求超时拆暖连接会把两端长连
/// 同时拆掉,而 15s [`CTRL_SEND_TIMEOUT`] 本就是给慢盘大目录枚举的余量
/// (spec §3.1(6))。
fn classify_failure(conn_alive_after: bool) -> FailureAction {
    if conn_alive_after {
        FailureAction::Surface
    } else {
        FailureAction::EvictAndRetry
    }
}

/// 请求失败处置(request() 两臂共用的分派缝,spec §3.1(6)):在
/// [`classify_failure`] 的连接活性缝之上叠加**对端 presence 缝**。连接死
/// 或对端快照已离线 → 恒 [`FailureAction::EvictAndRetry`];连接活且对端
/// 在线 → [`FailureAction::Surface`]。
///
/// presence 缝为何必要:quinn 对 UDP 静默死亡无感知(Windows 的
/// WSAECONNRESET/ICMP 不可达被 quinn-udp 吞掉;idle 计时只在**收包**时
/// 重置,本端 keep-alive 心跳是发包,救不了对端死透的连接),对端被杀/
/// 挂起后 `conn_alive` 在最长一个空闲周期(60s)内恒真。此窗内的请求失败
/// 是纯请求超时,若按活性单缝判 Surface,池内僵尸常驻,后续每笔浏览都
/// 烧满 15s——硬杀 e2e 的「重启复通」段正是被它打穿。对端离线时其端早已
/// 不存在,「拆暖连接拆掉两端长连」的前提不成立,驱逐+重打恰一次才能
/// 快速显形(评审重点 5「池内僵尸必须快速显形而非挂满 15s」;离线快照
/// 随 presence 广播就地翻转,秒级,远快于 15s 请求窗)。
fn request_failure_action(conn_alive_after: bool, peer_online: bool) -> FailureAction {
    if conn_alive_after && peer_online {
        classify_failure(true)
    } else {
        classify_failure(false)
    }
}

/// 池命中发送臂归返面(V4-1 field-fix):[`PooledSend::Done`] = 本臂收口
/// (应答或终错);[`PooledSend::Evicted`] = 死条目已驱逐,调用方落整程拨号
/// 臂(恰一次)。
enum PooledSend {
    Done(Result<CtrlResponse, CtrlErr>),
    Evicted,
}

/// decline 限时服务默认窗(V3-5 全局约束钉死值):respond_session 的直连
/// 入池被「留活弃新」拒绝时,当次连接继续服务在途请求的窗口,窗到即连
/// 同端点一并关闭。常量是文档锚;进程内生效值经 [`warm_decline_grace`]
/// (env 注入缝)读定。
pub(crate) const WARM_DECLINE_GRACE: Duration = Duration::from_secs(90);

/// decline 限时窗的进程内生效值(env 注入缝,`MTDSS_TEST_*` 家族口径,
/// OnceLock 一次读定):`MTDSS_TEST_DECLINE_GRACE_MS` = 毫秒值(e2e 注入
/// 小值,不真等 90s)。缺失 → 钉死默认;非法(非数字/空串)→ warn 保持
/// 默认(沿 [`flow::apply_test_env`] 房风;`0` 合法——窗到即关语义自洽,
/// 无 quinn 断言面)。映射纯函数 [`warm_decline_grace_from`] 单测钉三臂。
fn warm_decline_grace() -> Duration {
    static CACHE: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| warm_decline_grace_from(|k| std::env::var(k).ok()))
}

/// 限时窗映射纯函数(`get` 注入缝,单测同款房风):见 [`warm_decline_grace`]。
fn warm_decline_grace_from(get: impl Fn(&str) -> Option<String>) -> Duration {
    match get("MTDSS_TEST_DECLINE_GRACE_MS") {
        None => WARM_DECLINE_GRACE,
        Some(raw) => match raw.parse::<u64>() {
            Ok(ms) => Duration::from_millis(ms),
            Err(_) => {
                tracing::warn!("ignored invalid MTDSS_TEST_DECLINE_GRACE_MS={raw:?} (keep default)");
                WARM_DECLINE_GRACE
            }
        },
    }
}

/// 池条目:连接 + 保活锚 + 中继标记 + mux 位。quinn 端点必须随连接一并存活
/// (条目出池两端齐落,连接关闭对端必见——只随条目入池/出池,永不单独
/// 读取)。`relay` 为 V3-5 T3 的池化分流标记:`None` = 直连(暖池 +
/// 心跳常驻),`Some` = 中继路径(无心跳 60s 空闲自灭,任务 6/7 传输
/// 复用按标记消费;响应端中继连接照旧不入池)。`mux` 为 V3-5 Stage B
/// 的流标签模式位(入池位 = 协商位 ∧ 直连,合成式 [`pool_mux`]):
/// true = 该条目上的请求走 [`send_request_tagged`],本端 serve 走
/// `mux::serve_conn_mux`(首字节 TAG_CTRL 分派);false = 裸帧(旧端
/// 条目/中继条目,逐字节不变)。
#[derive(Clone)]
struct PooledConn {
    _keep: quinn::Endpoint,
    conn: quinn::Connection,
    relay: Option<fallback::RelayPath>,
    mux: bool,
}

/// 发起端连接池:per-device 单飞锁 + 连接缓存 + 本池 ctrl 传输调优。
pub(crate) struct CtrlPool {
    /// per-device 单飞锁(**拨号+入池段**串行:并发首查不双打洞;不同设备
    /// 互不阻塞——锁 Arc 在 std 锁内取出,await 期间绝不持 std 锁;V4-1
    /// field-fix 起发送与应答等待不经本锁,慢应答不得占死同设备交互面)。
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// per-device 传输占用闸(V3-5 Stage B,spec §3.2 单连接单活跃传输轮
    /// 的发送端 try-lock;T5 消费):与 `locks` **分表**——传输占用不阻塞
    /// 浏览/打洞单飞。try_lock 不等待,占用即回 None 由调用方回退打洞。
    xfer_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// per-device 连接缓存(端点随连接一并保活,见 [`PooledConn`])。
    conns: Mutex<HashMap<String, PooledConn>>,
    /// ctrl 直连调优(V3-5 值化):默认 [`ctrl_default_tuning`](15s 心跳),
    /// DaemonOpts.ctrl_tuning 可注入改值(测试);打洞端点与互拨 PunchConfig
    /// 均取此值,中继兜底段由 fallback 整份换 [`ctrl_relay_tuning`]。
    tuning: mtdss_core::transport::endpoint::TransportTuning,
    /// 打洞编舞计数(`dial_session` 每进一次 +1;池命中/本机短路不计):
    /// 诊断与测试直驱面后端([`crate::Daemon::ctrl_dial_count`] 透传)——
    /// V3-5 验收线 2 的「空闲不重打」e2e 以两次浏览间计数不变为证
    /// (keep-alive 保活 ⟹ 池命中零打洞)。生产面暂无消费;Relaxed 计数
    /// 廉价,不进任何判定路径。
    dial_count: std::sync::atomic::AtomicU64,
    /// 拨号挂死注入(V4-1b T6 测试缝):true = dial_session 入口即永挂
    /// (pending)——建立期总闸快败面的确定性注入;生产恒 false。
    #[cfg(test)]
    dial_hang: std::sync::atomic::AtomicBool,
}

impl CtrlPool {
    pub(crate) fn new(tuning: mtdss_core::transport::endpoint::TransportTuning) -> Self {
        Self {
            locks: Mutex::new(HashMap::new()),
            xfer_locks: Mutex::new(HashMap::new()),
            conns: Mutex::new(HashMap::new()),
            tuning,
            dial_count: std::sync::atomic::AtomicU64::new(0),
            #[cfg(test)]
            dial_hang: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// 打洞编舞计数(测试直驱面后端,[`crate::Daemon::ctrl_dial_count`]):
    /// 累计 [`CtrlPool::dial_session`] 进入次数。
    pub(crate) fn dial_count(&self) -> u64 {
        self.dial_count.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// 本池 ctrl 直连调优(dial_session 端点/互拨与响应端 respond_session
    /// 同取;Copy 值语义,随取随用)。
    pub(crate) fn tuning(&self) -> mtdss_core::transport::endpoint::TransportTuning {
        self.tuning
    }

    /// 远端列表(本机短路直调,fs 调用落阻塞线程池;离线快错;池复用/
    /// 打洞见 [`CtrlPool::request`])。`counts=false` 时本机短路走
    /// `list_dir_no_counts`(首开提速,桌面 UI 面 consumers 不显示「N 项」;
    /// 远端臂忽略该旗标——对端计数随 proto 不动,网络主导)。
    pub(crate) async fn list(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        path: &str,
        counts: bool,
    ) -> Result<mtdss_core::fs::ListOut, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        // device == 本机(别名 "self" 或本机 device_id)→ core fs 直调
        // (短路,不建连接;别名不要求会话——未登录本地浏览面)。
        // **照片虚拟根例外**(V3-6 Task 21):照片 vpath 先行本机照片桥臂
        // (photo::list_vpath,与对端 ctrl 照片臂同形)——快捷目录是账号级
        // kv 单键跨端同步,他端建的照片成员带照片宿主机自身 id 回流到
        // 宿主机,其「常用目录树」的成员展开即本机浏览;旧形直落 core fs
        // 对虚拟路径恒 NotFound(树展开静默收回=成员无文件行)。桌面 bin
        // 无桥(None)落既有 core fs 面,行为逐字节不变。
        if is_self(state, device) {
            if let Some(sub) = crate::photo::photo_vpath(path) {
                return match state.photo() {
                    Some(photo) => crate::photo::list_vpath(&photo, &sub)
                        .await
                        .map_err(local_fs_err),
                    None => {
                        let path = path.to_string();
                        blocking_fs(move || mtdss_core::fs::list_dir(&path))
                            .await
                            .map_err(local_fs_err)
                    }
                };
            }
            // 根卷走 daemon 侧缓存(2026-11-16 二次裁定):多盘慢机的逐盘
            // 探测是首开等待本体,且根卷无子项计数语义(children 恒 None,
            // counts 旗标无差别)——开机预热 + TTL 命中 + 陈旧即返后台刷新,
            // 点开即命中,探测永不占任何 RPC 的墙钟(此前 UI 侧预取会占住
            // 串行 IPC 连接堵死 hello/devices,已回退)
            if path.is_empty() {
                return root_listing_cached().await.map_err(local_fs_err);
            }
            let path = path.to_string();
            // counts=false → 免计数面:child_count 逐目录 read_dir 是冷盘
            // 首开秒级延迟的本体,桌面 UI(不显示 N 项)跳过
            let list_fn: fn(&str) -> _ =
                if counts { mtdss_core::fs::list_dir } else { mtdss_core::fs::list_dir_no_counts };
            return blocking_fs(move || list_fn(&path)).await.map_err(local_fs_err);
        }
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::List(mtdss_proto::ctrl::ListRequest {
                path: path.to_string(),
            })),
        };
        let resp = self.request(state, device, req).await?;
        match resp.body {
            Some(Resp::List(r)) => Ok(mtdss_core::fs::ListOut {
                entries: r.entries.iter().map(proto_dir_entry).collect(),
                truncated: r.truncated,
            }),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 远端单条查询(本机短路直调;其余同 [`CtrlPool::list`])。
    pub(crate) async fn stat(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        path: &str,
    ) -> Result<mtdss_core::fs::DirEntryData, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        // 本机照片虚拟根单查(V3-6 Task 21,与 [`CtrlPool::list`] 照片臂同
        // 口径):photo::stat 缓存命中即回/miss 重列父目录;无桥落 core fs
        // (桌面语义不变)。
        if is_self(state, device) {
            if crate::photo::photo_vpath(path).is_some() {
                if let Some(photo) = state.photo() {
                    return photo.stat(path).await.map_err(local_fs_err);
                }
            }
            let path = path.to_string();
            return blocking_fs(move || mtdss_core::fs::stat_path(&path))
                .await
                .map_err(local_fs_err);
        }
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::Stat(mtdss_proto::ctrl::StatRequest {
                path: path.to_string(),
            })),
        };
        let resp = self.request(state, device, req).await?;
        match resp.body {
            Some(Resp::Stat(r)) => {
                let e = r
                    .entry
                    .ok_or_else(|| CtrlErr::Internal("对端 stat 响应缺 entry".into()))?;
                Ok(proto_dir_entry(&e))
            }
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 远端删除一批路径(本机短路直调,口径同 [`CtrlPool::list`];对端走
    /// ctrl v2 `delete`)。设施级回收不可用沿 FsError 批级上抛(CtrlErr::
    /// Peer,code=RECYCLE_UNAVAILABLE,操作端确认后 force 重发);逐条
    /// 失败留在响应失败表,批不半途弃废。
    pub(crate) async fn delete(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        paths: &[String],
        force: bool,
    ) -> Result<mtdss_proto::ctrl::DeleteResponse, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        if is_self(state, device) {
            // 桥 vpath 分流(field 实证 2026-12-01:本机删除收件箱文件全数
            // "No such file or directory" 根因 = 本机分支绕桥直打 fs,而
            // 收件箱真身在 SAF 树;远端臂 handle_ctrl_request 有正确分流,
            // 本机臂漏了同款——修 = 分流 bridge/fs 两路,桥路走 serve 桥
            // 删(fs.serve_delete → App SAF),fs 路照旧)。
            let mut bridge: Vec<(String, crate::roots::BridgeHit)> = Vec::new();
            let mut fs_paths: Vec<String> = Vec::new();
            {
                let guard = state.guard();
                for p in paths {
                    match guard.bridge_route(p) {
                        Some(hit) => bridge.push((p.clone(), hit)),
                        None => fs_paths.push(p.clone()),
                    }
                }
            }
            let mut deleted: usize = 0;
            let mut recycled = false;
            let mut failed: Vec<mtdss_core::fs::PathOpFailure> = Vec::new();
            if !bridge.is_empty() {
                let Some(serve) = state.serve() else {
                    return Err(CtrlErr::Internal(
                        "服务桥未启用(无 bridge 根注册)".into(),
                    ));
                };
                for (raw, hit) in &bridge {
                    match serve.delete(&hit.root, &hit.sub).await {
                        Ok(true) => deleted += 1,
                        Ok(false) => failed.push(mtdss_core::fs::PathOpFailure {
                            path: raw.clone(),
                            code: "NOT_FOUND".into(),
                            message: "文件不存在(可能已被删除)".into(),
                        }),
                        Err(e) => failed.push(mtdss_core::fs::PathOpFailure {
                            path: raw.clone(),
                            code: "INTERNAL".into(),
                            message: format!("桥删失败: {e}"),
                        }),
                    }
                }
            }
            if !fs_paths.is_empty() {
                let (d, r, f) = blocking_fs(move || {
                    mtdss_core::fs::delete_paths(&fs_paths, force)
                })
                .await
                .map_err(local_fs_err)?;
                deleted += d;
                recycled = recycled || r;
                failed.extend(f);
            }
            return Ok(proto_delete_response(deleted, recycled, &failed));
        }
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::Delete(mtdss_proto::ctrl::DeleteRequest {
                paths: paths.to_vec(),
                force_permanent: force,
            })),
        };
        let resp = self.request(state, device, req).await?;
        match resp.body {
            Some(Resp::Delete(r)) => Ok(r),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 远端同机移动/改名一批路径(本机短路直调;对端走 ctrl v2 `move`。
    /// 跨设备在 RPC 参数层已拒,这里只承担同机面)。policy 为冲突策略
    /// (M4a-3;skip 命中整对跳过进响应 skipped,空策略 = legacy 且线上
    /// 不带 policy 字段——旧端互通面)。
    pub(crate) async fn move_(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        pairs: &[(String, String)],
        policy: &mtdss_core::transport::intake::TransferPolicy,
    ) -> Result<mtdss_proto::ctrl::MoveResponse, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        if state.self_device_id().as_deref() == Some(device) {
            let pairs: Vec<(PathBuf, PathBuf)> = pairs
                .iter()
                .map(|(f, t)| (PathBuf::from(f), PathBuf::from(t)))
                .collect();
            let policy = policy.clone();
            let out = blocking_fs(move || mtdss_core::fs::move_entries_with(&pairs, &policy))
                .await
                .map_err(local_fs_err)?;
            return Ok(proto_move_response(&out));
        }
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::Move(mtdss_proto::ctrl::MoveRequest {
                pairs: pairs
                    .iter()
                    .map(|(from, to)| mtdss_proto::ctrl::MovePair {
                        from: from.clone(),
                        to: to.clone(),
                    })
                    .collect(),
                policy: policy_opt(policy),
            })),
        };
        let resp = self.request(state, device, req).await?;
        match resp.body {
            Some(Resp::Move(r)) => Ok(r),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 远端同机复制一批路径入目标目录(本机短路直调;对端走 ctrl v2
    /// `copy` → fs::copy_paths_with)。不经网络传输面(跨设备复制由
    /// Task 7/8 的 download/orchestrate 承担)。policy 为冲突策略(M4a-3;
    /// skip 命中整项跳过进响应 skipped,空策略 = legacy 且线上不带
    /// policy 字段——旧端互通面)。
    pub(crate) async fn copy(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        paths: &[String],
        dir: &str,
        policy: &mtdss_core::transport::intake::TransferPolicy,
    ) -> Result<mtdss_proto::ctrl::CopyResponse, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        if state.self_device_id().as_deref() == Some(device) {
            let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            let dir = PathBuf::from(dir);
            let policy = policy.clone();
            let out = blocking_fs(move || mtdss_core::fs::copy_paths_with(&paths, &dir, &policy))
                .await
                .map_err(local_fs_err)?;
            return Ok(proto_copy_response(&out));
        }
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::Copy(mtdss_proto::ctrl::CopyRequest {
                paths: paths.to_vec(),
                dir: dir.to_string(),
                policy: policy_opt(policy),
            })),
        };
        let resp = self.request(state, device, req).await?;
        match resp.body {
            Some(Resp::Copy(r)) => Ok(r),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 跨设备编排(Task 7 download 发起面):让**源设备**起一个回显 job_id
    /// 的 upload 驱动,把 paths 传给 to_device(操作端自己)。仅远端面(本
    /// 机源属 local_copy,api 层已拒,此处兜底报 Internal);源端拒绝/校验
    /// 失败不按错误上抛,原样带回 OrchestrateResponse(accepted=false +
    /// detail)供调用方落作业 failed。`old_rels` 非空 = 重发编排(v2-P2
    /// Task 8):源端以 partial 模式预检,顶层已消失项收进 missing、dropped
    /// 由源端推流前统一清接收端残留(spec §5.1);空 = 普通首发。
    #[allow(clippy::too_many_arguments)] // 编排面参数齐平 brief 钉死的请求形态(与 run_send_with 同款豁免)
    pub(crate) async fn orchestrate(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        job_id: &str,
        to_device: &str,
        paths: &[String],
        target_dir: &str,
        policy: &mtdss_core::transport::intake::TransferPolicy,
        old_rels: &[String],
        display_name: &str,
        total_bytes_hint: u64,
    ) -> Result<mtdss_proto::ctrl::OrchestrateResponse, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        if state.self_device_id().as_deref() == Some(device) {
            return Err(CtrlErr::Internal("编排源不能是本机(本机复制请用 local_copy)".into()));
        }
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::Orchestrate(mtdss_proto::ctrl::OrchestrateRequest {
                job_id: job_id.to_string(),
                to_device: to_device.to_string(),
                paths: paths.to_vec(),
                target_dir: target_dir.to_string(),
                policy: Some(policy_proto(policy)),
                old_rels: old_rels.to_vec(),
                // V3-1 增量:任务代表名下发(发起端建卡算好;空 = 旧端形态,
                // 对端回退现状)。
                display_name: display_name.to_string(),
                // R6g:发起端预扫合计(源端 stat 早已做;0 = 不托——旧端兼容)
                total_bytes_hint,
            })),
        };
        let resp = self.request(state, device, req).await?;
        match resp.body {
            Some(Resp::Orchestrate(r)) => Ok(r),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 远端作业取消(Task 7):download 取消链的第二跳——本地作业取消后
    /// best-effort 通知源端停驱动重试(收端断链只能杀当轮,预算内的重连
    /// 轮次靠它止步)。本机短路直调注册表(与 list/stat 同口径)。
    pub(crate) async fn cancel_job(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        job_id: &str,
    ) -> Result<bool, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        if state.self_device_id().as_deref() == Some(device) {
            return Ok(state.jobs().cancel(job_id));
        }
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::CancelJob(mtdss_proto::ctrl::CancelJobRequest {
                job_id: job_id.to_string(),
            })),
        };
        let resp = self.request(state, device, req).await?;
        match resp.body {
            Some(Resp::CancelJob(r)) => Ok(r.cancelled),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 远端作业查询(Task 7):download 驱动周期探测源端作业态,轮失败后
    /// 据此区分「源端还在重试(继续等)」与「源端已终局(本地收口)」。
    /// 本机短路直调注册表;对端无此作业回 state="missing"。
    pub(crate) async fn job_query(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        job_id: &str,
    ) -> Result<mtdss_proto::ctrl::JobQueryResponse, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        if state.self_device_id().as_deref() == Some(device) {
            let snap = state.jobs().snapshot();
            let rels = state.jobs().job_rels(job_id);
            return Ok(job_query_response(snap.iter().find(|j| j.id == job_id), rels));
        }
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::JobQuery(mtdss_proto::ctrl::JobQueryRequest {
                job_id: job_id.to_string(),
            })),
        };
        let resp = self.request(state, device, req).await?;
        match resp.body {
            Some(Resp::JobQuery(r)) => Ok(r),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 远端收件区残留清理(spec §5.3):让对端按 sha256(rel) 定位
    /// `.mtdss` 记录,身份吻合即删记录与 `.part`,回执 cleaned 数(幂等:
    /// 缺席 rel 静默跳过)。重新发起的 dropped 清理(Task 6,尽力而为)与
    /// transfer.clear(Task 7,Ok 才删本地记录)两个调用方共用。仅远端面
    /// ——本机残留清理由调用方按 §5.2 直调 `intake::cleanup_rels`
    /// (download 清除/本地复制类),不经此包装,故无本机短路臂。
    pub(crate) async fn cleanup_outbox(
        &self,
        state: &Arc<DaemonState>,
        to_device: &str,
        dir: &str,
        rels: &[String],
    ) -> Result<u32, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        let req = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::CleanupOutbox(mtdss_proto::ctrl::CleanupOutboxRequest {
                dir: dir.to_string(),
                rels: rels.to_vec(),
            })),
        };
        let resp = self.request(state, to_device, req).await?;
        match resp.body {
            Some(Resp::CleanupOutbox(r)) => Ok(r.cleaned),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 登出拆卸:清空连接池与 per-device 单飞锁表(锁内即返,不等待在途
    /// 请求)。端点随池条目 drop,其上连接一并关闭——登出后旧连接不得
    /// 复用(会话态已清,打洞会话随登录代际失效);在途请求持有的单飞锁
    /// 是独立 Arc,清表不影响其解锁语义。连接显式 close(0, "")——入池
    /// 连接双职责挂 serve 后,serve 任务持克隆,条目 drop 不再是末柄;
    /// 显式 close 保证登出即断,对端 serve/池即刻见关(与驱逐同口径)。
    /// `xfer_locks`(Stage B 传输占用闸表)有意不清:guard 是独立 Arc,
    /// 在途传输轮持有,清表也放不出锁;保留锁身份跨代际,恰好阻止登出后
    /// 新传输与垂死传输重叠——且 reset 显式 close 全部池连,在途轮很快
    /// 失败释放。
    pub(crate) fn reset(&self) {
        let mut conns = self.conns.lock().unwrap();
        for (_, pooled) in conns.drain() {
            pooled.conn.close(0u32.into(), b"");
        }
        drop(conns);
        self.locks.lock().unwrap().clear();
    }

    /// 入池(留活弃新,V3-5 T3,spec §3.1(3) 每设备恰一条):池内该设备
    /// 条目在场且连接仍活 → 保留现有、新连接不入池,返回 false(调用方
    /// 对新连接走 decline 限时服务);条目缺席或已死 → 替换插入,返回
    /// true(与旧 blind insert 的替换语义一致,只多了活连接闸)。死活判定
    /// 用 [`conn_alive`](零等待轮询),std 锁内即返,不跨 await。被替换的
    /// 旧条目连接已经死(conn_alive 判定通过才走到替换),无 close 面;
    /// 活连接驱逐的显式 close 在 [`CtrlPool::request`] 驱逐点与
    /// [`CtrlPool::reset`]。`mux` = 入池 mux 位,调用方经合成式
    /// [`pool_mux`](协商位 ∧ 直连)算出后传入——中继条目恒 false(发起
    /// tagged 即与对端裸 serve 互破,Review Focus 1)。
    pub(crate) fn warm_insert(
        &self,
        device: &str,
        ep: quinn::Endpoint,
        conn: quinn::Connection,
        relay: Option<fallback::RelayPath>,
        mux: bool,
    ) -> bool {
        let mut conns = self.conns.lock().unwrap();
        if conns.get(device).map(|p| conn_alive(&p.conn)).unwrap_or(false) {
            tracing::info!(device, "ctrl 池已有该对端活连接,留旧弃新(decline)");
            return false;
        }
        conns.insert(
            device.to_string(),
            PooledConn {
                _keep: ep,
                conn,
                relay,
                mux,
            },
        );
        true
    }

    /// 池条目 mux 位直读(T3 测试面后端,[`Daemon::ctrl_warm_mux`] 透传):
    /// Some(条目 mux 位),None=无该设备条目。死活不做过滤(条目在场即
    /// Some,与 [`Self::warm_state`] 同款直读口径)。
    pub(crate) fn warm_mux(&self, device: &str) -> Option<bool> {
        self.conns.lock().unwrap().get(device).map(|p| p.mux)
    }

    /// 传输暖闸连接直取(V3-5 Stage B,T5 发送端暖臂消费):条目活
    /// ([`conn_alive`])∧ mux ∧ 直连 → 连接克隆(Some);其余(无条目/
    /// 旧端条目/中继条目/死条目)一律 None,调用方按无暖资格回退打洞。
    /// mux 位在入池时已合成(直连 ∧ 协商),此处 relay 复查是双保险
    /// (条目字段自洽,防御未来写入面)。
    pub(crate) fn warm_xfer_conn(&self, device: &str) -> Option<quinn::Connection> {
        let conns = self.conns.lock().unwrap();
        conns.get(device).and_then(|p| {
            (p.mux && p.relay.is_none() && conn_alive(&p.conn)).then(|| p.conn.clone())
        })
    }

    /// 传输 per-device try-lock(V3-5 Stage B,spec §3.2 单连接单活跃
    /// 传输轮的发送端闸;T5 消费):**不等待**——占用即 None(调用方回退
    /// 打洞),拿到即 Some(OwnedMutexGuard 随传输轮生命周期 drop 释放)。
    /// 与浏览/打洞单飞锁 [`Self::device_lock`] 分表:传输占用绝不阻塞
    /// 浏览请求(慢传输挂一整轮,锁表分离才不把 ctrl 面一起占死)。
    pub(crate) fn try_xfer_lock(&self, device: &str) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        let lock = {
            let mut locks = self.xfer_locks.lock().unwrap();
            locks.entry(device.to_string()).or_default().clone()
        };
        lock.try_lock_owned().ok()
    }

    /// 池条目驱逐单一收口(按 stable_id 认条目 + 显式 close):调用方持有
    /// 的 `conn` 是**自己取到的连接克隆**,条目若已被并发换新(respond/
    /// decline/ensure_warm/request 收口)则 stable_id 不吻合、无操作返回,
    /// 绝不误关新条目;吻合即拆条目并显式 close(0,"")恢复「驱逐=连接关」
    /// 确定性(入池连接双职责挂 serve 后本端 serve 任务持克隆,条目 drop
    /// 不再是末柄)。消费面四处:传输暖臂失败(V3-5 Stage B T5 fix,
    /// `send_round` ③)、request 池命中臂失败驱逐臂、request/preview 整程
    /// 臂的死条目驱逐、preview 新拨臂死条目清收(V4-1 field-fix 起 request/
    /// preview 全驱逐过本缝——发送锁外化后,无条件 remove 会误杀并发换新的
    /// 新条目)。
    pub(crate) fn evict_entry(&self, device: &str, conn: &quinn::Connection) {
        let evicted = {
            let mut conns = self.conns.lock().unwrap();
            match conns.get(device).map(|p| p.conn.stable_id()) {
                Some(sid) if sid == conn.stable_id() => conns.remove(device),
                _ => None,
            }
        };
        if let Some(pooled) = evicted {
            // 驱逐显式关连(入池连接挂 serve 后本端 serve 任务持克隆,条目
            // drop 不再是末柄——close 恢复「驱逐=连接关」确定性):对端
            // serve 与本端各任务即刻见关。
            pooled.conn.close(0u32.into(), b"");
        }
    }

    /// r50 #1 全量驱逐(宿主网络变化通知 `network.changed` 消费):逐条显式
    /// close——在飞发送即刻见败,预览块重试(r44)/ctrl 重打路径接管自愈,
    /// 静默死连不再烧 pool-hit 预算(切网后「打开什么都挂/秒失败」的 C 缺
    /// 口)。摘表锁内、close 锁外(quinn close 不轻,不持 std 锁做重活)。
    pub(crate) fn evict_all(&self) {
        let drained: Vec<PooledConn> = {
            let mut conns = self.conns.lock().unwrap();
            conns.drain().map(|(_, p)| p).collect()
        };
        for pooled in drained {
            pooled.conn.close(0u32.into(), b"");
        }
    }

    /// 池暖态直读(T3 测试面后端,[`Daemon::ctrl_warm_state`] 透传):
    /// Some(条目 relay 标记是否 Some——false=直连暖池,true=中继条目),
    /// None=无该设备条目。死活不做过滤(条目在场即 Some,活死由用例行
    /// 为面自证)。
    pub(crate) fn warm_state(&self, device: &str) -> Option<bool> {
        self.conns
            .lock()
            .unwrap()
            .get(device)
            .map(|p| p.relay.is_some())
    }

    /// 请求主路径:离线预检 → 池命中(连接未死)复用(**发送与应答等待全程
    /// 不经单飞锁**,V4-1 field-fix:慢应答不得占死同设备交互面)→ 请求失败
    /// 按 [`classify_failure`] 分派(连接仍活=验证缝:另打新连接重发恰一次
    /// 自证,答上驱旧换新、重发也超时上抛原始错误不拆暖连接、重拨即败上抛
    /// 拨号新错误;连接已死=驱逐,整程重试恰一次)→ 无池命中落整程打洞
    /// (**拨号+入池段持单飞锁**,发送应答锁外;入池先行于发送,保「并发
    /// 首查不双打洞」)→ 成功连接入池。
    async fn request(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        req: CtrlRequest,
    ) -> Result<CtrlResponse, CtrlErr> {
        // 离线预检:目录快照 online=false / 无快照 / 条目缺失一律离线,
        // 先于任何打洞(快错,不悬等信号/打洞超时)。
        if !device_online(state, device) {
            return Err(CtrlErr::PeerOffline(format!("设备离线: {device}")));
        }
        // 池命中臂:快照取条目克隆(std 锁内即返,不经单飞锁),发送与应答
        // 等待全程锁外(慢应答只占自己的流,不占同设备交互面)。失败分派在
        // [`Self::request_pooled_send`] 内(同 [`request_failure_action`] 缝,
        // spec §3.1(6));驱逐臂归返后落下方整程拨号(恰一次)。
        let cached: Option<PooledConn> = {
            let conns = self.conns.lock().unwrap();
            conns.get(device).cloned()
        };
        if let Some(pooled) = cached {
            if conn_alive(&pooled.conn) {
                match self.request_pooled_send(state, device, &req, &pooled).await {
                    PooledSend::Done(r) => return r,
                    PooledSend::Evicted => {} // 整程重试恰一次(下方拨号臂)
                }
            } else {
                // 死条目惰性驱逐(stable_id 认条目 + 显式 close)
                self.evict_entry(device, &pooled.conn);
            }
        }
        // 整程打洞臂(整程重试恰一次 = 两程帽):单飞锁内「双检快照 + 拨号 +
        // 入池」,发送与应答等待锁外。双检补齐单飞等待窗:发送锁外化后入池
        // 先行于他程应答完成,等待窗内他程可能已拨好入池——有活条目即不再拨
        // (并发首查不双打洞),转池命中发送(同臂同语义);死条目驱逐后拨新。
        // 失败按 [`request_failure_action`] 分派(与池命中臂同缝,spec
        // §3.1(6)):Surface = 请求超时上抛不拆(条目留池,后续请求同缝自愈);
        // 连接死/对端离线 = EvictAndRetry 驱逐(按 stable_id,绝不误杀并发
        // 换新的新条目)整程重打恰一次,再败上抛。
        for attempt in 1..=2 {
            let lock = self.device_lock(device);
            let guard = lock.lock().await;
            let snap: Option<PooledConn> = { self.conns.lock().unwrap().get(device).cloned() };
            match snap {
                Some(pooled) if conn_alive(&pooled.conn) => {
                    drop(guard);
                    match self.request_pooled_send(state, device, &req, &pooled).await {
                        PooledSend::Done(r) => return r,
                        PooledSend::Evicted => {
                            if attempt == 2 {
                                return Err(CtrlErr::Timeout("ctrl 整程重试预算烧尽".into()));
                            }
                            continue;
                        }
                    }
                }
                Some(pooled) => self.evict_entry(device, &pooled.conn),
                None => {}
            }
            // 拨号 + 入池 + 挂 serve(锁内;发送锁外 → 入池必须先行,保
            // 「并发首查不双打洞」)。入池统一走 [`CtrlPool::warm_insert`]
            // (留活弃新):单飞锁内池必空(上方驱逐已移除旧条目),恒
            // insert;竞态窗(respond_session 恰好插入了该对端的活连接)则
            // 留旧弃新——本程连接不入池,紧随其后的当程发送仍走它,请求
            // 收尾末柄 drop 自然收尾。
            let (ep, conn, relay, mux) = self.dial_session(state, device, true).await?;
            let relay_is_none = relay.is_none();
            let pooled_mux = pool_mux(mux, relay.is_some());
            let inserted = self.warm_insert(device, ep, conn.clone(), relay, pooled_mux);
            if inserted {
                if relay_is_none {
                    // 直连入池 → 本端挂 serve 双职责(spec §3.1(3)「单侧主动即暖
                    // 双方」的另一半):本端池内连接既能发(对端 serve 应答)也能
                    // 收(本端 serve 应答),对端暖池命中后反向浏览免打洞。serve
                    // 为分离任务,随连接关闭自然收尾(对端关/本端驱逐显式 close);
                    // 中继连接不挂(§3.1(5) 短命自灭,对端不池化中继,无反向消费
                    // 面)。serve 模式随入池 mux 位分流([`serve_pooled`]:mux 直连
                    // 标签分派,旧端/中继裸 serve 逐字节不变)。连接即对账的挂钩
                    // 在 [`spawn_initiator_serve`] 缝内。
                    spawn_initiator_serve(conn.clone(), state.clone(), device, pooled_mux);
                } else {
                    // V4-2 T6 连接即对账(中继条目臂):中继连接不挂 serve,
                    // 发起端的对账挂钩在此兜住中继拓扑(直连臂的挂钩在
                    // spawn_initiator_serve 缝;单侧对账已双向收敛,被动侧
                    // 中继臂无池条目、对端经自端连接事件各自驱动)。
                    crate::clipboard::on_peer_ready(state, device);
                }
            }
            drop(guard);
            // 发送模式:中继兜底命中 → 裸(连接不入标签模式,对端中继臂裸
            // serve);直连 ∧ 协商 → tagged(Stage B 池内直连)。
            let tagged = request_send_mode(mux, !relay_is_none);
            // r67 #6:照片虚拟根 list 同样放宽(新拨臂照片慢列不再烧 15s)
            let fresh_budget = if photo_list_budget(&req) > POOL_HIT_SEND_TIMEOUT {
                photo_list_budget(&req)
            } else {
                CTRL_SEND_TIMEOUT
            };
            match send_request_by_mode(&conn, &req, tagged, fresh_budget).await {
                Ok(resp) => return Ok(resp),
                Err(e) => {
                    match request_failure_action(conn_alive(&conn), device_online(state, device)) {
                        FailureAction::Surface => {
                            tracing::warn!("ctrl 新连接请求失败但连接仍活,不拆连接,超时上抛: {e:#}");
                            return Err(CtrlErr::Timeout(format!("{e:#}")));
                        }
                        FailureAction::EvictAndRetry => {
                            // 第一程连接已死(或对端已离线判僵尸):驱逐本程
                            // 入池条目(按 stable_id + 显式 close),整程重打
                            // 恰一次(两程帽,再败上抛)。重发模式按第二程
                            // 四元组重选。
                            tracing::warn!(
                                "ctrl 新连接请求失败且判定驱逐(连接死/对端离线),整程重试恰一次: {e:#}"
                            );
                            self.evict_entry(device, &conn);
                            if attempt == 2 {
                                return Err(CtrlErr::Timeout(format!("{e:#}")));
                            }
                        }
                    }
                }
            }
        }
        unreachable!("整程重试恰一次两程必已返回")
    }

    /// 池命中发送臂复用体(request 的池命中臂与整程臂双检共用):在给定池
    /// 条目连接上发送(**调用方不持单飞锁**——发送与应答等待全程锁外,慢
    /// 应答只占自己的流),池命中臂走 5s 短预算(POOL_HIT_SEND_TIMEOUT 文档:
    /// 静默后僵尸/冷路径的快速判异常;合法慢列 338ms 级不受影响);发送模式
    /// 按条目位(入池时已合成 mux ∧ 直连,中继/旧端条目恒裸;V3-5 Stage B 起
    /// 池内 mux 直连走 tagged)。失败按 [`request_failure_action`] 分派(spec
    /// §3.1(6)):连接仍活且对端在线 = 超时上抛,暖连接留池不拆;连接已死或
    /// 对端已离线(僵尸)= 驱逐(按 [`CtrlPool::evict_entry`] 的 stable_id
    /// 口径)归返 Evicted。
    ///
    /// Surface 臂 = **验证缝**(V3-5 回归修复,spec §3.1(6) presence 缝盲区的
    /// 补口):复用连接超时且对端在线时另打新连接重发恰一次自证——唯拨号段
    /// 持单飞锁(重发应答锁外),三臂映射:
    /// ①新连接答上 = 旧条目确系遗物 → 驱旧(显式 close,按 stable_id 认条目
    ///   防并发误关)换新入池+挂 serve,应答返回,后续请求免再烧 15s;
    /// ②新连接答不上(请求又超时)= 慢盘大目录枚举的余量真耗尽 → 按 §3.1(6)
    ///   原语义上抛**原始**错误,暖连接原样留池(超时拆暖连接会同时拆掉两
    ///   端长连,不因验证而变);
    /// ③验证打洞即败(中继资格被管侧 disable 拒、直连 punch 败、对端已再度
    ///   离线)→ 上抛**拨号的当轮新错误**而非原始超时——新连接的失败是当下
    ///   最诚实的证据(RelayDenied「中继未开通」终局文案、punch 诊断、
    ///   PeerOffline 快错码经此臂如实上抛,恢复 T4 前「驱逐重打」的既有观测
    ///   面;签名见 relay_e2e ctrl_relay_conn_death_then_denied),池不动
    ///   (presence 缝与死条目惰性驱逐照常兜底)。
    ///
    /// Surface 臂的存在理由(原注保留):复用连接仍活且对端在线 = 请求级超
    /// 时,**或**池内条目是对端重启/中继会话被管侧巡杀前旧世界的遗物(spec
    /// §3.1(6) presence 缝的盲区:对端快杀重启赶在快照翻离线之前完成,快照
    /// 一路在线;服务端杀中继会话是静默 UDP 死亡,无 QUIC CONNECTION_CLOSE;
    /// quinn 对两者均无感知,conn_alive 在 60s 空闲上界内恒真;而留活弃新恰
    /// 恰会拒绝重启对端新连接的替换——V3-5 实测:重发清理烧满 15s 后被
    /// Surface 上抛,尽力而为清理静默缺席,记录残留)。
    async fn request_pooled_send(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        req: &CtrlRequest,
        pooled: &PooledConn,
    ) -> PooledSend {
        let tagged = request_send_mode(pooled.mux, pooled.relay.is_some());
        // r67 #6:照片虚拟根 list 走 300s(大相册枚举 + 万级条目响应体
        // 可超 5s 快检预算 = PC「ctrl request timed out after 5s」根因;
        // 与照片桥 LIST_TIMEOUT 300s 同口径);交互浏览类照旧 5s。
        let budget = photo_list_budget(req);
        match send_request_by_mode(&pooled.conn, req, tagged, budget).await {
            Ok(resp) => PooledSend::Done(Ok(resp)),
            Err(e) => {
                match request_failure_action(conn_alive(&pooled.conn), device_online(state, device))
                {
                    FailureAction::Surface => {
                        tracing::warn!(
                            "ctrl 复用连接请求失败但连接仍活,验证缝:另打新连接重发恰一次: {e:#}"
                        );
                        let stale_sid = pooled.conn.stable_id();
                        let stale_conn = pooled.conn.clone();
                        // 拨号段持单飞锁(验证拨洞与其他程的拨号串行);重发
                        // 应答锁外。
                        let lock = self.device_lock(device);
                        let guard = lock.lock().await;
                        let dialed = self.dial_session(state, device, true).await;
                        drop(guard);
                        match dialed {
                            Ok((ep2, conn2, relay2, mux2)) => {
                                // 验证缝重发同走模式判定(新拨臂同款):中继
                                // 兜底 → 裸;直连 ∧ 协商 → tagged。
                                let tagged2 = request_send_mode(mux2, relay2.is_some());
                                // r70m field:验证缝重发预算对齐照片面(照片
                                // 根 list 走验证缝时 15s 仍会掐死大相册——
                                // 与新拨臂 fresh_budget 同口径)
                                let retry_budget = if photo_list_budget(req) > POOL_HIT_SEND_TIMEOUT {
                                    photo_list_budget(req)
                                } else {
                                    CTRL_SEND_TIMEOUT
                                };
                                match send_request_by_mode(
                                    &conn2,
                                    req,
                                    tagged2,
                                    retry_budget,
                                )
                                .await
                                {
                                    Ok(resp) => {
                                        // 验证成立:驱旧换新。条目若已被
                                        // respond_session 并发换新(stable_id
                                        // 不吻合)则不误关,新连接按留活弃新
                                        // 语义弃置(末柄 drop 自然收尾)。入池
                                        // mux 位 = 协商位 ∧ 直连([pool_mux];
                                        // 中继兜底命中即 false,该连接不入标签
                                        // 模式)。
                                        let relay_is_none = relay2.is_none();
                                        let pooled_mux2 = pool_mux(mux2, relay2.is_some());
                                        let swapped = {
                                            let mut conns = self.conns.lock().unwrap();
                                            let stale_in_place = conns
                                                .get(device)
                                                .map(|p| p.conn.stable_id() == stale_sid)
                                                .unwrap_or(false);
                                            if stale_in_place {
                                                conns.insert(
                                                    device.to_string(),
                                                    PooledConn {
                                                        _keep: ep2,
                                                        conn: conn2.clone(),
                                                        relay: relay2,
                                                        mux: pooled_mux2,
                                                    },
                                                );
                                            }
                                            stale_in_place
                                        };
                                        if swapped {
                                            stale_conn.close(0u32.into(), b"");
                                            if relay_is_none {
                                                spawn_initiator_serve(
                                                    conn2,
                                                    state.clone(),
                                                    device,
                                                    pooled_mux2,
                                                );
                                            }
                                        }
                                        PooledSend::Done(Ok(resp))
                                    }
                                    Err(e2) => {
                                        // 臂②:新连接也超时 = 慢对端,按原语义
                                        // 上抛原始错误;新连接未入池未挂 serve,
                                        // 末柄 drop 自然收尾。
                                        tracing::warn!(
                                            "ctrl 验证缝新连接同样失败,按 Surface 上抛原始错误,暖连接不动: {e2:#}"
                                        );
                                        PooledSend::Done(Err(CtrlErr::Timeout(format!("{e:#}"))))
                                    }
                                }
                            }
                            Err(e2) => {
                                // 臂③:验证打洞即败(中继资格被管侧拒/punch
                                // 败/对端再度离线)= 拨号新错误当下最诚实,上
                                // 抛之(非原始超时);池不动(presence 缝与死
                                // 条目惰性驱逐照常兜底)。
                                tracing::warn!(
                                    "ctrl 验证缝打洞失败,上抛拨号新错误: {}",
                                    e2.rpc().1
                                );
                                PooledSend::Done(Err(e2))
                            }
                        }
                    }
                    FailureAction::EvictAndRetry => {
                        // 失败后连接已死,或连接虽活但对端已离线(池内僵尸,见
                        // request_failure_action 注)→ 驱逐后整程重试恰一次。
                        tracing::warn!("ctrl 复用连接请求失败且判定驱逐,整程重试: {e:#}");
                        self.evict_entry(device, &pooled.conn);
                        PooledSend::Evicted
                    }
                }
            }
        }
    }

    /// 预览流式请求共用体(V4-1 T12 自 read_range 收口;segment 段拉同轨
    /// 复用):单飞锁只在**拨号+入池**段持有(双检防单飞窗双打洞,同
    /// [`Self::request`] 整程臂),池命中臂与首帧应答等待全程锁外(V4-1
    /// field-fix:慢产首帧不得占死同设备交互面);池命中臂失败沿
    /// [`request_failure_action`] 同缝分派,新拨臂失败上抛(语义细则见
    /// per-device 单飞锁(缺失即建;Arc 生命周期随池,同设备恒同一把)。
    fn device_lock(&self, device: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.locks.lock().unwrap();
        locks.entry(device.to_string()).or_default().clone()
    }

    /// 预览按需读(V4-1 T3):对端 `file_read_range` 的**流式**响应(首帧
    /// 后即返回消费手柄,逐块消费归调用方)。与 [`Self::request`] 同池同
    /// 离线预检,两处刻意简化(预览面语义,文档钉死):
    /// - per-device 单飞锁只在**拨号+入池**段持有(池命中臂与首帧应答等待
    ///   全程锁外,V4-1 field-fix:慢产首帧不得占死同设备交互面),逐块消费
    ///   不经锁——预览消费时长不可预算,持锁会阻塞同设备浏览/其他预览
    ///   (独立限流纪律,e2e `preview_read_range_segments_and_bulk_independence`
    ///   的断言面);
    /// - 无验证缝重发(流式请求重发=整段重来,发起端按 UI 侧重试自愈);
    ///   失败分派沿 [`request_failure_action`] 同缝:池命中臂失败且连接活
    ///   ∧ 对端在线 = Surface 上抛(暖连接不拆);连接死/对端离线 = 驱逐
    ///   整程重试恰一次;新拨臂失败 = 上抛(不二程)。
    pub(crate) async fn preview_read_range(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        req: mtdss_proto::ctrl::FileReadRangeRequest,
    ) -> Result<CtrlStreamOutcome, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        // 离线预检(与 request 同缝:快错,不悬等信号/打洞超时)
        if !device_online(state, device) {
            return Err(CtrlErr::PeerOffline(format!("设备离线: {device}")));
        }
        let creq = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::FileReadRange(req)),
        };
        self.preview_streaming(state, device, creq).await
    }

    /// 剪切板单帧请求主路径(V4-2 T5 e2e 直驱面后端,与 [`Self::request`]
    /// 同池同缝同语义——digest/push 的发起端往返;生产发起端归 Task 6
    /// sync,接线前消费面仅测试直驱)。pub(crate) 独立法同
    /// [`spawn_initiator_serve`] 注:薄包转发,剪发起端 opaque 环。
    pub(crate) async fn clipboard_request(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        req: CtrlRequest,
    ) -> Result<CtrlResponse, CtrlErr> {
        self.request(state, device, req).await
    }

    /// 剪切板 fetch 流式请求主路径(V4-2 T6 sync 的生产消费面):与
    /// [`Self::preview_read_range`] 同缝同语义(离线预检/池命中/拨号/
    /// 失败分派全复用 [`Self::preview_streaming`],首帧后即回消费手柄,
    /// 逐块消费与重组归调用方 sync)。T5 的 e2e 直驱面
    /// ([`Daemon::clipboard_ctrl_stream`] 经 [`Self::clipboard_streaming`])
    /// 归并至此薄转发。
    pub(crate) async fn clipboard_fetch_stream(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        req: CtrlRequest,
    ) -> Result<CtrlStreamOutcome, CtrlErr> {
        self.preview_streaming(state, device, req).await
    }

    /// 剪切板流式请求(V4-2 T5 e2e 直驱面后端,fetch 生产面归
    /// [`Self::clipboard_fetch_stream`]):薄包转发。
    pub(crate) async fn clipboard_streaming(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        req: CtrlRequest,
    ) -> Result<CtrlStreamOutcome, CtrlErr> {
        self.clipboard_fetch_stream(state, device, req).await
    }

    /// 池内活连接的设备清单(V4-2 T6 sync 的 broadcast_mutation 消费面
    /// 「当前池内在线对端」):条目在池 ∧ 连接活([`conn_alive`])即入列
    /// ——池条目只含对端(本机请求走短路,永不入池),死条目不滤出等待
    /// 既有惰性驱逐,仅不进广播目标。
    pub(crate) fn pooled_online_peers(&self) -> Vec<String> {
        self.conns
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, p)| conn_alive(&p.conn))
            .map(|(d, _)| d.clone())
            .collect()
    }

    /// [`Self::preview_read_range`] 注)。
    async fn preview_streaming(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        creq: CtrlRequest,
    ) -> Result<CtrlStreamOutcome, CtrlErr> {
        // 建立期总闸(V4-1b T6):setup 段(dial+首帧 outcome 前)≤20s;
        // 超界 = Timeout 携稳定词(客户端错误面直显,引擎先败)。
        match tokio::time::timeout(
            PREVIEW_SETUP_BUDGET,
            self.preview_streaming_setup(state, device, creq),
        )
        .await
        {
            Ok(r) => r,
            Err(_) => Err(CtrlErr::Timeout(format!(
                "{PREVIEW_SETUP_TIMEOUT_WORD}({}s),对端可达性差,稍后重试",
                PREVIEW_SETUP_BUDGET.as_secs()
            ))),
        }
    }

    /// 建立期本体(原 [`Self::preview_streaming`] 体;总闸内层)。
    async fn preview_streaming_setup(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        creq: CtrlRequest,
    ) -> Result<CtrlStreamOutcome, CtrlErr> {
        // 池命中臂(首帧 5s 预算,同 request;快照 std 锁内即返,不经单飞锁)
        let cached: Option<PooledConn> = {
            let conns = self.conns.lock().unwrap();
            conns.get(device).cloned()
        };
        if let Some(pooled) = cached {
            if conn_alive(&pooled.conn) {
                if let Some(outcome) = self.preview_pooled_send(state, device, &creq, &pooled).await? {
                    return Ok(outcome);
                }
                // Evicted → 落下方整程拨号(恰一次)
            } else {
                self.evict_entry(device, &pooled.conn);
            }
        }
        // 整程臂(双检与拨号**同段持锁**——单飞锁内「快照重读 + 拨号 + 入池」,
        // 镜像 [`Self::request`] 整程臂的形状:快照与拨号分离的临界区会开
        // TOCTOU 双拨窗——两并发冷池预览各自快照落空后都在拨号段重拨):锁内
        // 快照命中活条目即转池命中发送(锁外,同臂语义);死条目驱逐后拨新。
        // 拨号+入池段持锁(入池先行于发送,保「并发首查不双打洞」),首帧应
        // 答等待锁外;失败上抛(预览面不二程):连接已死 → 入池条目显式驱逐
        // (stable_id + close,与驱逐同口径,死条目不留);连接仍活 → 留池
        // 上抛(活连接对后续请求同缝自愈)。
        for attempt in 1..=2 {
            let lock = self.device_lock(device);
            let guard = lock.lock().await;
            let snap: Option<PooledConn> = { self.conns.lock().unwrap().get(device).cloned() };
            match snap {
                Some(pooled) if conn_alive(&pooled.conn) => {
                    drop(guard);
                    if let Some(outcome) =
                        self.preview_pooled_send(state, device, &creq, &pooled).await?
                    {
                        return Ok(outcome);
                    }
                    // Evicted:重入重读(两程帽;拨号至多一程,预览面不二程)
                    if attempt == 2 {
                        return Err(CtrlErr::Timeout("ctrl 预览双检重试预算烧尽".into()));
                    }
                    continue;
                }
                Some(pooled) => self.evict_entry(device, &pooled.conn),
                None => {}
            }
            let (ep, conn, relay, mux) = self.dial_session(state, device, true).await?;
            let relay_is_none = relay.is_none();
            let pooled_mux = pool_mux(mux, relay.is_some());
            if self.warm_insert(device, ep, conn.clone(), relay, pooled_mux) && relay_is_none {
                spawn_initiator_serve(conn.clone(), state.clone(), device, pooled_mux);
            }
            drop(guard);
            let tagged = request_send_mode(mux, !relay_is_none);
            match send_streaming_by_mode(&conn, &creq, tagged, CTRL_SEND_TIMEOUT).await {
                Ok(outcome) => return Ok(outcome),
                Err(e) => {
                    if !conn_alive(&conn) {
                        self.evict_entry(device, &conn);
                    }
                    return Err(CtrlErr::Timeout(format!("{e:#}")));
                }
            }
        }
        unreachable!("预览整程拨号至多一程必已返回")
    }

    /// 预览池命中发送臂复用体(preview_streaming 的池命中臂与双检命中共用,
    /// 镜像 [`Self::request_pooled_send`]):首帧 5s 预算,发送与首帧等待全程
    /// 锁外;失败沿 [`request_failure_action`] 分派——Surface = 上抛(预览面
    /// 无验证缝,流式请求重发=整段重来,发起端按 UI 侧重试自愈);连接死/
    /// 对端离线 = 驱逐(按 stable_id 认条目)归 None,调用方落整程拨号。
    /// `Ok(Some)` = 答上;`Ok(None)` = 已驱逐,落整程;`Err` = Surface 上抛。
    async fn preview_pooled_send(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        creq: &CtrlRequest,
        pooled: &PooledConn,
    ) -> Result<Option<CtrlStreamOutcome>, CtrlErr> {
        let tagged = request_send_mode(pooled.mux, pooled.relay.is_some());
        // field 修复(2026-11-22 pptx 远端整取 503):预览流式首帧含远端源
        // 打开+限流令牌等待+首块读——真广域网下 5s 池命中预算太苛刻(field
        // 实证 ctrl streaming request timed out after 5s);预览面专用 15s
        // (交互浏览类请求仍 5s 不变)。
        // r43(用户裁定「300s 超时再报失败,用户等不及自退」):15s →
        // 300s——大 PDF/大视频首块慢网中继下超 15s 即断 = PC 端「大文档
        // 几秒超时加载失败」根因;连接死/对端离线仍走 conn_alive 快败
        // 缝,静默死连 300s 兜(r42 视频面同裁定口径)。
        const PREVIEW_POOL_HIT_SEND_TIMEOUT: Duration = Duration::from_secs(300);
        match send_streaming_by_mode(&pooled.conn, creq, tagged, PREVIEW_POOL_HIT_SEND_TIMEOUT)
            .await
        {
            Ok(outcome) => Ok(Some(outcome)),
            Err(e) => {
                match request_failure_action(conn_alive(&pooled.conn), device_online(state, device))
                {
                    FailureAction::Surface => Err(CtrlErr::Timeout(format!("{e:#}"))),
                    FailureAction::EvictAndRetry => {
                        tracing::warn!("ctrl 预览复用连接失败且判定驱逐,整程重试: {e:#}");
                        self.evict_entry(device, &pooled.conn);
                        Ok(None)
                    }
                }
            }
        }
    }

    /// 预览转码会话开启(V4-1 T12):对端 `rendition_open` 的**单帧**
    /// 应答(会话元信息)。与 [`Self::preview_thumb`] 同池同离线预检;
    /// 对端无转码后端(桌面 v1 缺席)→ CtrlError 稳定词 `unsupported`
    /// (发起端经 [`CtrlErr::stable`] 取词,回退原流+海报);旧对端不识
    /// 变体 → CtrlError(缺 body INTERNAL)→ 稳定词面同回退。
    pub(crate) async fn preview_rendition_open(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        req: mtdss_proto::ctrl::RenditionOpenRequest,
    ) -> Result<mtdss_proto::ctrl::RenditionOpenResponse, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        // 离线预检(与 request 同缝:快错,不悬等信号/打洞超时)
        if !device_online(state, device) {
            return Err(CtrlErr::PeerOffline(format!("设备离线: {device}")));
        }
        let creq = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::RenditionOpen(req)),
        };
        let resp = self.request(state, device, creq).await?;
        match resp.body {
            Some(Resp::RenditionOpen(r)) => Ok(r),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 预览转码段拉取(V4-1 T12):对端 `rendition_segment` 的**流式**
    /// 响应(段 0 = init;首帧后即返回消费手柄)。与
    /// [`Self::preview_read_range`] 同池同缝同语义
    /// ([`Self::preview_streaming`] 收口);会话不存在/已回收与段越界 =
    /// 对端 CtrlError NOT_FOUND 单帧(Frame 臂带回,发起端重开/止步)。
    pub(crate) async fn preview_rendition_segment(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        session_id: u64,
        index: u32,
    ) -> Result<CtrlStreamOutcome, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        // 离线预检(与 request 同缝:快错,不悬等信号/打洞超时)
        if !device_online(state, device) {
            return Err(CtrlErr::PeerOffline(format!("设备离线: {device}")));
        }
        let creq = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::RenditionSegment(mtdss_proto::ctrl::RenditionSegmentRequest {
                session_id,
                index,
            })),
        };
        self.preview_streaming(state, device, creq).await
    }

    /// 预览转码会话取消(V4-1 T12):对端 `rendition_cancel` 的**空 ok**
    /// 回执(proto 钉死无独立响应体)。幂等(未知会话对端也回执成功)。
    pub(crate) async fn preview_rendition_cancel(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        session_id: u64,
    ) -> Result<(), CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        // 离线预检(与 request 同缝:快错,不悬等信号/打洞超时)
        if !device_online(state, device) {
            return Err(CtrlErr::PeerOffline(format!("设备离线: {device}")));
        }
        let creq = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::RenditionCancel(mtdss_proto::ctrl::RenditionCancel {
                session_id,
            })),
        };
        let resp = self.request(state, device, creq).await?;
        if resp.ok {
            return Ok(());
        }
        match resp.body {
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 预览缩略图(V4-1 T7):对端 `thumb` 的**单帧**应答(生成在源端,
    /// 失败=空 jpeg 字节,发起端回退类型图标)。与 [`Self::list`] 同池同
    /// 离线预检同验证缝(request 主路径全语义);仅远端臂——本机/别名
    /// self 由调用方走引擎面直驱(loopback /thumb 本机臂),ctrl 往返只
    /// 属远端。旧对端不识变体 → CtrlError(缺 body INTERNAL)上抛,调用
    /// 方映空字节降级(Review Focus 5:互通不破,缩略图缺位≠预览不可用)。
    pub(crate) async fn preview_thumb(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        req: mtdss_proto::ctrl::ThumbRequest,
    ) -> Result<mtdss_proto::ctrl::ThumbResponse, CtrlErr> {
        use mtdss_proto::ctrl::ctrl_request::Body as Req;
        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        // 离线预检(与 request 同缝:快错,不悬等信号/打洞超时)
        if !device_online(state, device) {
            return Err(CtrlErr::PeerOffline(format!("设备离线: {device}")));
        }
        let creq = CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(Req::Thumb(req)),
        };
        let resp = self.request(state, device, creq).await?;
        match resp.body {
            Some(Resp::Thumb(r)) => Ok(r),
            Some(Resp::Error(e)) => Err(CtrlErr::Peer {
                code: e.code,
                message: e.message,
            }),
            _ => Err(CtrlErr::Internal("意外的 ctrl 响应体".into())),
        }
    }

    /// 经枢纽建立会话(V3-5 打洞编舞收敛点):先订阅(对端信令不会早于
    /// 订阅窗口)→ CtrlConnect(V3-5 Stage B 起携 `mux: true`——本端能说
    /// 标签模式;旧端 proto3 未知字段忽略,互通不破)→ 等 CtrlAccept
    /// (解 `mux` 应答位 = 对端同为新端;旧端缺省 false)→ 建双角色端点 →
    /// 互发 Candidates → 互拨段按 `allow_relay` 分流([`punch_selector`]):
    /// `true` 走 connect_with_fallback(直连穷尽且中继资格在手走服务端
    /// 中继,v2-P1c 第二刀),`false` 直调 punch_connect 纯直连(预热
    /// direct-only 变体,spec V3-5 §3.1(4):打不通即失败,不烧服务端
    /// 中继)。返回 (端点, 连接, 中继标记, 协商 mux 位):直连恒中继
    /// None,中继兜底命中 Some(RelayPath);**mux 位是对端应答的协商位,
    /// 未与中继标记合成**——入池位/发送位由调用方过 [`pool_mux`]/
    /// [`request_send_mode`](协商成功但走中继兜底 → 裸,Review Focus 1);
    /// 端点随连接保活(调用方入池/持有),中继标记随 warm_insert 入条目。
    /// **不做池命中判定**(调用方先查池;预热/decline 直驱面刻意绕池)。
    /// pub(crate) 供 lib 的 doc(hidden) 测试直驱面(ctrl_dial_fresh)与
    /// 本池 request 消费。
    pub(crate) async fn dial_session(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
        allow_relay: bool,
    ) -> Result<
        (
            quinn::Endpoint,
            quinn::Connection,
            Option<fallback::RelayPath>,
            bool,
        ),
        CtrlErr,
    > {
        // 打洞编舞计数(见字段注):入口 +1,池命中/本机短路的复用路径
        // 不经此,计数即「真打过洞」的观测面。
        self.dial_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // 拨号挂死注入(V4-1b T6 测试缝;入口即计数,与真拨号同形)
        #[cfg(test)]
        if self.dial_hang.load(std::sync::atomic::Ordering::SeqCst) {
            return std::future::pending().await;
        }
        let hub = state.hub();
        let local = |e: anyhow::Error| CtrlErr::Internal(format!("{e:#}"));

        // 先订阅再发信令(Accept/Candidates 不会早于订阅窗口,漏帧即失败)
        let mut rx = hub
            .subscribe()
            .ok_or_else(|| CtrlErr::PeerOffline("信令未在线,无法发起控制通道".into()))?;
        // 中继事件并列订阅(兜底编排的分配推送落点;先订阅后打洞,推送不早
        // 于订阅窗口):None 同「信令未在线」——兜底无从感知。
        let mut relay_rx = hub
            .relay_events()
            .ok_or_else(|| CtrlErr::PeerOffline("信令未在线,无法发起控制通道".into()))?;
        let session = state
            .session()
            .ok_or_else(|| CtrlErr::PeerOffline("未登录".into()))?;
        let me = flow::load_identity(&state.home()).map_err(local)?;

        // 对端公钥:现拉目录(REST 为权威,刚上线的对端才在)+ TOFU 固定。
        // 401 自愈就地轮换并写回(长连跨 24h 令牌过期,同 send 面)。
        let devices = crate::account::fetch_devices_with_refresh(&session, |rotated| {
            state.update_session(rotated.clone())
        })
        .await
        .map_err(local)?;
        let peer_pk = flow::peer_pk_from(&devices, device).map_err(local)?;
        flow::tofu_pin(&state.home(), device, &peer_pk).map_err(local)?;

        let sid = flow::rand_session_id();
        // 会话定界 nonce(v3p7 票②):每握手一份——随 CtrlConnect 带给
        // 响应方(其兜底等推凭它过滤),并随兜底分配请求下发(服务器双帧
        // 回显后两端对上同一串);短窗重发同一 CtrlConnect 同串(sid 同
        // 一握手)。
        let rendezvous = fallback::rendezvous_nonce();
        // CtrlConnect → 等 CtrlAccept:短窗口内重发同一 CtrlConnect(见
        // CTRL_ACCEPT_WINDOW 注),任一次等到即过。协商位从 Accept 解出
        // (对端新端 → true;旧端 proto3 缺省 → false,调用方全程裸路径)。
        let mut negotiated_mux = false;
        for attempt in 0..CTRL_ACCEPT_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(CTRL_ACCEPT_RETRY_PACE).await;
            }
            hub.relay(
                device,
                &seal(
                    &me,
                    &peer_pk,
                    &SignalBody::CtrlConnect {
                        session_id: sid.clone(),
                        // V3-5 Stage B:多流复用协商位恒置(本端能说标签
                        // 模式);是否真走 mux 由对端 Accept 位 ∧ 直连合成
                        // (pool_mux)。
                        mux: true,
                        // 会话定界 nonce(V3-7 票②):本握手的路由标签,
                        // 响应方兜底等推据此精确过滤(空 = 旧端形态,不过滤)
                        rendezvous: rendezvous.clone(),
                    },
                ),
            )
            .await
            .map_err(local)?;
            match tokio::time::timeout(
                CTRL_ACCEPT_WINDOW,
                wait_signal(&mut rx, device, |b| {
                    matches!(b, SignalBody::CtrlAccept { session_id, .. } if *session_id == sid)
                }),
            )
            .await
            {
                Ok(Ok(accept)) => {
                    // 谓词已滤 CtrlConnect 会话匹配的 CtrlAccept,模式
                    // 匹配取 mux 位;其余形态防御性按 false。
                    negotiated_mux = match accept {
                        SignalBody::CtrlAccept { mux, .. } => mux,
                        _ => false,
                    };
                    break;
                }
                Ok(Err(e)) if attempt + 1 == CTRL_ACCEPT_ATTEMPTS => {
                    return Err(CtrlErr::Timeout(format!("{e:#}")));
                }
                Ok(Err(e)) => {
                    tracing::debug!("ctrl: 第 {} 次等待 CtrlAccept 失败: {e:#}", attempt + 1)
                }
                Err(_) if attempt + 1 == CTRL_ACCEPT_ATTEMPTS => {
                    return Err(CtrlErr::Timeout(format!(
                        "等待 {device} 的 CtrlAccept 超时({CTRL_ACCEPT_ATTEMPTS} 次尝试)"
                    )));
                }
                Err(_) => tracing::debug!("ctrl: 第 {} 次等待 CtrlAccept 超窗,重发", attempt + 1),
            }
        }

        // Accept 后建双角色端点,回发本端 Candidates,再等对端 Candidates,互拨
        let (ep, mine, nat_symmetric, _stun_ok) =
            flow::setup_punch_endpoint(&me, device, &peer_pk, &hub.stun(), self.tuning)
                .await
                .map_err(local)?;
        hub.relay(
            device,
            &seal(
                &me,
                &peer_pk,
                &SignalBody::Candidates {
                    session_id: sid.clone(),
                    addrs: mine.iter().map(|a| a.to_string()).collect(),
                },
            ),
        )
        .await
        .map_err(local)?;
        let theirs = wait_signal(&mut rx, device, |b| {
            matches!(b, SignalBody::Candidates { session_id, .. } if *session_id == sid)
        })
        .await
        .map_err(|e| CtrlErr::Timeout(format!("{e:#}")))?;
        let theirs = match theirs {
            SignalBody::Candidates { addrs, .. } => flow::parse_candidates(&addrs),
            other => return Err(CtrlErr::Internal(format!("意外的信令体 {other:?}"))),
        };

        let mut allowed: HashMap<String, VerifyingKey> = HashMap::new();
        allowed.insert(device.to_string(), peer_pk);
        // 互拨段按 allow_relay 分流([`punch_selector`],V3-5 direct-only
        // 变体):true 维持 connect-with-fallback(与传输面 send_round 同形:
        // 两侧端点/白名单/候选交换流程不动,仅互拨段替换),false 直调
        // punch_connect 纯直连——打不通即失败,不烧服务端中继(spec V3-5
        // §3.1(4))。两臂直连败同归今日 punch_err 口径包装(NAT 标签/
        // 候选数,未开通账号行为不变);WithFallback 臂错误三臂按全局约束
        // 映射——RelayDenied(4/5)终局文案收口 fallback;RelayFailed
        // (拒 6 超并发/推送超窗/兜底互拨败)按可重试语义归 Punch。
        let (conn, relay) = match punch_selector(allow_relay) {
            PunchMode::WithFallback => {
                let outcome = fallback::connect_with_fallback(
                    hub,
                    &mut relay_rx,
                    &me,
                    device,
                    &peer_pk,
                    &ep,
                    &theirs,
                    ctrl_punch(self.tuning),
                    FallbackRole::Initiator,
                    RelayPurpose::Ctrl,
                    // 会话定界 nonce(V3-7 票②):与本 CtrlConnect 同串——
                    // 兜底分配请求携入,服务器回显后响应方凭它锁定本握手推送
                    &rendezvous,
                    state.send_opts().fault_force_relay,
                    // 记忆消费+记账开通(V3-6c 2026-11-15 用户裁定,撤 §4.3
                    // 「仅传输面」红线):池空 ∧ warmer 已试败(armed)→ 跳
                    // 打洞等待直进中继——「池里没有就已经说明一直打洞失败,
                    // 何必操作时再等几秒」。fresh 对端(无试败史)照常按需
                    // 打洞(秒通常态,走中继反而慢且占槽);任一直连成功
                    // (暖插入/拨号成)清账回直连。
                    Some(state.punch_memory()),
                )
                .await;
                match outcome {
                    Ok(o) => (o.conn, o.relay),
                    Err(FallbackErr::Direct(e)) => {
                        return Err(CtrlErr::Punch(
                            flow::punch_err(e, nat_symmetric, mine.len()).to_string(),
                        ));
                    }
                    Err(FallbackErr::RelayDenied { code }) => {
                        return Err(CtrlErr::Internal(fallback::denied_message(code)));
                    }
                    Err(FallbackErr::RelayFailed(m)) => return Err(CtrlErr::Punch(m)),
                }
            }
            PunchMode::DirectOnly => {
                // 纯直连互拨原语直调(与 fallback 直连段同参同调优),中继
                // 标记恒 None;force_relay 注错仅属兜底编排面,本臂不存在。
                let conn = punch::punch_connect(
                    &ep,
                    &me,
                    &allowed,
                    &peer_pk,
                    &theirs,
                    &ctrl_punch(self.tuning),
                )
                .await
                .map_err(|e| {
                    CtrlErr::Punch(flow::punch_err(e, nat_symmetric, mine.len()).to_string())
                })?;
                (conn, None)
            }
        };
        Ok((ep, conn, relay, negotiated_mux))
    }

    /// 池条目连接克隆(warm.rs 预热器 death watcher 消费面,V3-5 T5):
    /// Some = 该设备条目在场的连接克隆(活死不过滤——watcher 持死连接
    /// `closed()` 立即就绪,走退避重打自洽,与 [`Self::warm_state`] 同款
    /// 直读口径);None = 无该设备条目。
    pub(crate) fn warm_conn(&self, device: &str) -> Option<quinn::Connection> {
        self.conns.lock().unwrap().get(device).map(|p| p.conn.clone())
    }

    /// 预热直驱(warm.rs 预热器消费面,V3-5 T5,spec §3.1(2)/(3)/(4)):
    /// per-device 单飞(与 request 同锁,预热与用户请求不双打洞)→ 池内
    /// 已有该设备活连接即 Ok(预热幂等,无事可做;死条目照 request 驱逐
    /// 口径显式 close 后落出)→ 否则 direct-only 编舞
    /// (`dial_session(allow_relay=false)`,打不通即失败,绝不烧服务端
    /// 中继)→ 产物经 [`Self::warm_insert`] 入池(留活弃新;直连入池后
    /// 挂本端 serve 双职责,spec §3.1(3)「单侧主动即暖双方」——对端暖池
    /// 命中后反向浏览免打洞)。失败经 `CtrlErr::rpc()` 串文案上抛(warmer
    /// 按退避态机重打,不区分失败形态)。不另做离线预检:调用方(warmer
    /// targets)已筛在线,竞态翻转由编舞失败 + 退避自然收口。
    pub(crate) async fn ensure_warm(
        &self,
        state: &Arc<DaemonState>,
        device: &str,
    ) -> Result<(), String> {
        // 单飞:std 锁内取锁 Arc 即放(锁不跨 await),编舞全程持 tokio 锁
        let lock = self.device_lock(device);
        let _guard = lock.lock().await;
        // 池活即 Ok:已有该设备活连接,预热幂等无事可做;死条目先清
        // (显式 close 恢复「驱逐 = 连接关」确定性,与 request 驱逐同口径)。
        let cached: Option<PooledConn> = self.conns.lock().unwrap().get(device).cloned();
        if let Some(pooled) = cached {
            if conn_alive(&pooled.conn) {
                return Ok(());
            }
            if let Some(evicted) = self.conns.lock().unwrap().remove(device) {
                evicted.conn.close(0u32.into(), b"");
            }
        }
        // direct-only 编舞(预热绝不烧服务端中继,spec §3.1(4));DirectOnly
        // 臂中继标记恒 None,入池 mux 位合成式退化为协商位(pool_mux 的
        // 直连臂)。新新对端的暖连即 mux 条目(T5 传输暖闸按位消费)。
        let (ep, conn, relay, mux) = self
            .dial_session(state, device, false)
            .await
            .map_err(|e| e.rpc().1)?;
        let mux_bit = pool_mux(mux, relay.is_some());
        if self.warm_insert(device, ep, conn.clone(), relay, mux_bit) {
            // 直连入池 → 本端挂 serve 双职责(与 request 收口同一段,
            // spawn_initiator_serve 剪 opaque 环的缘由见其注)。
            spawn_initiator_serve(conn, state.clone(), device, mux_bit);
        }
        Ok(())
    }
}

/// 目录快照离线预检:无快照/条目缺失/online=false 一律视为离线。
/// 快照与公钥缓存同源刷新,缺失条目打洞也无从解析公钥,报离线最诚实。
fn device_online(state: &DaemonState, device: &str) -> bool {
    state
        .devices()
        .and_then(|list| {
            list.iter()
                .find(|d| d["device_id"].as_str() == Some(device))
                .cloned()
        })
        .map(|d| d["online"].as_bool().unwrap_or(false))
        .unwrap_or(false)
}

/// 发起端 serve 双职责的分离任务挂载([`CtrlPool::request`] 直连入池后
/// 调用):handler 与响应端 serve 同一分发([`handle_ctrl_request`])。
/// 独立成模块级 fn 是编译器约束而非风格:闭包若内联在 `request` 的
/// async 体里,其未来类型经 handle_ctrl_request→jobs(上传驱动 await
/// CtrlPool 方法)→request 自身的 opaque 回指成环(E0391);置模块级后
/// request 协程内型只含本次调用的实参类型,环剪断。`mux` = 入池 mux 位
/// (协商 ∧ 直连):serve 分流见 [`serve_pooled`]。
///
/// V4-2 T6 连接即对账(发起端钩点):本缝是「本端拨号建立直连并挂 serve」
/// 的四个收口点(request 新拨/preview 新拨/ensure_warm/验证缝换新)的
/// 统一挂载面,在此触发该对端的 reconcile(冷却 + 单飞在 sync actor 内
/// 收口,多钩点并发触发幂等)——预热路径(ensure_warm)是单侧主动的主
/// 连接源,挂钩在缝内即覆盖,无须逐调用点插桩。
fn spawn_initiator_serve(conn: quinn::Connection, state: Arc<DaemonState>, device: &str, mux: bool) {
    let device = device.to_string();
    crate::clipboard::on_peer_ready(&state, &device);
    tokio::spawn(async move {
        serve_pooled(conn, state, &device, mux).await;
    });
}

/// 池化连接的统一 serve 分流(V3-5 Stage B T3):`mux` →
/// [`crate::mux::serve_conn_mux`](首字节流类型标签分派:TAG_CTRL 走
/// 帧原语 + [`handle_ctrl_request`],TAG_TRANSFER T4 接管);`false` →
/// 既有裸 [`serve_conn`]——旧端条目/中继连接走这里,行为逐字节不变。
/// 挂载点三处(request 新拨收口 / ensure_warm / respond_session 含
/// decline 臂)统一过本缝:decline 连接协商过 mux 就必须 mux serve
/// (它还活着,发起端可能在它上面开 tagged 流——Review Focus 2),绝不
/// 因「未入池」降级裸 serve。模块级 async fn 同样是剪 opaque 环的一环
/// (见 [`spawn_initiator_serve`] 注)。
async fn serve_pooled(conn: quinn::Connection, state: Arc<DaemonState>, device: &str, mux: bool) {
    if mux {
        crate::mux::serve_conn_mux(conn, state, device.to_string()).await;
    } else {
        serve_conn(conn, move |req: CtrlRequest| {
            let st = state.clone();
            // V4-2 T5 起剪切板三臂先落 serve 缝(digest/push 单帧、fetch
            // 流式——纯本店面,不为预览限流买单),None 落 V4-1 流式缝,
            // 再落既有单帧分发;非剪切板请求线上字节逐字节不变(mux 臂与
            // 中继臂同链,三处 serve 面行为一致)。
            async move {
                match crate::clipboard::serve::handle_ctrl_request_reply(&st, req.clone()).await {
                    Some(reply) => reply,
                    None => crate::preview::handle_ctrl_request_reply(st, req).await,
                }
            }
        })
        .await;
    }
}

/// 发送模式分派的小收口(request() 三处发送点共用,[`request_send_mode`]
/// 判定后的执行面):tagged → [`send_request_tagged`](池内 mux 直连,
/// 接收端 mux serve 按标签分派);否则裸 [`send_request`](旧端/中继,
/// 帧格式逐字节不变)。两入口同签名同超时语义,仅流首标签一字节之差
/// (见 transport::ctrl)。
async fn send_request_by_mode(
    conn: &quinn::Connection,
    req: &CtrlRequest,
    tagged: bool,
    timeout: Duration,
) -> Result<CtrlResponse, anyhow::Error> {
    if tagged {
        send_request_tagged(conn, req, timeout).await
    } else {
        send_request(conn, req, timeout).await
    }
}

/// 流式发送模式分派的小收口([`CtrlPool::preview_read_range`] 消费,镜像
/// [`send_request_by_mode`]):tagged → [`send_request_streaming_tagged`]
/// (池内 mux 直连);否则裸 [`send_request_streaming`](中继/旧端条目,
/// 帧格式逐字节不变)。首帧超时语义同单帧面(整体 timeout 有界)。
async fn send_streaming_by_mode(
    conn: &quinn::Connection,
    req: &CtrlRequest,
    tagged: bool,
    timeout: Duration,
) -> Result<CtrlStreamOutcome, anyhow::Error> {
    if tagged {
        send_request_streaming_tagged(conn, req, timeout).await
    } else {
        send_request_streaming(conn, req, timeout).await
    }
}

/// 连接活性:`closed()` future 就绪 = 对端已关闭/连接已死。一次性零等待
/// 轮询(noop waker,不阻塞、不注册唤醒、不跨 await 点——同步 fn,
/// [`CtrlPool::warm_insert`] 的钉死签名要求),池内条目使用前必查。
/// `pub(crate)`:消费面两处——池内判定([`CtrlPool::warm_xfer_conn`] 等)
/// 与 flow.rs 暖臂失败收口的驱逐闸(`warm_evict_wanted`,V3-6 Task 3)。
pub(crate) fn conn_alive(conn: &quinn::Connection) -> bool {
    use std::future::Future as _;
    use std::task::{Context, Poll, Waker};
    let mut cx = Context::from_waker(Waker::noop());
    let mut closed = Box::pin(conn.closed());
    matches!(closed.as_mut().poll(&mut cx), Poll::Pending)
}

/// std-fs 阻塞调用统一收口:落 tokio 阻塞线程池(根卷枚举/整树复制/
/// 回收删除等毫秒~秒级调用直跑会占死异步 worker,饿死同 reactor 的
/// QUIC/信令任务——M3b 携带债清偿)。JoinError(运行时收尾边缘)归
/// Internal,不 panic。
async fn blocking_fs<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, mtdss_core::fs::FsError> + Send + 'static,
) -> Result<T, mtdss_core::fs::FsError> {
    match tokio::task::spawn_blocking(f).await {
        Ok(r) => r,
        Err(e) => Err(mtdss_core::fs::FsError::Internal(format!(
            "阻塞任务收尾失败: {e}"
        ))),
    }
}

/// 本机短路的 core fs 错误映射:与对端 FsError 同语义(CtrlErr::Peer,
/// code 即 fs 稳定码,RPC 层同样加「远端: 」前缀);正式契约 Task 5 收口。
fn local_fs_err(e: mtdss_core::fs::FsError) -> CtrlErr {
    CtrlErr::Peer {
        code: e.code().into(),
        message: e.to_string(),
    }
}

/// usize → proto uint32(批量条目数,u32 上界内必然成立,防御性饱和)。
fn count_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// 数据侧 PathOpFailure → proto PathOpFailure(逐字段拷贝)。
fn proto_failure(f: &mtdss_core::fs::PathOpFailure) -> mtdss_proto::ctrl::PathOpFailure {
    mtdss_proto::ctrl::PathOpFailure {
        path: f.path.clone(),
        code: f.code.clone(),
        message: f.message.clone(),
    }
}

/// delete 结果 → proto DeleteResponse(deleted 计数 + 回收标志 + 逐条失败表)。
fn proto_delete_response(
    deleted: usize,
    recycled: bool,
    failed: &[mtdss_core::fs::PathOpFailure],
) -> mtdss_proto::ctrl::DeleteResponse {
    mtdss_proto::ctrl::DeleteResponse {
        deleted: count_u32(deleted),
        recycled,
        failed: failed.iter().map(proto_failure).collect(),
    }
}

/// move 结果 → proto MoveResponse(moved 计数 + 逐条失败表 + skip 跳过表)。
fn proto_move_response(out: &mtdss_core::fs::MoveOutcome) -> mtdss_proto::ctrl::MoveResponse {
    mtdss_proto::ctrl::MoveResponse {
        moved: count_u32(out.moved.len()),
        failed: out.failed.iter().map(proto_failure).collect(),
        skipped: out.skipped.clone(),
    }
}

/// copy 结果 → proto CopyResponse(copied 计数 + skip 跳过表;fs::copy_paths
/// 任一条失败整批 Err,成功即无失败表条目)。
fn proto_copy_response(out: &mtdss_core::fs::CopyOutcome) -> mtdss_proto::ctrl::CopyResponse {
    mtdss_proto::ctrl::CopyResponse {
        copied: count_u32(out.copied.len()),
        failed: out.failed.iter().map(proto_failure).collect(),
        skipped: out.skipped.clone(),
    }
}

/// proto DirEntry → 数据侧 DirEntryData(逐字段拷贝;children 缺省 None =
/// 旧对端不带子项数,互通面;包裹消息在场 → count;duration_secs 缺省 0 =
/// 未知,V4-1 T21 机会主义填充面)。
fn proto_dir_entry(e: &mtdss_proto::ctrl::DirEntry) -> mtdss_core::fs::DirEntryData {
    mtdss_core::fs::DirEntryData {
        name: e.name.clone(),
        path: e.path.clone(),
        size: e.size,
        mtime_ms: e.mtime_ms,
        atime_ms: e.atime_ms,
        ctime_ms: e.ctime_ms,
        is_dir: e.is_dir,
        children: e.children.map(|c| c.count),
        duration_secs: e.duration_secs,
        // V4-1b T10:缺省 0 = 未知(旧对端不带,机会主义面)
        width: e.width,
        height: e.height,
    }
}

/// 引擎策略 → ctrl proto 策略(逐表拷贝;两型同形,无信令层归一问题)。
fn policy_proto(
    p: &mtdss_core::transport::intake::TransferPolicy,
) -> mtdss_proto::ctrl::TransferPolicy {
    mtdss_proto::ctrl::TransferPolicy {
        skip: p.skip.clone(),
        overwrite: p.overwrite.clone(),
    }
}

/// 空策略 → 线上 None(不带 policy 字段):与旧端请求逐字节同形,响应端
/// 缺省解码即 legacy(M4a-3 互通契约,ctrl_e2e absent-policy 用例钉死)。
fn policy_opt(
    p: &mtdss_core::transport::intake::TransferPolicy,
) -> Option<mtdss_proto::ctrl::TransferPolicy> {
    if p.skip.is_empty() && p.overwrite.is_empty() {
        None
    } else {
        Some(policy_proto(p))
    }
}

/// ctrl proto 策略 → 引擎策略(逐表拷贝)。
fn policy_engine(p: &mtdss_proto::ctrl::TransferPolicy) -> mtdss_core::transport::intake::TransferPolicy {
    mtdss_core::transport::intake::TransferPolicy {
        skip: p.skip.clone(),
        overwrite: p.overwrite.clone(),
    }
}

/// 注册表快照条目 → JobQueryResponse(缺作业 → state="missing",download
/// 驱动据此把「源端已无此作业」按失败收口;error 恒为字符串,成功空串)。
/// `rels` = 作业的预扫 rel 全集(v2-P2 Task 8 回填面:源端 upload 驱动随
/// 响应回给操作端,操作端轮询写回 store;download/remote_copy 的 meta.
/// rels 恒空,自然回空集)。
fn job_query_response(
    snap: Option<&crate::jobs::JobSnap>,
    rels: Vec<String>,
) -> mtdss_proto::ctrl::JobQueryResponse {
    match snap {
        Some(j) => mtdss_proto::ctrl::JobQueryResponse {
            state: j.state.clone(),
            files_done: j.files_done,
            files_total: j.files_total,
            bytes_done: j.bytes_done,
            bytes_total: j.bytes_total,
            error: j.error.clone().unwrap_or_default(),
            rels,
            // 截断账(R7 评审 I-2):源端照片相册的帽截断差额,操作端并入
            // 本端卡片「跳过 N 项」;旧端不识=0(线上缺省,兼容)。
            skipped: j.skipped,
        },
        None => mtdss_proto::ctrl::JobQueryResponse {
            state: "missing".into(),
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            error: "任务不存在".into(),
            rels: Vec::new(),
            skipped: 0,
        },
    }
}

// ---------- 响应端常驻循环 ----------

/// 响应端等订阅的小步步距(防快败热旋;与常驻接收的轮间小歇同规格)。
const RESPONDER_PACE: Duration = Duration::from_millis(500);

/// 活跃 CtrlConnect 会话的 session id 集合(每代际一份):发起端对
/// CtrlAccept 短窗重发**同一** CtrlConnect,无丢失面的定向通道会逐份送达
/// ——同一 sid 必须恰起一个会话任务,重发噪声不得放大成并发打洞(负载下
/// 多会话同时建端点/收集候选会互相挤兑请求预算)。guard 随会话任务结束
/// (drop)释放该 sid。
type LiveSids = Arc<Mutex<HashSet<Vec<u8>>>>;

/// sid 占位守卫:被 spawn 的会话任务持有,任务收尾即从活跃集合释放。
struct SidGuard {
    live: LiveSids,
    sid: Vec<u8>,
}

impl Drop for SidGuard {
    fn drop(&mut self) {
        self.live.lock().unwrap().remove(&self.sid);
    }
}

/// 响应端常驻任务:登录后取枢纽的 CtrlConnect 定向通道(随代际安装即
/// 存在,取件晚于上线的窗口里来件在通道缓冲排队——广播无订阅者即丢,
/// 来件请求不可丢),每条 CtrlConnect(按 sid 去重,见 [`LiveSids`])spawn
/// 一个会话任务(CtrlAccept → punch → serve_conn,见 [`respond_session`]),
/// 多会话并发。通道关闭(代际更替)回外层重取下一代;登出回外层按登录态
/// 重进;未登录自挂起(通知驱动);收尾由 Daemon shutdown abort。
pub(crate) async fn responder_loop(state: Arc<DaemonState>) {
    let mut login_rx = state.login_watch();
    loop {
        // 未登录:通知驱动挂起(不轮询);发送端随 state 常驻,Err 不可达,
        // 防御性返回。
        while !state.logged_in() {
            if login_rx.changed().await.is_err() {
                return;
            }
        }
        // 等连接代际并取 CtrlConnect 定向通道:枢纽连接建立即可取;离线
        // 期间小步轮询等待,登出翻转即分流。
        let mut ctrl_rx = loop {
            if let Some(rx) = state.hub().take_ctrl_rx() {
                break rx;
            }
            tokio::select! {
                _ = tokio::time::sleep(RESPONDER_PACE) => {}
                r = login_rx.changed() => {
                    if r.is_err() {
                        return;
                    }
                }
            }
        };
        // 消费循环:CtrlConnect → spawn 会话(通道只投递 CtrlConnect,防御
        // 分支忽略其余体);同一 sid 去重恰一个会话;通道关闭(代际更替:
        // 断连/登出)回外层重取新代。
        let live: LiveSids = Arc::default();
        loop {
            match ctrl_rx.recv().await {
                Some((from, SignalBody::CtrlConnect { session_id, mux, rendezvous })) => {
                    // 防御:本机请求走 CtrlPool 短路,不存在自拨
                    if Some(from.as_str()) == state.self_device_id().as_deref() {
                        continue;
                    }
                    // 去重:重发的同一 CtrlConnect 不再重复起会话
                    let claimed = live.lock().unwrap().insert(session_id.clone());
                    if !claimed {
                        continue;
                    }
                    let guard = SidGuard {
                        live: live.clone(),
                        sid: session_id.clone(),
                    };
                    let st = state.clone();
                    tokio::spawn(async move {
                        let _guard = guard;
                        // mux = 来件 CtrlConnect 的协商位(发起端能力;旧端
                        // proto3 缺省 false → respond_session 全程裸路径);
                        // rendezvous = 来件的会话定界 nonce(v3p7 票②,旧端
                        // 缺省空 → 等推不过滤)
                        respond_session(st, from, session_id, mux, rendezvous).await;
                    });
                }
                Some(_) => {}
                None => break, // 代际更替(断连/登出):回外层重取新代
            }
        }
    }
}

/// 单会话响应任务:先订阅再发信令 → CtrlAccept(即刻回,不先建端点)→
/// 建双角色端点 → 本端 Candidates → 等对端 Candidates(session id 过滤)→
/// connect_with_fallback(响应方角色:直连穷尽且中继资格在手时等本对端
/// 分配推送,v2-P1c 第二刀)→ 收尾分流(V3-5 T3):**直连接入池**(留活
/// 弃新,`warm_insert`;true 即池条目持连接照旧 serve,false 即 decline
/// ——当次连接限时服务窗后关);**中继连接不入池**(无心跳 60s 自灭,
/// 照旧只 serve)。任一环节失败只告警弃会话,不影响其余会话;会话任务
/// 无返回值,失败即静默收尾。
///
/// `mux` = 来件 CtrlConnect 的协商位(V3-5 Stage B):本端回
/// CtrlAccept{mux:true}(新端恒置——应答位声明本端能说标签模式,旧端
/// 发起端 proto3 忽略之),直连臂的 serve 模式按该位分流([`serve_pooled`]
/// ——发起端在 mux 直连上发 tagged,decline 连接同样协商过 mux,**与
/// 入池连接同一分流**,Review Focus 2);中继臂照旧裸 serve(发起端对
/// 中继兜底连接恒发裸帧,[`request_send_mode`] 的中继臂)。
/// `rendezvous` = 来件 CtrlConnect 携的会话定界 nonce(V3-7 票②,旧端
/// 缺省空串):兜底等推凭「本握手 nonce 精确匹配 ∥ 空」过滤分配推送。
///
/// 编舞按 brief 钉的「等 CtrlAccept → 双方各自建端点 → 互发 Candidates」:
/// Accept 先行让发起端尽早解锁(建端点的候选收集耗时落在两侧 Candidates
/// 窗口,该窗口 10s,远比 Accept 窗口宽裕)。
///
/// 发起端对 CtrlAccept 短窗重发同一 CtrlConnect(`CTRL_ACCEPT_WINDOW`);
/// 响应端按 sid 去重(见 [`LiveSids`]),重发只补投递、不重复起会话——
/// CtrlConnect 的第一份到达即起会话,后续重发在响应端被丢弃。
async fn respond_session(
    state: Arc<DaemonState>,
    from: String,
    session_id: Vec<u8>,
    mux: bool,
    rendezvous: String,
) {
    let hub = state.hub();
    // 先订阅再发信令:对端 Candidates 只会在我方 CtrlAccept 之后到达,
    // 订阅先于 CtrlAccept 即不漏帧。
    let Some(mut rx) = hub.subscribe() else {
        tracing::warn!("ctrl 会话:信令未在线,弃会话");
        return;
    };
    // 中继事件并列订阅(响应方兜底的分配推送落点;None → 弃会话,发起端
    // 下一笔重试自愈)。
    let Some(mut relay_rx) = hub.relay_events() else {
        tracing::warn!("ctrl 会话:信令未在线(中继事件不可订阅),弃会话");
        return;
    };
    let Ok(me) = flow::load_identity(&state.home()) else {
        tracing::warn!("ctrl 会话:加载本机身份失败,弃会话");
        return;
    };
    // 发送方公钥:枢纽缓存(开箱时已经服务器目录解析 + TOFU 固定,常态
    // 必命中;未命中属防御分支,弃会话等重试)
    let Some(peer_pk) = hub.peer_pk(&from) else {
        tracing::warn!("ctrl 会话:来件方 {from} 不在公钥缓存,弃会话");
        return;
    };
    // Accept 先行:发起端等的就是它,刻不容缓。mux 恒置 true(新端能力
    // 声明;旧端发起端忽略未知字段,互通不破)。
    if let Err(e) = hub
        .relay(
            &from,
            &seal(
                &me,
                &peer_pk,
                &SignalBody::CtrlAccept {
                    session_id: session_id.clone(),
                    // V3-5 Stage B:多流复用应答位(新端恒置;旧端发起端
                    // proto3 忽略 → 缺省 false,其发送全程裸)
                    mux: true,
                },
            ),
        )
        .await
    {
        tracing::warn!("ctrl 会话:回 CtrlAccept 失败,弃会话: {e:#}");
        return;
    }
    let (ep, mine, nat_symmetric, _stun_ok) = match flow::setup_punch_endpoint(
        &me,
        &from,
        &peer_pk,
        &hub.stun(),
        state.ctrl().tuning(),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("ctrl 会话:建端点失败,弃会话: {e:#}");
            return;
        }
    };
    if let Err(e) = hub
        .relay(
            &from,
            &seal(
                &me,
                &peer_pk,
                &SignalBody::Candidates {
                    session_id: session_id.clone(),
                    addrs: mine.iter().map(|a| a.to_string()).collect(),
                },
            ),
        )
        .await
    {
        tracing::warn!("ctrl 会话:回 Candidates 失败,弃会话: {e:#}");
        return;
    }
    let theirs = match wait_signal(&mut rx, &from, |b| {
        matches!(b, SignalBody::Candidates { session_id: s, .. } if *s == session_id)
    })
    .await
    {
        Ok(SignalBody::Candidates { addrs, .. }) => flow::parse_candidates(&addrs),
        Ok(other) => {
            tracing::warn!("ctrl 会话:意外的信令体 {other:?},弃会话");
            return;
        }
        Err(e) => {
            tracing::warn!("ctrl 会话:等对端 Candidates 失败,弃会话: {e:#}");
            return;
        }
    };
    let mut allowed: HashMap<String, VerifyingKey> = HashMap::new();
    allowed.insert(from.clone(), peer_pk);
    // punch 段换 connect-with-fallback(响应方角色:直连穷尽且资格在手时在
    // 本会话开头的订阅上等本对端分配推送,与传输面 recv_handshake 同形)。
    // 三条失败臂均只告警弃会话(Direct 臂沿 punch_err 全链保 NAT 标签/
    // 候选数诊断口径);relay=Ok 臂日志带中继标记(relay_dial 的既有日志
    // 锚「中继兜底已建立」已覆盖兜底生效面,此处不重复)。
    match fallback::connect_with_fallback(
        hub,
        &mut relay_rx,
        &me,
        &from,
        &peer_pk,
        &ep,
        &theirs,
        ctrl_punch(state.ctrl().tuning()),
        FallbackRole::Responder,
        RelayPurpose::Ctrl,
        // 会话定界 nonce(v3p7 票②):来件 CtrlConnect 携来的本握手标签
        // ——等推凭它锁定本握手推送(空 = 旧发起端,不过滤)
        &rendezvous,
        state.recv_opts().fault_force_relay,
        // 记忆消费仅发起方(V3-6c 定稿,2026-11-15 第三轮返工):响应方曾试
        // armed 消费(跳段/赛跑两版)——push 按 (peer,purpose) 匹配不分会
        // 话,而 ctrl 面同对端多握手并存是常态(warmer/浏览/重试),armed
        // 响应方的推送窗会偷走其他握手的推送、自己消费陈旧 tag 走死会话
        // (jobs_e2e a2b 基础冒烟被打穿,run 43717633028)。撤回先互拨后
        // 等推的久经考验形态;armed 发起方(用户所在的浏览端)消费保留,
        // 推送到非 armed 响应方走「互拨预算 + 5s 窗收缓冲推」既有路径。
        // 响应方 armed 消费留待「推送会话定界路由」票(sid/tag 定界)。
        None,
    )
    .await
    {
        Ok(o) => {
            tracing::info!("ctrl 会话已打通(from={from}, relay={}, mux={mux})", o.relay.is_some());
            // 连接存活期服务请求;对端退出/网络断即返回(任务收尾)。
            // 中继连接不入池(spec §3.1(5),V3-5 T3 分流):中继调优无心跳,
            // 60s 空闲自灭——常驻会话吃服务器配额;relay 标记在场即照旧
            // 只裸 serve(发起端对中继兜底连接恒发裸帧,见
            // request_send_mode 中继臂),连接随空闲自灭,任务自然收尾。
            if o.relay.is_some() {
                // 裸 serve 的 handler 携 state(Task 7:orchestrate 响应分支
                // 要起本地 upload 作业)——Arc 按流克隆,handler 闭包只要求
                // Send + Sync(与 serve_pooled 裸臂同一形态)。
                // V4-1 field 修复(2026-11-21):中继响应端接 preview 分发缝
                // (handle_ctrl_request_reply)——此前唯一漏接的第四处 serve 面
                // (直连 1766/mux TAG_CTRL 均已接),预览请求 × 中继线落老
                // 分发的编译收口桩臂 → INTERNAL「预览数据面未接线」(探针
                // probe_preview_read_range_over_forced_relay RED 实证)。裸帧
                // 语义不变:发起端对中继恒发裸帧(request_send_mode 中继臂),
                // 流式应答(DataBegin/Chunk/End)走 QUIC 连接与直连同轨。
                let st = state.clone();
                serve_conn(o.conn, move |req: CtrlRequest| {
                    let st = st.clone();
                    // V4-2 T5 起剪切板三臂先落 serve 缝(与裸 serve_pooled/
                    // mux TAG_CTRL 同链同序——中继线不豁免:剪切板同步随
                    // 对端拓扑走中继是常态面,漏接即复刻 V4-1 field 修复
                    // 「第四处 serve 面」的教训),None 落 preview 缝,再落
                    // 既有单帧分发;裸帧语义不变(发起端对中继恒发裸帧)。
                    async move {
                        match crate::clipboard::serve::handle_ctrl_request_reply(&st, req.clone())
                            .await
                        {
                            Some(reply) => reply,
                            None => crate::preview::handle_ctrl_request_reply(st, req).await,
                        }
                    }
                })
                .await;
                return;
            }
            // 直连入池(V3-5 T3,spec §3.1(3) 单侧主动双侧暖):accept 得到
            // 的连接入本机池,反向浏览免打洞。**留活弃新**:池内已有该对端
            // 活连接 → 保留现有,本程连接只服务当次(decline 限时服务,
            // [`WARM_DECLINE_GRACE`] 窗到即关)——杜绝「覆写入池→旧条目出
            // 池连接死→对端 closed→对端重打→再覆写」震荡环。入池成功 =
            // 池条目持端点锚(本地 ep 克隆随条目,serve 返回即弃);decline
            // = 本地 ep 锚持连接过限时窗,窗到随连接一并 drop,对端见连接
            // 关闭。入池 mux 位 = 协商位(直连臂 relay 恒 None,pool_mux
            // 退化恒等);decline 连接**同样**按协商位走 serve_pooled 分流
            // ——它协商过 mux,发起端可能在它上面开 tagged 流(Review
            // Focus 2),裸 serve 会把标签字节当长度前缀读。
            let inserted = state
                .ctrl()
                .warm_insert(&from, ep.clone(), o.conn.clone(), None, mux);
            if inserted {
                // V4-2 T6 连接即对账(被动侧钩点):accept 入池即触发本端
                // 对该对端的 reconcile——大 pk 侧从不主动拨(单侧主动由公
                // 钥序破缺),被动侧的对账由此缝驱动;发起端的挂钩在
                // spawn_initiator_serve 缝(直连)/request 拨号臂(中继)。
                // 单侧对账已双向收敛(fetch 全量 + 尾推),双侧触发是幂等
                // 加速(冷却 + 单飞收口,不双跑)。
                crate::clipboard::on_peer_ready(&state, &from);
                serve_pooled(o.conn, state, &from, mux).await;
            } else {
                let grace = warm_decline_grace();
                tracing::info!(from = %from, ?grace, "ctrl 池已有该对端活连接,当次连接限时服务(decline)");
                tokio::select! {
                    () = serve_pooled(o.conn, state, &from, mux) => {}
                    _ = tokio::time::sleep(grace) => {
                        tracing::info!(from = %from, "ctrl decline 限时窗到,关闭当次连接");
                    }
                }
            }
        }
        Err(FallbackErr::Direct(e)) => {
            tracing::warn!(
                "ctrl 会话:直连打洞失败且无兜底,弃会话: {:#}",
                flow::punch_err(e, nat_symmetric, mine.len())
            );
        }
        Err(FallbackErr::RelayDenied { code }) => {
            tracing::warn!(
                "ctrl 会话:中继兜底被拒,弃会话: {}",
                fallback::denied_message(code)
            );
        }
        Err(FallbackErr::RelayFailed(m)) => {
            tracing::warn!("ctrl 会话:中继兜底失败,弃会话: {m}");
        }
    }
}

/// CleanupOutbox 的收件箱形态判定(smoke 票⑦,V3-7):dir 为收件箱哨兵
/// 或(unix)收件箱 vpath = 清理面是收件暂存区而非字面路径。vpath 常量
/// cfg(unix)(与路由消费面同门——Windows 桌面无该路由,不参与编译);
/// 哨兵跨平台恒识。
fn cleanup_dir_is_inbox(dir: &str) -> bool {
    #[cfg(unix)]
    {
        dir == mtdss_core::transport::intake::INBOX_SENTINEL || dir == crate::roots::INBOX_VPATH
    }
    #[cfg(not(unix))]
    {
        dir == mtdss_core::transport::intake::INBOX_SENTINEL
    }
}

/// ctrl 请求分发(serve_conn 的 async handler):version 不符 →
/// UNSUPPORTED_VERSION(ok=false);List/Stat/Delete/Move/Copy → core fs,
/// fs 调用一律经 [`blocking_fs`] 落阻塞线程池(见其注);Orchestrate/
/// CancelJob/JobQuery(Task 7)→ 作业注册表(orchestrate 在**本机**起
/// 回显 job_id 的 upload 作业,拒绝不按错误上抛、原样带回 accepted=false
/// 与 detail);CleanupOutbox(spec §5.3)→ dir 同 list/stat 口径校验后
/// 跑 intake::cleanup_rels;Move/Copy 臂在 policy 转换后即校验策略上限
/// (与发起端 [`check_policy_limits`] 对称,超限 POLICY_LIMIT)。FsError
/// 原码透传,截断标志原样携带,批量逐条失败表随响应携带。请求读不出/
/// 响应写不出由 serve_conn 逐流兜底。
/// ctrl 请求的本机路径授权守卫(v2-P5 T2):按臂提取路径参数逐个过
/// [`RootGuard::check`];未配置直通(内部 check 即 Ok)。首个越界路径的
/// 文案即拒因。Orchestrate/CancelJob/JobQuery 无本机路径面(前者在 jobs
/// 面收口),直通。
/// 授权根守卫收口(pub(crate):preview::handle_ctrl_request_reply 流式
/// 分发缝复用同一守卫面,file_read_range 不绕行)。
pub(crate) fn guard_local_paths(
    state: &DaemonState,
    body: Option<&mtdss_proto::ctrl::ctrl_request::Body>,
) -> Result<(), String> {    use mtdss_proto::ctrl::ctrl_request::Body as Req;
    let Some(body) = body else {
        return Ok(());
    };
    let guard = state.guard();
    // 照片虚拟路径判定(R7):`/照片图库` 前缀(词法规范化后)。
    let photo_path = |p: &str| crate::photo::photo_vpath(p).is_some();
    // 变更面对照片虚拟路径一律拒(只读来源;与 photo_serve 开关无关——
    // 虚拟路径本就不是合法 fs 面,拒绝先于授权守卫给出明确文案)。
    let reject_photo_write = |p: &str| {
        Err(format!("照片图库为只读来源,不支持该操作: {p}"))
    };
    // 服务桥 vpath 判定(V3-4 §4.1):与守卫桥臂同一口径(bridge_route,
    // 词法规范化 + 整组件前缀)。变更面(移/复制)一律拒——bridge vpath
    // 是 App 应答式只读来源,非本机路径面;**delete 是唯一例外**(分发处
    // 路由 fs.serve_delete,整树语义在 App 侧 SAF);收件清理(CleanupOutbox)
    // 的**收件箱形态**例外(smoke 票⑦:路由收件暂存区,见
    // [`cleanup_dir_is_inbox`]),其余 dir 照拒。
    let serve_path = |p: &str| guard.bridge_route(p).is_some();
    let reject_serve_write = |p: &str| {
        Err(format!("服务桥目录为只读来源,不支持该操作: {p}"))
    };
    match body {
        // List 的空路径 = 根列表(T13b 修#7):授权形态下不按集外拒,由
        // 分发处合成授权根虚拟列表(见 handle_ctrl_request List 臂);
        // 未配置形态本就直通(分发处走既有 fs::root_listing 卷列表)。
        Req::List(r) if r.path.is_empty() => Ok(()),
        // List/Stat 的照片虚拟路径(R7):不经授权守卫(桥可用性即授权,
        // App 只在照片权限授予时应答);photo_serve 关(桌面/Android)落
        // 既有守卫按集外拒(行为逐字节不变)。
        Req::List(r) if photo_path(&r.path) => match state.photo() {
            Some(_) => Ok(()),
            None => guard.check(Path::new(&r.path)),
        },
        Req::Stat(r) if photo_path(&r.path) => match state.photo() {
            Some(_) => Ok(()),
            None => guard.check(Path::new(&r.path)),
        },
        // List/Stat 的服务桥 vpath(V3-4 §4.1):守卫桥臂本就放行(注册即
        // 授权),此处直通——分发处路由服务桥(桥不可用按 NOT_FOUND 诚实
        // 报错,不挂死)。
        Req::List(r) if serve_path(&r.path) => Ok(()),
        Req::Stat(r) if serve_path(&r.path) => Ok(()),
        Req::List(r) => guard.check(Path::new(&r.path)),
        Req::Stat(r) => guard.check(Path::new(&r.path)),
        Req::Delete(r) => {
            // delete 是 bridge vpath 的唯一变更面例外:守卫照常收口(桥臂
            // 放行注册 vpath,fs 臂拒集外),分发处按 serve_path 分流。
            for p in &r.paths {
                if photo_path(p) {
                    reject_photo_write(p)?;
                }
                guard.check(Path::new(p))?;
            }
            Ok(())
        }
        Req::Move(r) => {
            for pair in &r.pairs {
                for p in [&pair.from, &pair.to] {
                    if photo_path(p) {
                        reject_photo_write(p)?;
                    }
                    if serve_path(p) {
                        reject_serve_write(p)?;
                    }
                    guard.check(Path::new(p))?;
                }
            }
            Ok(())
        }
        Req::Copy(r) => {
            for p in &r.paths {
                if photo_path(p) {
                    reject_photo_write(p)?;
                }
                if serve_path(p) {
                    reject_serve_write(p)?;
                }
                guard.check(Path::new(p))?;
            }
            if photo_path(&r.dir) {
                reject_photo_write(&r.dir)?;
            }
            if serve_path(&r.dir) {
                reject_serve_write(&r.dir)?;
            }
            guard.check(Path::new(&r.dir))
        }
        Req::CleanupOutbox(r) => {
            // 收件箱形态(smoke 票⑦,V3-7):dir = 收件箱哨兵或(unix)
            // 收件箱 vpath 时,清理面不是字面路径而是**收件暂存区**(桥
            // 形态收件轮的记录/`.part`/终件都在 `{home}/inbox-staging`)——
            // 不是 fs 变更,不经照片/服务桥只读拒绝与授权根检查(执行面
            // 在 handle 臂按同判定路由收件箱清理)。
            if cleanup_dir_is_inbox(&r.dir) {
                return Ok(());
            }
            if photo_path(&r.dir) {
                reject_photo_write(&r.dir)?;
            }
            if serve_path(&r.dir) {
                reject_serve_write(&r.dir)?;
            }
            guard.check(Path::new(&r.dir))
        }
        Req::Orchestrate(_)
        | Req::CancelJob(_)
        | Req::JobQuery(_) => Ok(()),
        // V4-1 预览三组(T1 仅协议面,handler 归 T3/T7/T12):按需读/缩略
        // 图/转码 open 都是本机路径读取面,守卫同 List/Stat 口径(授权集
        // 内放行,集外 INVALID_PATH 原码拒);segment/cancel 无本机路径面,
        // 直通(实现面挂 session 注册表,spec §4)。
        // FileReadRange/Thumb 的照片虚拟路径(T8/T9 读面;对齐 List/Stat
        // 照片臂口径):桥可用即放行(seek 源桥/缩略图桥先行、导出件回退
        // 都在读面路由)——photo_serve 关落既有守卫按集外拒,行为逐字节
        // 不变。
        Req::FileReadRange(r) if photo_path(&r.path) => match state.photo() {
            Some(_) => Ok(()),
            None => guard.check(Path::new(&r.path)),
        },
        // FileReadRange/Thumb 的服务桥 vpath(V4-1 T3/T7,对齐 List/Stat
        // 直通臂):守卫桥臂本就放行(注册即授权),此处直通——分发处
        // (preview::handle_ctrl_request_reply)路由服务桥导出件回退(读
        // 面流式回;缩略图面以其真实落盘临时件出图;桥不可用按预览面降
        // 级语义诚实呈现,不挂死)。
        Req::FileReadRange(r) if serve_path(&r.path) => Ok(()),
        Req::FileReadRange(r) => guard.check(Path::new(&r.path)),
        Req::Thumb(r) if photo_path(&r.path) => match state.photo() {
            Some(_) => Ok(()),
            None => guard.check(Path::new(&r.path)),
        },
        Req::Thumb(r) if serve_path(&r.path) => Ok(()),
        Req::Thumb(r) => guard.check(Path::new(&r.path)),
        // RenditionOpen 的照片/桥 vpath(V4-1 T12,对齐 FileReadRange/Thumb
        // 直通臂口径):读面路由(preview::rendition::rendition_open_reply)
        // 按 vpath 走桥/照片导轨(单快照对齐 read_range)——照片臂桥可用即
        // 放行(photo_serve 关落既有守卫按集外拒,行为逐字节不变);桥臂
        // 注册即授权直通。集外照旧 INVALID_PATH。
        Req::RenditionOpen(r) if photo_path(&r.path) => match state.photo() {
            Some(_) => Ok(()),
            None => guard.check(Path::new(&r.path)),
        },
        Req::RenditionOpen(r) if serve_path(&r.path) => Ok(()),
        Req::RenditionOpen(r) => guard.check(Path::new(&r.path)),
        Req::RenditionSegment(_) | Req::RenditionCancel(_) => Ok(()),
        // 剪切板三组(V4-2,Task 1 落 proto):无本机路径面,授权守卫
        // 直通;同步语义在 serve 模块收口(T5 接线,serve 双缝链头与直驱
        // 臂共用)。
        Req::ClipboardDigest(_) | Req::ClipboardFetch(_) | Req::ClipboardPush(_) => Ok(()),
    }
}

pub(crate) async fn handle_ctrl_request(state: Arc<DaemonState>, req: CtrlRequest) -> CtrlResponse {
    use mtdss_proto::ctrl::ctrl_request::Body as Req;
    use mtdss_proto::ctrl::ctrl_response::Body as Resp;
    if req.version != mtdss_proto::CTRL_VERSION {
        return err_response(
            "UNSUPPORTED_VERSION",
            format!(
                "unsupported ctrl version {} (expected {})",
                req.version,
                mtdss_proto::CTRL_VERSION
            ),
        );
    }
    // 授权根守卫(v2-P5 T2,spec §3「授权目录集」):ctrl 各臂解析的
    // **本机**路径(浏览/读/删/移/复制/收件区清理)必须落在授权集内,
    // 集外与 `..` 逃逸一律拒;未配置(桌面默认)直通,行为逐字节不变。
    // 拒绝按 INVALID_PATH 原码回(与既有路径面同码,老发起端零适配);
    // Orchestrate 例外——其源读取在 jobs 面(start_upload_internal)收口,
    // 走 accepted=false 业务拒绝形态,不在此重复报错路径。
    if let Err(msg) = guard_local_paths(&state, req.body.as_ref()) {
        return err_response("INVALID_PATH", msg);
    }
    let result: Result<Resp, mtdss_core::fs::FsError> = match req.body {
        Some(Req::List(r)) if r.path.is_empty() && state.guard().enabled() => {
            // 授权根虚拟列表(2026-11-01 T13b 修#7):授权形态下对端列根
            // 不再 INVALID_PATH 拒——把授权根自身列成目录条目,对端得以
            // 发现收件箱/信任目录并下钻(集内子路径照旧过守卫)。合成条
            // 目路径 = 规范化授权根,`stat` 同路径直达(守卫放行根自身)。
            // 未配置(桌面默认)不进此臂,落到既有 fs::root_listing 卷列
            // 表,行为逐字节不变。合成面逐根 stat + 子项计数(R2 修:
            // 评审 Minor 1——与其他 fs 调用同口径经 blocking_fs 落阻塞线
            // 程池,网络型根(iCloud Drive 等)的 stat/read_dir 可达秒级,
            // 直跑会占死异步 worker,T5b 卷列表 child_count 同款教训)。
            let guard = state.guard().clone();
            let mut listing = match blocking_fs(move || Ok(guard.roots_listing())).await {
                Ok(Some(out)) => out,
                // enabled 形态下 roots_listing 恒 Some;None 防御臂沿既有
                // 回退(根路径 list_dir 语义),行为不变。
                Ok(None) => {
                    let out = blocking_fs(move || mtdss_core::fs::list_dir(&r.path)).await;
                    match out {
                        Ok(out) => out,
                        Err(e) => return err_response(e.code(), e.to_string()),
                    }
                }
                Err(e) => return err_response(e.code(), e.to_string()),
            };
            // 照片图库虚拟根(R7 Ruling P):桥在场即探一次(0x06 列根 =
            // 相册列表,顺带落缓存)——可用 → 根条目(children = 相册数)
            // 与授权根并列;不可用(未授权/超时)→ None,根隐藏(下次访问
            // 自然重探)。
            if let Some(photo) = state.photo() {
                if let Some(entry) = photo.root_listing_entry().await {
                    listing.entries.push(entry);
                    // 目录优先 + 名称字节升序(core sort_entries 同口径;
                    // 与授权根合列后重排一次)
                    listing.entries.sort_by(|a, b| {
                        let dir = b.is_dir.cmp(&a.is_dir);
                        dir.then_with(|| a.name.as_bytes().cmp(b.name.as_bytes()))
                    });
                }
            }
            // 服务桥根可见性(V3-4 §4.1):roots_listing 已合成 visible 桥根
            // 条目(children 惰性 None);桥不可达(App 未应答/超时,桥级
            // 负缓存 TTL 内不重探)→ 桥根隐藏;App 拒答(ok:false)→ 仅该
            // 根隐藏(桥仍在,其余根照常)。photo 根探针同款哲学——对端根
            // 列表不出现死桥根,重试自然重探(每次访问都是新请求)。
            if let Some(serve) = state.serve() {
                let guard = state.guard();
                let mut i = 0;
                while i < listing.entries.len() {
                    let path = listing.entries[i].path.clone();
                    match guard.bridge_route(&path) {
                        Some(hit) => {
                            if serve.root_probe(&hit.root).await {
                                i += 1;
                            } else {
                                listing.entries.remove(i);
                            }
                        }
                        None => i += 1,
                    }
                }
            }
            Ok(Resp::List(mtdss_proto::ctrl::ListResponse {
                entries: listing.entries.iter().map(entry_proto).collect(),
                truncated: listing.truncated,
            }))
        }
        // 照片图库虚拟根下钻列表(R7):`/照片图库[/相册]` → 0x06 桥列表,
        // 条目路径合成完整虚拟路径;桥不可用 → NOT_FOUND(文案携因,对端
        // 原码透传)。形状/排序/错误文案单源在 photo::list_vpath(V3-6
        // Task 21 起与本机 api 照片臂共用)。
        Some(Req::List(r)) if crate::photo::photo_vpath(&r.path).is_some() => {
            let Some(photo) = state.photo() else {
                return err_response("INVALID_PATH", "照片桥未启用".into());
            };
            let sub = crate::photo::photo_vpath(&r.path).unwrap_or_default();
            match crate::photo::list_vpath(&photo, &sub).await {
                Ok(out) => Ok(Resp::List(mtdss_proto::ctrl::ListResponse {
                    entries: out.entries.iter().map(entry_proto).collect(),
                    truncated: out.truncated,
                })),
                Err(e) => Err(e),
            }
        }
        // 照片图库单查(R7):缓存命中即回、miss 重列父目录(photo::stat);
        // 根自身 = 合成条目(相册数 children)。
        Some(Req::Stat(r)) if crate::photo::photo_vpath(&r.path).is_some() => {
            let Some(photo) = state.photo() else {
                return err_response("INVALID_PATH", "照片桥未启用".into());
            };
            match photo.stat(&r.path).await {
                Ok(d) => Ok(Resp::Stat(mtdss_proto::ctrl::StatResponse {
                    entry: Some(entry_proto(&d)),
                })),
                Err(e) => Err(e),
            }
        }
        // 列表(V3-4 §4.1 服务桥分区,守卫**单快照**路由——Delete/根列表
        // 臂同款):bridge vpath → 0x08 桥列表,条目路径合成完整 vpath
        // (可直接再下钻/作下载源),缓存不设——每次实问;桥不可用/拒答 →
        // NOT_FOUND(文案携因,对端原码透传,不挂死)。非桥路径落既有 fs
        // 管线,行为不变。**不得**用「match 守卫判桥 + 臂体二次读守卫」的
        // 双读形:roots.set 热换竞窗下二次读可换出 None,expect 即 panic
        // (分发任务死 = 对端挂死,违「不挂死」纪律;评审 Important 修)。
        Some(Req::List(r)) => {
            let guard = state.guard();
            if let Some(hit) = guard.bridge_route(&r.path) {
                let Some(serve) = state.serve() else {
                    return err_response("INVALID_PATH", "服务桥未启用(无 bridge 根注册)".into());
                };
                match serve.list(&hit.root, &hit.sub).await {
                    Ok((entries, truncated)) => {
                        let mut out: Vec<mtdss_core::fs::DirEntryData> = entries
                            .iter()
                            .map(|e| mtdss_core::fs::DirEntryData {
                                name: e.name.clone(),
                                path: crate::serve::join_vpath(&hit.root, &hit.sub, &e.name),
                                size: e.size,
                                mtime_ms: e.mtime_ms,
                                // SAF/桥面无 a/c 时间元数据(MediaStore 未取,旧端 0)
                                atime_ms: 0,
                                ctime_ms: 0,
                                is_dir: e.is_dir,
                                children: e.children,
                                // SAF 树无在册时长元数据:T21 机会主义裁定的不填面
                                duration_secs: 0.0,
                                width: 0,
                                height: 0,
                            })
                            .collect();
                        // 目录优先 + 名称字节升序(fs sort_entries 同口径)
                        out.sort_by(|a, b| {
                            let dir = b.is_dir.cmp(&a.is_dir);
                            dir.then_with(|| a.name.as_bytes().cmp(b.name.as_bytes()))
                        });
                        Ok(Resp::List(mtdss_proto::ctrl::ListResponse {
                            entries: out.iter().map(entry_proto).collect(),
                            truncated,
                        }))
                    }
                    Err(m) => Err(mtdss_core::fs::FsError::NotFound(format!(
                        "服务目录不可用: {m}"
                    ))),
                }
            } else {
                blocking_fs(move || mtdss_core::fs::list_dir(&r.path))
                    .await
                    .map(|out| {
                        Resp::List(mtdss_proto::ctrl::ListResponse {
                            entries: out.entries.iter().map(entry_proto).collect(),
                            truncated: out.truncated,
                        })
                    })
            }
        }
        // 单查(V3-4 §4.1,单快照路由同上;缓存不设):子路径 = 列父目录
        // 找条目;根自身 = 探活成功即合成(children 惰性 None,与根列表条
        // 目同形)。非桥路径落既有 fs 管线。
        Some(Req::Stat(r)) => {
            let guard = state.guard();
            if let Some(hit) = guard.bridge_route(&r.path) {
                let Some(serve) = state.serve() else {
                    return err_response("INVALID_PATH", "服务桥未启用(无 bridge 根注册)".into());
                };
                match serve.stat(&hit.root, &hit.sub, &hit.name).await {
                    Ok(d) => Ok(Resp::Stat(mtdss_proto::ctrl::StatResponse {
                        entry: Some(entry_proto(&d)),
                    })),
                    Err(e) => Err(e),
                }
            } else {
                blocking_fs(move || mtdss_core::fs::stat_path(&r.path))
                    .await
                    .map(|d| {
                        Resp::Stat(mtdss_proto::ctrl::StatResponse {
                            entry: Some(entry_proto(&d)),
                        })
                    })
            }
        }
        // 删除(V3-4 §4.1 服务桥分区):bridge vpath → fs.serve_delete(App
        // 侧 SAF **递归整树删**,一次调用;真路径照旧 fs::delete_paths)。
        // 批不半途弃废(逐条失败表随响应);桥删恒永久删(SAF 无回收设
        // 施,recycled 只由 fs 面贡献)。
        Some(Req::Delete(r)) => {
            let mut bridge: Vec<(String, crate::roots::BridgeHit)> = Vec::new();
            let mut fs_paths: Vec<String> = Vec::new();
            {
                let guard = state.guard();
                for p in &r.paths {
                    match guard.bridge_route(p) {
                        Some(hit) => bridge.push((p.clone(), hit)),
                        None => fs_paths.push(p.clone()),
                    }
                }
            }
            let mut deleted: usize = 0;
            let mut recycled = false;
            let mut failed: Vec<mtdss_core::fs::PathOpFailure> = Vec::new();
            if !bridge.is_empty() {
                let Some(serve) = state.serve() else {
                    return err_response("INVALID_PATH", "服务桥未启用(无 bridge 根注册)".into());
                };
                for (raw, hit) in &bridge {
                    match serve.delete(&hit.root, &hit.sub).await {
                        Ok(true) => deleted += 1,
                        Ok(false) => failed.push(mtdss_core::fs::PathOpFailure {
                            path: raw.clone(),
                            code: "NOT_FOUND".into(),
                            message: "服务目录不存在或已删除".into(),
                        }),
                        Err(crate::serve::ServeErr::Refused(m)) => {
                            failed.push(mtdss_core::fs::PathOpFailure {
                                path: raw.clone(),
                                code: "PERMISSION_DENIED".into(),
                                message: format!("App 删除被拒: {m}"),
                            })
                        }
                        Err(e) => failed.push(mtdss_core::fs::PathOpFailure {
                            path: raw.clone(),
                            code: "INTERNAL".into(),
                            message: e.to_string(),
                        }),
                    }
                }
            }
            if !fs_paths.is_empty() {
                let force = r.force_permanent;
                match blocking_fs(move || mtdss_core::fs::delete_paths(&fs_paths, force)).await {
                    Ok((d, rec, f)) => {
                        deleted += d;
                        recycled |= rec;
                        failed.extend(f);
                    }
                    // 设施级批失败(回收不可用等)沿既有整批错误口径上抛
                    Err(e) => return err_response(e.code(), e.to_string()),
                }
            }
            Ok(Resp::Delete(proto_delete_response(deleted, recycled, &failed)))
        }
        Some(Req::Move(r)) => {
            // policy 缺省(旧端请求)= 空策略 = legacy(move_entries 语义)
            let policy = r.policy.as_ref().map(policy_engine).unwrap_or_default();
            // 策略上限与发起端对称(移交债③):远端来件同样不得超限
            // (合计条数/单条字节),超限 POLICY_LIMIT,fs 变更零发生。
            if let Err(m) = check_policy_limits(&policy) {
                return err_response("POLICY_LIMIT", m);
            }
            blocking_fs(move || {
                let pairs: Vec<(PathBuf, PathBuf)> = r
                    .pairs
                    .into_iter()
                    .map(|p| (PathBuf::from(p.from), PathBuf::from(p.to)))
                    .collect();
                mtdss_core::fs::move_entries_with(&pairs, &policy)
            })
            .await
            .map(|out| Resp::Move(proto_move_response(&out)))
        }
        Some(Req::Copy(r)) => {
            // policy 缺省(旧端请求)= 空策略 = legacy(copy_paths 语义)
            let policy = r.policy.as_ref().map(policy_engine).unwrap_or_default();
            // 策略上限与发起端对称(移交债③),同 Move 臂。
            if let Err(m) = check_policy_limits(&policy) {
                return err_response("POLICY_LIMIT", m);
            }
            blocking_fs(move || {
                let paths: Vec<PathBuf> = r.paths.iter().map(PathBuf::from).collect();
                let dir = PathBuf::from(&r.dir);
                mtdss_core::fs::copy_paths_with(&paths, &dir, &policy)
            })
            .await
            .map(|out| Resp::Copy(proto_copy_response(&out)))
        }
        // 编排(Task 7):源端接受 = 起回显 job_id 的 upload 作业(ConnectRequest
        // 随之带 id 回操作端)。拒绝(路径/目录/策略/未登录/id 撞号)不是
        // 通道错误:accepted=false + detail 原样带回,操作端落作业 failed。
        // old_rels 非空 = 重发编排(v2-P2 Task 8):partial 预检 + dropped
        // 由源端统一清接收端残留,经 accept_orchestration 透传。
        Some(Req::Orchestrate(r)) => {
            let policy = r.policy.as_ref().map(policy_engine).unwrap_or_default();
            match state
                .jobs()
                .accept_orchestration(&state, &r.job_id, &r.to_device, &r.paths, &r.target_dir, policy, &r.old_rels, &r.display_name)
                .await
            {
                Ok(()) => Ok(Resp::Orchestrate(mtdss_proto::ctrl::OrchestrateResponse {
                    accepted: true,
                    detail: String::new(),
                })),
                Err(m) => Ok(Resp::Orchestrate(mtdss_proto::ctrl::OrchestrateResponse {
                    accepted: false,
                    detail: m,
                })),
            }
        }
        Some(Req::CancelJob(r)) => Ok(Resp::CancelJob(mtdss_proto::ctrl::CancelJobResponse {
            cancelled: state.jobs().cancel(&r.job_id),
        })),
        Some(Req::JobQuery(r)) => {
            let snap = state.jobs().snapshot();
            let rels = state.jobs().job_rels(&r.job_id);
            Ok(Resp::JobQuery(job_query_response(
                snap.iter().find(|j| j.id == r.job_id),
                rels,
            )))
        }
        // 残留清理(spec §5.3):dir 绝对形态校验同 list/stat 口径(NUL/
        // 相对形态 → INVALID_PATH 原码透传;Windows 裸盘符规范化)——规范化
        // 后才落 `.mtdss` 拼接,杜绝 `C:` + join 的盘符相对歧义;执行面是
        // intake::cleanup_rels(身份吻合幂等清,只动隐藏区)。
        // 收件箱形态(smoke 票⑦):路由收件暂存区清理(inbox_dest::
        // cleanup_inbox,与 jobs.rs download 清除臂同源——记录 + `.part` +
        // 已落定未发布终件),修复前此形态被守卫「只读来源」拒(清除传
        // 安卓任务必失败的实机形状)。
        Some(Req::CleanupOutbox(r)) => {
            if cleanup_dir_is_inbox(&r.dir) {
                // 与 flow.rs 接收路由同门(inbox_publish 闸):publish 形态
                // (安卓/iOS)残留 = 收件暂存区三件套(cleanup_inbox);桌面
                // 形态残留 = 默认收件目录的 `.mtdss` 记录面(cleanup_rels,
                // 正式终件绝不触碰)——清理面恒与落点同侧。
                if state.inbox_publish() {
                    let staging = state.inbox_staging();
                    let queries = state.jobs().dest_queries().clone();
                    blocking_fs(move || {
                        Ok(Resp::CleanupOutbox(mtdss_proto::ctrl::CleanupOutboxResponse {
                            cleaned: crate::inbox_dest::cleanup_inbox(
                                &staging,
                                &r.rels,
                                &queries,
                            ),
                        }))
                    })
                    .await
                } else {
                    let dir = state.recv_dir();
                    blocking_fs(move || {
                        Ok(Resp::CleanupOutbox(mtdss_proto::ctrl::CleanupOutboxResponse {
                            cleaned: mtdss_core::transport::intake::cleanup_rels(
                                &mtdss_core::transport::intake::FsDestIo::new(&dir),
                                &r.rels,
                            ),
                        }))
                    })
                    .await
                }
            } else {
                blocking_fs(move || {
                    let dir = mtdss_core::fs::normalize(&r.dir)?;
                    Ok(Resp::CleanupOutbox(mtdss_proto::ctrl::CleanupOutboxResponse {
                        cleaned: mtdss_core::transport::intake::cleanup_rels(
                            &mtdss_core::transport::intake::FsDestIo::new(&dir),
                            &r.rels,
                        ),
                    }))
                })
                .await
            }
        }
        // V4-1 预览三组(handler 归属):file_read_range 流式处理器、
        // thumb 应答与 rendition 三臂(open/segment/cancel)都在分发缝
        // preview::handle_ctrl_request_reply(T3/T7/T12;serve 面两臂统一
        // 过它,版本吻合的本变体不再落到此)。本臂仅直驱遗留防线(绕过
        // 分发缝直调本函数时显形——真变体仍列出,匹配穷尽性与「未走缝即
        // 显形」双保留),INTERNAL 明示未接线;旧端收到未知变体走既有
        // 「缺 body」臂,互通降级语义同 plan Review#5。
        Some(Req::FileReadRange(_))
        | Some(Req::Thumb(_))
        | Some(Req::RenditionOpen(_))
        | Some(Req::RenditionSegment(_))
        | Some(Req::RenditionCancel(_)) => {
            Err(mtdss_core::fs::FsError::Internal("预览数据面未接线".into()))
        }
        // 剪切板三组(V4-2 T5 接线):digest/push 单帧臂经 serve 模块直取
        // 真帧(digest_body/push_body 与 serve 双缝同一真源,行为一致);
        // fetch 是流式臂(DataChunk 每批一帧),单帧 CtrlResponse 承载不了
        // 真流——直驱遗留防线 INTERNAL 明示(沿预览组先例:真变体仍列出,
        // 匹配穷尽性与「未走缝即显形」双保留;真流只走 serve 双缝)。旧端
        // 收到未知变体走既有「缺 body」臂,互通降级语义同 plan Review#5。
        Some(Req::ClipboardDigest(_)) => Ok(Resp::ClipboardDigestResp(
            crate::clipboard::serve::digest_body(&state),
        )),
        Some(Req::ClipboardPush(p)) => {
            match crate::clipboard::serve::push_body(&state, p).await {
                Ok(r) => Ok(Resp::ClipboardPushResp(r)),
                Err(msg) => Err(mtdss_core::fs::FsError::Internal(msg)),
            }
        }
        Some(Req::ClipboardFetch(_)) => Err(mtdss_core::fs::FsError::Internal(
            "剪切板 fetch 为流式臂,仅 serve 双缝回真流(直驱面不承载)".into(),
        )),
        None => Err(mtdss_core::fs::FsError::Internal("ctrl 请求缺 body".into())),
    };
    match result {
        Ok(body) => CtrlResponse {
            version: mtdss_proto::CTRL_VERSION,
            ok: true,
            body: Some(body),
        },
        Err(e) => err_response(e.code(), e.to_string()),
    }
}

/// 错误响应(ok=false,CtrlError{code,message};version 回本端版本,
/// 发起端 send_request 按版本比对即可见新端/旧端差异)。pub(crate):
/// preview 流式分发缝的预览错误面(source_offline 等)同源复用。
pub(crate) fn err_response(code: &str, message: String) -> CtrlResponse {
    CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: false,
        body: Some(mtdss_proto::ctrl::ctrl_response::Body::Error(
            mtdss_proto::ctrl::CtrlError {
                code: code.to_string(),
                message,
            },
        )),
    }
}

/// 数据侧 DirEntryData → proto DirEntry(逐字段拷贝;children 仅目录项
/// 在场,文件/未知缺省 None 线上即缺省;包裹消息携 count;duration_secs
/// 0 = 未知线上即缺省,V4-1 T21)。
fn entry_proto(d: &mtdss_core::fs::DirEntryData) -> mtdss_proto::ctrl::DirEntry {
    mtdss_proto::ctrl::DirEntry {
        name: d.name.clone(),
        path: d.path.clone(),
        size: d.size,
        mtime_ms: d.mtime_ms,
        atime_ms: d.atime_ms,
        ctime_ms: d.ctime_ms,
        is_dir: d.is_dir,
        children: d.children.map(|count| mtdss_proto::ctrl::DirChildren { count }),
        duration_secs: d.duration_secs,
        width: d.width,
        height: d.height,
    }
}

// ---------- 根卷缓存(2026-11-16:多盘慢机首开等待的 daemon 侧承接) ----------

/// 根卷缓存:TTL 内直接命中;陈旧即返陈旧并后台单飞刷新;空则本请求同步
/// 探(开机预热后常态命中)。卷集极少变,陈旧一拍无害。静态全局单份,
/// 预热在 Daemon 启动时经 warm_root_listing 触发。
static ROOT_CACHE: std::sync::LazyLock<
    std::sync::Mutex<Option<(std::time::Instant, mtdss_core::fs::ListOut)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

const ROOT_TTL: std::time::Duration = std::time::Duration::from_secs(60);

async fn probe_root() -> Result<mtdss_core::fs::ListOut, mtdss_core::fs::FsError> {
    blocking_fs(|| mtdss_core::fs::list_dir_no_counts("")).await
}

async fn root_listing_cached() -> Result<mtdss_core::fs::ListOut, mtdss_core::fs::FsError> {
    {
        let mut g = ROOT_CACHE.lock().unwrap();
        if let Some((at, out)) = g.as_ref() {
            if at.elapsed() < ROOT_TTL {
                return Ok(out.clone());
            }
            // 陈旧:吃陈旧值 + 后台单飞刷新(以推进 at 占住单飞窗,
            // 刷新期间后续请求继续吃这份陈旧值——陈旧窗口有界无害)
            let stale = out.clone();
            *g = Some((std::time::Instant::now(), stale.clone()));
            drop(g);
            tokio::spawn(async {
                if let Ok(fresh) = probe_root().await {
                    *ROOT_CACHE.lock().unwrap() =
                        Some((std::time::Instant::now(), fresh));
                }
            });
            return Ok(stale);
        }
    }
    // 冷(无缓存):同步探一次——仅发生在预热失败/极早期请求
    let fresh = probe_root().await?;
    *ROOT_CACHE.lock().unwrap() = Some((std::time::Instant::now(), fresh.clone()));
    Ok(fresh)
}

/// 开机预热(Daemon 启动后台探一次;失败静默——首点开走冷路径)。
pub(crate) fn warm_root_listing() {
    tokio::spawn(async {
        if let Ok(fresh) = probe_root().await {
            *ROOT_CACHE.lock().unwrap() = Some((std::time::Instant::now(), fresh));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtdss_core::transport::ctrl::CtrlReply;

    // ---------- ctrl 调优值(V3-5 Task 1)----------
    //
    // 直连心跳默认开 / 中继路保持无心跳:值是长连接保活行为与服务器配额
    // 防线共同的锚,改值必须显式过本测试(暖池语义见模块头)。

    /// 直连调优 15s 心跳 + 60s 空闲上界 + 直连 MTU;中继调优绝不心跳
    /// (配额)+ 空闲窗 300s(V3-6b 2026-11-15 复用窗裁定)+ 中继 MTU 1400。
    #[test]
    fn direct_tuning_heartbeat_on_relay_off() {
        let d = ctrl_default_tuning();
        assert_eq!(d.keep_alive_interval, Some(Duration::from_secs(15)));
        assert_eq!(d.max_idle_timeout, Duration::from_secs(60));
        assert_eq!(d.max_mtu, 1452);
        let r = ctrl_relay_tuning();
        assert_eq!(r.keep_alive_interval, None, "中继连接绝不心跳保活(配额)");
        assert_eq!(r.max_idle_timeout, Duration::from_secs(300), "中继复用窗 300s");
        assert_eq!(r.max_mtu, 1400);
    }

    /// 互拨段分流两臂(V3-5 Task 2):`allow_relay=true` 走
    /// connect-with-fallback(现状,请求路径——直连穷尽且资格在手走服务端
    /// 中继);`false` 纯直连(预热路径——打不通即失败,绝不烧服务端中继)。
    /// dial_session 编舞进程内不可直测(打洞栈不可达),以本纯函数钉分流
    /// 判定;请求路径行为回归由既有 ctrl_e2e 套件钉。
    #[test]
    fn punch_selector_pins_both_arms() {
        assert_eq!(punch_selector(true), PunchMode::WithFallback);
        assert_eq!(punch_selector(false), PunchMode::DirectOnly);
    }

    /// decline 限时窗的 env 映射三臂(V3-5 Task 3,沿 flow
    /// ctrl_tuning_from_env 单测房风,get 注入缝):缺省 = 钉死默认 90s;
    /// 合法值 = 毫秒换算;非法值(非数字/空串)warn 保持默认。
    #[test]
    fn warm_decline_grace_env_mapping() {
        // 全局约束钉死值锚:改默认窗必须显式过本断言
        assert_eq!(WARM_DECLINE_GRACE, Duration::from_secs(90));
        let env =
            |v: &'static str| move |k: &str| (k == "MTDSS_TEST_DECLINE_GRACE_MS").then(|| v.to_string());
        assert_eq!(
            warm_decline_grace_from(|_| None),
            WARM_DECLINE_GRACE,
            "缺省 = 钉死默认窗"
        );
        assert_eq!(
            warm_decline_grace_from(env("2000")),
            Duration::from_millis(2000),
            "合法值毫秒换算"
        );
        assert_eq!(
            warm_decline_grace_from(env("abc")),
            WARM_DECLINE_GRACE,
            "非法值 warn 保持默认"
        );
        assert_eq!(
            warm_decline_grace_from(env("")),
            WARM_DECLINE_GRACE,
            "空串非法保持默认"
        );
    }

    /// 请求失败语义分派两臂(V3-5 Task 4,spec §3.1(6)):活 → Surface
    /// (请求超时不拆暖连接,错误照常上抛);死 → EvictAndRetry(驱逐+
    /// 整程重试恰一次,现状契约)。request() 消费本缝不复制策略;硬杀
    /// e2e(peer_daemon_killed_*)是 Evict 臂的行为回归。
    #[test]
    fn request_timeout_keeps_warm_conn() {
        assert_eq!(classify_failure(true), FailureAction::Surface,
            "请求超时(连接仍活)不拆暖连接——大目录首列 15s 超时的主战场");
        assert_eq!(classify_failure(false), FailureAction::EvictAndRetry,
            "连接级死亡才驱逐+整程重试恰一次(现状契约)");
    }

    /// 请求失败处置合成缝四臂穷举(request() 实际消费,单测钉死):连接活
    /// 且对端在线 → Surface;其余三组合恒 EvictAndRetry。presence 缝的
    /// 存在理由见 [`request_failure_action`] 注(quinn 静默死亡盲窗,硬杀
    /// e2e 重启复通段=该臂的行为回归)。
    #[test]
    fn request_failure_action_pins_all_arms() {
        assert_eq!(
            request_failure_action(true, true),
            FailureAction::Surface,
            "连接活且对端在线 = 请求超时不拆暖连接(spec §3.1(6) 主战场)"
        );
        assert_eq!(
            request_failure_action(true, false),
            FailureAction::EvictAndRetry,
            "连接活但对端快照离线 = 池内僵尸(静默死亡 conn_alive 恒真一个空闲窗)→ 驱逐重打"
        );
        assert_eq!(
            request_failure_action(false, true),
            FailureAction::EvictAndRetry,
            "连接级死亡驱逐+整程重试恰一次(现状契约)"
        );
        assert_eq!(
            request_failure_action(false, false),
            FailureAction::EvictAndRetry,
            "双死同样驱逐(组合穷举)"
        );
    }

    /// 入池 mux 位合成式(V3-5 Stage B T3,Review Focus 1):协商位 ∧ 直连
    /// ——协商成功但走中继兜底的连接**绝不**入标签模式(中继臂 serve 是裸
    /// serve_conn,发起 tagged 即互破)。穷举四组合:(true, Some) → false;
    /// (true, None) → true;(false, None) → false;(false, Some) → false。
    #[test]
    fn pooled_mux_flag_requires_direct() {
        assert!(!pool_mux(true, true), "协商成功但走中继兜底:绝不入标签模式");
        assert!(pool_mux(true, false), "协商成功且直连:入标签模式");
        assert!(!pool_mux(false, false), "旧端协商失败(proto3 缺省 false):裸路径");
        assert!(!pool_mux(false, true), "组合穷举:双否恒裸");
    }

    /// 发送模式选择(request() 三处——池命中臂/验证缝重发/新拨臂——共用的
    /// 判定缝,不 inline 复制):mux ∧ 直连 → tagged;其余(中继连接、旧端
    /// 条目)→ 裸 send_request。新拨臂入参是对端 CtrlAccept 解出的协商位
    /// (中继兜底命中时协商位可 true 而连接走中继,此时必须裸)。
    #[test]
    fn request_send_mode_pins_tagged_only_for_direct_mux() {
        assert!(request_send_mode(true, false), "mux 直连 → send_request_tagged");
        assert!(!request_send_mode(true, true), "中继连接恒裸(对端中继臂裸 serve)");
        assert!(!request_send_mode(false, false), "旧端条目恒裸");
        assert!(!request_send_mode(false, true), "组合穷举:双否恒裸");
    }

    /// 传输暖闸直读(V3-5 Stage B T3,生产消费面在 T5):无条目设备 →
    /// None(活 ∧ mux ∧ 直连的 Some 路径由 e2e `warm_conn_negotiated_mux`
    /// 的行为面代钉——池内真实 QUIC 连接不可在单测进程内手造)。
    #[test]
    fn warm_xfer_conn_absent_entry_is_none() {
        let pool = CtrlPool::new(ctrl_default_tuning());
        assert!(pool.warm_xfer_conn("无条目设备").is_none());
    }

    /// 传输 per-device try-lock(V3-5 Stage B T3,生产消费面在 T5):不等待、
    /// 占用即 None;释放可复取;不同设备互不阻塞(与浏览/打洞单飞锁 `locks`
    /// 分离——传输占用不阻塞浏览,spec §3.2 单连接单活跃传输轮的发送端闸)。
    #[test]
    fn xfer_try_lock_occupied_released_cross_device() {
        let pool = CtrlPool::new(ctrl_default_tuning());
        let g = pool.try_xfer_lock("dev").expect("空表首取应得锁");
        assert!(
            pool.try_xfer_lock("dev").is_none(),
            "持锁期间二次 try 必须立即失败(不等待)"
        );
        assert!(
            pool.try_xfer_lock("dev2").is_some(),
            "不同设备互不阻塞(与 locks 分离的意义)"
        );
        drop(g);
        assert!(pool.try_xfer_lock("dev").is_some(), "释放后可复取");
    }

    /// 测试态:独立临时 home(版本不符/缺 body/job 分支不触盘,home 生命
    /// 周期到函数尾即弃)。
    fn test_state() -> Arc<DaemonState> {
        let home = tempfile::tempdir().unwrap();
        let (events, _) = tokio::sync::broadcast::channel(16);
        // 更新服务(Task 11):缺省失败安全配置(.invalid/无钥),ctrl 测试
        // 不触更新面;非 Windows 为单元占位。
        #[cfg(windows)]
        let update = std::sync::Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        #[cfg(not(windows))]
        let update = ();
        Arc::new(
            DaemonState::load(
                home.path(),
                home.path().join("inbox"),
                None,
                crate::inbox_dest::staging_dir(home.path()),
                // 测试台默认无发布面(桌面;哨兵回退语义)
                false,
                // 测试态无照片桥(R7;照片臂整体不进,行为不变)
                false,
                Default::default(),
                Default::default(),
                ctrl_default_tuning(),
                events,
                update,
            )
            .unwrap(),
        )
    }

    /// 手造 v1 请求仍得结构化 UNSUPPORTED_VERSION(版本不符不静默/不悬挂;
    /// v2 升版后老发起端语义保持——错误响应 version 回本端 v2,发起端
    /// send_request 按版本比对即可见新端)。e2e 无法在测试进程内手造
    /// ctrl 连接(打洞栈不可达),分发入口直测即钉住该行为。
    #[tokio::test]
    async fn version_mismatch_still_reports_unsupported() {
        let resp = handle_ctrl_request(
            test_state(),
            CtrlRequest {
                version: 1,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                    mtdss_proto::ctrl::ListRequest {
                        path: "C:\\".into(),
                    },
                )),
            },
        )
        .await;
        assert!(!resp.ok, "版本不符必须 ok=false: {resp:?}");
        assert_eq!(resp.version, mtdss_proto::CTRL_VERSION);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                assert_eq!(e.code, "UNSUPPORTED_VERSION");
                assert!(e.message.contains("1"), "message 携带来件版本: {e:?}");
            }
            other => panic!("expected error body, got {other:?}"),
        }
    }

    /// 缺 body 的防御分支:INTERNAL 错误响应(ok=false)。
    #[tokio::test]
    async fn missing_body_is_internal_error() {
        let resp = handle_ctrl_request(
            test_state(),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: None,
            },
        )
        .await;
        assert!(!resp.ok);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                assert_eq!(e.code, "INTERNAL");
            }
            other => panic!("expected error body, got {other:?}"),
        }
    }

    // ---------- 授权根守卫(v2-P5 T2,spec §3)----------
    //
    // 浏览/读/操作面的收口矩阵:授权根 [A, B] 注入后,A 内(含深层子路径)
    // 放行;集外 C 与 `..` 逃逸按 INVALID_PATH 拒;空路径(根列表)在授权
    // 形态合成虚拟授权根列表(2026-11-01 T13b 修#7),未配置走既有卷列
    // 表。未配置(桌面默认)对任意本机路径直通。分发入口直测(e2e 无法
    // 在测试进程内手造 ctrl 连接,同 version_mismatch 先例)。

    /// 授权根测试态:独立临时 home,授权根 = home 下 docs/trusted 两个
    /// 真实目录(secret 为集外对照);返回 (state, TempDir 保活)。
    fn test_state_with_roots() -> (Arc<DaemonState>, tempfile::TempDir) {
        let home = tempfile::tempdir().unwrap();
        for d in ["docs", "trusted", "secret"] {
            std::fs::create_dir_all(home.path().join(d)).unwrap();
        }
        let (events, _) = tokio::sync::broadcast::channel(16);
        #[cfg(windows)]
        let update = std::sync::Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        #[cfg(not(windows))]
        let update = ();
        let roots = vec![
            home.path().join("docs"),
            home.path().join("trusted"),
        ];
        let state = DaemonState::load(
            home.path(),
            home.path().join("inbox"),
            Some(roots),
            crate::inbox_dest::staging_dir(home.path()),
            // 测试台默认无发布面(桌面;哨兵回退语义)
            false,
            // 测试态无照片桥(R7;照片臂整体不进,行为不变)
            false,
            Default::default(),
            Default::default(),
            ctrl_default_tuning(),
            events,
            update,
        )
        .unwrap();
        (Arc::new(state), home)
    }

    /// 授权根内 List 放行:根自身与深层子路径都可达(列表真实成功)。
    #[tokio::test]
    async fn roots_guard_allows_list_inside_roots() {
        let (state, home) = test_state_with_roots();
        let docs = home.path().join("docs");
        std::fs::write(docs.join("f.txt"), b"x").unwrap();
        let sub = docs.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        for path in [docs.clone(), sub] {
            let resp = handle_ctrl_request(
                state.clone(),
                CtrlRequest {
                    version: mtdss_proto::CTRL_VERSION,
                    body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                        mtdss_proto::ctrl::ListRequest {
                            path: path.to_string_lossy().into_owned(),
                        },
                    )),
                },
            )
            .await;
            assert!(resp.ok, "授权根内浏览应放行: {path:?} → {resp:?}");
        }
    }

    /// 集外路径与 `..` 逃逸拒绝:INVALID_PATH 原码 + 授权文案。空路径
    /// (根列表)例外——授权形态合成虚拟根列表,见
    /// `roots_guard_root_listing_synthesizes_authorized_roots`。
    #[tokio::test]
    async fn roots_guard_rejects_outside_and_escape() {
        let (state, home) = test_state_with_roots();
        let docs = home.path().join("docs");
        let cases: Vec<String> = vec![
            // 集外对照目录(home 的子目录,但不在授权集内)
            home.path().join("secret").to_string_lossy().into_owned(),
            // home 自身:是授权根的父目录,不因「含授权根」而放行
            home.path().to_string_lossy().into_owned(),
            // `..` 逃逸:形似集内,词法规范化后落集外
            docs.join("../../../etc").to_string_lossy().into_owned(),
        ];
        for path in cases {
            let resp = handle_ctrl_request(
                state.clone(),
                CtrlRequest {
                    version: mtdss_proto::CTRL_VERSION,
                    body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                        mtdss_proto::ctrl::ListRequest { path: path.clone() },
                    )),
                },
            )
            .await;
            assert!(!resp.ok, "路径 {path:?} 应被守卫拒绝");
            match resp.body {
                Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                    assert_eq!(e.code, "INVALID_PATH", "路径 {path:?} 原码不符: {e:?}");
                    assert!(
                        e.message.contains("授权"),
                        "路径 {path:?} 文案应点名授权集: {e:?}"
                    );
                }
                other => panic!("路径 {path:?} 应得错误体, got {other:?}"),
            }
        }
    }

    /// 根列表(2026-11-01 T13b 修#7):授权形态下对端列根("")= 授权根
    /// 虚拟列表——恰为授权根集的目录条目(name = 末段真实目录名、path =
    /// 规范化根、children 按 T5b 计);根条目 `stat` 同路径可达;集外拒绝
    /// 语义不变(见 reject 用例);未配置(桌面默认)走既有卷列表,行为
    /// 逐字节不变。
    #[tokio::test]
    async fn roots_guard_root_listing_synthesizes_authorized_roots() {
        let (state, home) = test_state_with_roots();
        let docs = home.path().join("docs");
        let trusted = home.path().join("trusted");
        // 根内放真实子项:docs = 1 文件 + 1 目录;trusted 空 → children 0
        std::fs::write(docs.join("f.txt"), b"x").unwrap();
        std::fs::create_dir_all(docs.join("sub")).unwrap();

        use mtdss_proto::ctrl::ctrl_response::Body as Resp;
        let resp = handle_ctrl_request(
            state.clone(),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                    mtdss_proto::ctrl::ListRequest { path: String::new() },
                )),
            },
        )
        .await;
        assert!(resp.ok, "授权形态列根应放行(虚拟根列表): {resp:?}");
        match resp.body {
            Some(Resp::List(r)) => {
                assert!(!r.truncated);
                let got: Vec<(String, String, bool, Option<u32>)> = r
                    .entries
                    .iter()
                    .map(|e| {
                        (
                            e.name.clone(),
                            e.path.clone(),
                            e.is_dir,
                            e.children.as_ref().map(|c| c.count),
                        )
                    })
                    .collect();
                let docs_s = docs.to_string_lossy().into_owned();
                let trusted_s = trusted.to_string_lossy().into_owned();
                assert_eq!(
                    got,
                    vec![
                        ("docs".into(), docs_s.clone(), true, Some(2)),
                        ("trusted".into(), trusted_s.clone(), true, Some(0)),
                    ],
                    "根列表 = 授权根自身(名称字节升序,T5b 子项数)"
                );
            }
            other => panic!("列根应得 List 体, got {other:?}"),
        }

        // 合成根条目的 path 可直接 stat(守卫放行根自身)
        let resp = handle_ctrl_request(
            state.clone(),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::Stat(
                    mtdss_proto::ctrl::StatRequest {
                        path: docs.to_string_lossy().into_owned(),
                    },
                )),
            },
        )
        .await;
        assert!(resp.ok, "根条目 stat 应放行: {resp:?}");

        // 未配置(桌面默认)列根 = 既有卷列表语义,不进虚拟根臂
        let home2 = tempfile::tempdir().unwrap();
        let (events, _) = tokio::sync::broadcast::channel(16);
        #[cfg(windows)]
        let update = std::sync::Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        #[cfg(not(windows))]
        let update = ();
        let plain = DaemonState::load(
            home2.path(),
            home2.path().join("inbox"),
            None,
            crate::inbox_dest::staging_dir(home2.path()),
            false,
            // 测试态无照片桥(R7)
            false,
            Default::default(),
            Default::default(),
            ctrl_default_tuning(),
            events,
            update,
        )
        .unwrap();
        let resp = handle_ctrl_request(
            Arc::new(plain),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                    mtdss_proto::ctrl::ListRequest { path: String::new() },
                )),
            },
        )
        .await;
        assert!(resp.ok, "未配置列根应走既有卷列表: {resp:?}");
        match resp.body {
            Some(Resp::List(r)) => {
                let names: Vec<String> = r.entries.iter().map(|e| e.name.clone()).collect();
                #[cfg(unix)]
                assert_eq!(names, vec!["/"], "unix 卷列表语义不变");
                #[cfg(windows)]
                assert!(!names.is_empty(), "windows 卷列表非空即可(盘符探测)");
            }
            other => panic!("未配置列根应得 List 体, got {other:?}"),
        }
    }

    /// roots.set 热生效(state 级,V3-4 §4.1):`set_roots` 整根换守卫
    /// ——构造注入集(docs/trusted)被新集(secret)整体替换,旧根立即
    /// 拒、新根立即放(热生效,无重启窗);空集回直通(列根回既有卷列
    /// 表,任意路径放行)。对端视图(handle_ctrl_request 直测,同
    /// roots_guard_* 先例)。
    #[tokio::test]
    async fn roots_set_hot_swap_via_state() {
        use crate::roots::{RootSource, RootSpec};
        let (state, home) = test_state_with_roots();
        let list_req = |state: Arc<DaemonState>, path: String| async move {
            handle_ctrl_request(
                state,
                CtrlRequest {
                    version: mtdss_proto::CTRL_VERSION,
                    body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                        mtdss_proto::ctrl::ListRequest { path },
                    )),
                },
            )
            .await
        };
        // 换新集:单根 secret
        state.set_roots(vec![RootSpec {
            name: "secret".into(),
            path: home.path().join("secret").to_string_lossy().into_owned(),
            source: RootSource::Fs,
            visible: true,
        }]);
        let docs = home.path().join("docs").to_string_lossy().into_owned();
        let resp = list_req(state.clone(), docs).await;
        assert!(!resp.ok, "换守卫后旧根应立即拒: {resp:?}");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                assert_eq!(e.code, "INVALID_PATH");
            }
            other => panic!("旧根应得错误体, got {other:?}"),
        }
        let resp = list_req(state.clone(), String::new()).await;
        assert!(resp.ok, "新集列根应放行: {resp:?}");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::List(r)) => {
                let paths: Vec<String> = r.entries.iter().map(|e| e.path.clone()).collect();
                assert_eq!(paths.len(), 1, "新集恰一根: {paths:?}");
                assert!(paths[0].contains("secret"), "新集条目应为新根: {paths:?}");
            }
            other => panic!("列根应得 List 体, got {other:?}"),
        }
        // 空集 → 直通:列根回卷列表,旧根放行(守卫不在场)
        state.set_roots(vec![]);
        let docs = home.path().join("docs").to_string_lossy().into_owned();
        let resp = list_req(state.clone(), docs).await;
        assert!(resp.ok, "空集直通后任意路径放行: {resp:?}");
        let resp = list_req(state, String::new()).await;
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::List(r)) => {
                #[cfg(unix)]
                assert_eq!(r.entries.len(), 1, "unix 卷列表单根 /");
                #[cfg(windows)]
                assert!(!r.entries.is_empty(), "windows 卷列表非空即可(盘符探测)");
            }
            other => panic!("空集列根应得 List 体, got {other:?}"),
        }
    }

    /// 操作面同口径:Delete 集外 / Move 对端越集 / Copy 落盘目录越集 /
    /// CleanupOutbox 越集,一律 INVALID_PATH;集内 Delete 放行(桌面
    /// cut 收尾语义在授权形态下仍可达)。
    #[tokio::test]
    async fn roots_guard_covers_mutating_arms() {
        let (state, home) = test_state_with_roots();
        let docs = home.path().join("docs");
        let secret = home.path().join("secret");
        let docs_s = docs.to_string_lossy().into_owned();
        let secret_s = secret.to_string_lossy().into_owned();
        let req = |body: mtdss_proto::ctrl::ctrl_request::Body| CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(body),
        };
        // Delete:集内放行(列表面成功;目标不存在是逐条 NOT_FOUND,不
        // 触守卫拒),集外 INVALID_PATH
        let resp = handle_ctrl_request(
            state.clone(),
            req(mtdss_proto::ctrl::ctrl_request::Body::Delete(
                mtdss_proto::ctrl::DeleteRequest {
                    paths: vec![docs_s.clone()],
                    force_permanent: false,
                },
            )),
        )
        .await;
        assert!(resp.ok, "集内 Delete 不应被守卫拦截: {resp:?}");
        let resp = handle_ctrl_request(
            state.clone(),
            req(mtdss_proto::ctrl::ctrl_request::Body::Delete(
                mtdss_proto::ctrl::DeleteRequest {
                    paths: vec![secret_s.clone()],
                    force_permanent: false,
                },
            )),
        )
        .await;
        assert!(!resp.ok, "集外 Delete 应被守卫拒绝");
        // Move:from 集内、to 集外 → 拒(to 也在守卫面)
        let resp = handle_ctrl_request(
            state.clone(),
            req(mtdss_proto::ctrl::ctrl_request::Body::Move(
                mtdss_proto::ctrl::MoveRequest {
                    pairs: vec![mtdss_proto::ctrl::MovePair {
                        from: docs_s.clone(),
                        to: secret_s.clone(),
                    }],
                    policy: None,
                },
            )),
        )
        .await;
        assert!(!resp.ok, "Move 越集应被守卫拒绝");
        // Copy:源集内、落盘目录集外 → 拒
        let resp = handle_ctrl_request(
            state.clone(),
            req(mtdss_proto::ctrl::ctrl_request::Body::Copy(
                mtdss_proto::ctrl::CopyRequest {
                    paths: vec![docs_s.clone()],
                    dir: secret_s.clone(),
                    policy: None,
                },
            )),
        )
        .await;
        assert!(!resp.ok, "Copy 落盘越集应被守卫拒绝");
        // CleanupOutbox:dir 集外 → 拒
        let resp = handle_ctrl_request(
            state.clone(),
            req(mtdss_proto::ctrl::ctrl_request::Body::CleanupOutbox(
                mtdss_proto::ctrl::CleanupOutboxRequest {
                    dir: secret_s,
                    rels: vec![],
                },
            )),
        )
        .await;
        assert!(!resp.ok, "CleanupOutbox 越集应被守卫拒绝");
    }

    /// 未配置(桌面默认)= 守卫直通:对任意本机路径的浏览保持既有行为
    /// (真实列目录成功,而非 INVALID_PATH)。
    #[tokio::test]
    async fn roots_unconfigured_keeps_desktop_passthrough() {
        let state = test_state();
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("f.txt"), b"x").unwrap();
        let resp = handle_ctrl_request(
            state,
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                    mtdss_proto::ctrl::ListRequest {
                        path: home.path().to_string_lossy().into_owned(),
                    },
                )),
            },
        )
        .await;
        assert!(resp.ok, "未配置守卫时浏览应直通: {resp:?}");
    }

    /// 编排拒绝(Task 7):缺 job_id 的 orchestrate 回 accepted=false +
    /// detail(ok=true,拒绝是业务语义不是通道错误),且不在注册表留作业。
    #[tokio::test]
    async fn orchestrate_missing_job_id_rejected() {
        let state = test_state();
        let resp = handle_ctrl_request(
            state.clone(),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::Orchestrate(
                    mtdss_proto::ctrl::OrchestrateRequest {
                        job_id: String::new(),
                        to_device: "peer".into(),
                        paths: vec!["C:\\x".into()],
                        target_dir: "C:\\dst".into(),
                        policy: None,
                        old_rels: Vec::new(),
                        display_name: String::new(),
                        total_bytes_hint: 0,
                    },
                )),
            },
        )
        .await;
        assert!(resp.ok);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Orchestrate(r)) => {
                assert!(!r.accepted, "缺 job_id 必须拒绝: {r:?}");
                assert!(r.detail.contains("job_id"), "detail 携带原因: {r:?}");
            }
            other => panic!("expected orchestrate body, got {other:?}"),
        }
        assert!(state.jobs().snapshot().is_empty(), "拒绝不得留作业");
    }

    /// 编排代表名收口(V3-1 §6,ctrl responder 消费面):OrchestrateRequest
    /// 携名(非空)→ 源端回显卡采纳线名;空名(旧版对端的线上形态,prost
    /// 缺省解码即空)→ 回退现状 = 按代表名规则自算,受理不炸。
    #[tokio::test]
    async fn orchestrate_display_name_adopted_or_legacy_fallback() {
        let home = tempfile::tempdir().unwrap();
        let state = {
            // 编排回显走 start_upload 本体(须已登录):测试态补一个会话
            let st = test_state();
            st.login(crate::session::Session {
                server: "http://test".into(),
                jwt: "jwt".into(),
                refresh: "refresh".into(),
                device_id: "srcB".into(),
                ca: None,
            })
            .unwrap();
            st
        };
        let (_keep, f) = {
            let f = home.path().join("报告.pdf");
            std::fs::write(&f, b"data").unwrap();
            (home, f)
        };
        let f_str = f.to_string_lossy().into_owned();
        let dir = if cfg!(windows) { "C:\\dst".to_string() } else { "/dst".to_string() };
        let mk = |job_id: &str, display_name: &str| CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(mtdss_proto::ctrl::ctrl_request::Body::Orchestrate(
                mtdss_proto::ctrl::OrchestrateRequest {
                    job_id: job_id.into(),
                    to_device: "opA".into(),
                    paths: vec![f_str.clone()],
                    target_dir: dir.clone(),
                    policy: None,
                    old_rels: Vec::new(),
                    display_name: display_name.into(),
                    total_bytes_hint: 0,
                },
            )),
        };

        // 新端携名:accepted + 回显卡同名
        let resp = handle_ctrl_request(state.clone(), mk("opA:1", "报告.pdf 等 3 项")).await;
        assert!(resp.ok);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Orchestrate(r)) => {
                assert!(r.accepted, "携名编排必须受理: {r:?}");
            }
            other => panic!("expected orchestrate body, got {other:?}"),
        }
        let snap = state.jobs().snapshot().into_iter().find(|s| s.id == "opA:1").unwrap();
        assert_eq!(snap.name, "报告.pdf 等 3 项", "回显卡必须采纳线名: {}", snap.name);

        // 旧端空名:受理不炸,回显卡回退现状(规则自算)
        let resp = handle_ctrl_request(state, mk("opC:1", "")).await;
        assert!(resp.ok);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Orchestrate(r)) => {
                assert!(r.accepted, "旧端空名编排必须照常受理: {r:?}");
            }
            other => panic!("expected orchestrate body, got {other:?}"),
        }
    }

    /// 作业查询/取消(Task 7):missing 作业回 state="missing" + error 文案;
    /// cancel 不存在的作业回 cancelled=false。两分支都不经网络。
    #[tokio::test]
    async fn job_query_and_cancel_missing() {
        let state = test_state();
        let resp = handle_ctrl_request(
            state.clone(),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::JobQuery(
                    mtdss_proto::ctrl::JobQueryRequest {
                        job_id: "9".into(),
                    },
                )),
            },
        )
        .await;
        assert!(resp.ok);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::JobQuery(r)) => {
                assert_eq!(r.state, "missing");
                assert!(!r.error.is_empty());
            }
            other => panic!("expected job_query body, got {other:?}"),
        }
        let resp = handle_ctrl_request(
            state,
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::CancelJob(
                    mtdss_proto::ctrl::CancelJobRequest {
                        job_id: "9".into(),
                    },
                )),
            },
        )
        .await;
        assert!(resp.ok);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::CancelJob(r)) => {
                assert!(!r.cancelled);
            }
            other => panic!("expected cancel_job body, got {other:?}"),
        }
    }

    /// 作业查询回填 rels(v2-P2 Task 8,spec §4.1):JobQueryResponse.rels
    /// = 源端作业的预扫 rel 全集(upload 含编排回显的 meta.rels;download/
    /// remote_copy 恒空集),操作端轮询据此写回 store 作重发原料。
    #[tokio::test]
    async fn job_query_returns_source_job_rels() {
        // 已登录态(start_upload 前置)——独立 home,与 test_state 同构
        let home = tempfile::tempdir().unwrap();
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
            None,
            crate::inbox_dest::staging_dir(home.path()),
            // 测试台默认无发布面(桌面;哨兵回退语义)
            false,
            // 测试态无照片桥(R7;照片臂整体不进,行为不变)
            false,
            Default::default(),
            Default::default(),
            ctrl_default_tuning(),
            events,
            update,
        )
        .unwrap();
        state
            .login(crate::session::Session {
                server: "http://test".into(),
                jwt: "jwt".into(),
                refresh: "refresh".into(),
                device_id: "srcB".into(),
                ca: None,
            })
            .unwrap();
        let state = Arc::new(state);

        // upload 作业(预扫 rel = ["a.bin"])在场
        let f = home.path().join("a.bin");
        std::fs::write(&f, b"data").unwrap();
        state
            .jobs()
            .start_upload(&state, vec![f], "peerA", "C:\\dst", Default::default(), false)
            .await
            .unwrap();

        let resp = handle_ctrl_request(
            state,
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::JobQuery(
                    mtdss_proto::ctrl::JobQueryRequest { job_id: "1".into() },
                )),
            },
        )
        .await;
        assert!(resp.ok);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::JobQuery(r)) => {
                assert_eq!(r.rels, vec!["a.bin".to_string()], "回填 rels = 预扫全集: {r:?}");
            }
            other => panic!("expected job_query body, got {other:?}"),
        }
    }

    /// 响应端策略上限(移交债③,与发起端 check_policy_limits 对称):
    /// 远端来件 Move/Copy 携带超限策略(skip 2049 条 > 上限 2048)→
    /// ok=false + code=POLICY_LIMIT,且任何 fs 变都不发生(源件在位、
    /// 目标目录零改动);上限边界 2048 条放行,move 照常落盘。
    #[tokio::test]
    async fn responder_rejects_oversized_policy() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        std::fs::create_dir(&src).unwrap();
        std::fs::create_dir(&dst).unwrap();
        std::fs::write(src.join("a.txt"), b"hello").unwrap();
        let oversized = |n: usize| mtdss_proto::ctrl::TransferPolicy {
            skip: (0..n).map(|i| format!("no/such/entry{i}")).collect(),
            overwrite: vec![],
        };
        let move_req = |policy: Option<mtdss_proto::ctrl::TransferPolicy>| {
            mtdss_proto::ctrl::ctrl_request::Body::Move(mtdss_proto::ctrl::MoveRequest {
                pairs: vec![mtdss_proto::ctrl::MovePair {
                    from: src.join("a.txt").to_string_lossy().into_owned(),
                    to: dst.join("a.txt").to_string_lossy().into_owned(),
                }],
                policy,
            })
        };
        let assert_policy_limit = |resp: CtrlResponse| {
            assert!(!resp.ok, "超限策略必须 ok=false: {resp:?}");
            match resp.body {
                Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                    assert_eq!(e.code, "POLICY_LIMIT", "code 必须 POLICY_LIMIT: {e:?}");
                }
                other => panic!("expected error body, got {other:?}"),
            }
        };

        // Move 臂:超限 2049 条 → POLICY_LIMIT,零 fs 变更。
        let resp = handle_ctrl_request(
            test_state(),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(move_req(Some(oversized(
                    crate::jobs::POLICY_MAX_ENTRIES + 1,
                )))),
            },
        )
        .await;
        assert_policy_limit(resp);
        assert!(src.join("a.txt").exists(), "源件不得被移动");
        assert_eq!(
            std::fs::read_dir(&dst).unwrap().count(),
            0,
            "目标目录零改动"
        );

        // Copy 臂同规格:超限同样 POLICY_LIMIT,不落盘。
        let resp = handle_ctrl_request(
            test_state(),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(mtdss_proto::ctrl::ctrl_request::Body::Copy(
                    mtdss_proto::ctrl::CopyRequest {
                        paths: vec![src.join("a.txt").to_string_lossy().into_owned()],
                        dir: dst.to_string_lossy().into_owned(),
                        policy: Some(oversized(crate::jobs::POLICY_MAX_ENTRIES + 1)),
                    },
                )),
            },
        )
        .await;
        assert_policy_limit(resp);
        assert_eq!(
            std::fs::read_dir(&dst).unwrap().count(),
            0,
            "目标目录零改动"
        );

        // 上限边界(恰 2048 条):放行,move 照常落盘。
        let resp = handle_ctrl_request(
            test_state(),
            CtrlRequest {
                version: mtdss_proto::CTRL_VERSION,
                body: Some(move_req(Some(oversized(
                    crate::jobs::POLICY_MAX_ENTRIES,
                )))),
            },
        )
        .await;
        assert!(resp.ok, "边界 {} 条必须放行: {resp:?}", crate::jobs::POLICY_MAX_ENTRIES);
        assert!(dst.join("a.txt").exists(), "边界放行后 move 应已落盘");
    }

    // ---------- 服务桥路由(V3-4 §4.1 安卓服务桥)----------
    //
    // 分发入口直测(同 roots_guard_* 先例):测试台 events 通道零订阅者 →
    // 桥快失败「应用未连接」(photo fast-fail 同款),不可达降级面因此即
    // 时可测,不等应答窗。有应答器的全链(浏览/下载/删除)在 serve_e2e
    // (unix,真实 IPC + fdpass)。

    /// 服务桥测试态:独立 home,roots.set 注册双桥根(可见 收件箱 + 隐藏
    /// 暂存区)+ 一个 fs 根 docs(Copy 落盘目录触桥用例的合法源对照)+
    /// 注入小超时窗(桥在 roots.set 构造期读定)。返回 (state, TempDir
    /// 保活)。
    fn test_state_with_serve_roots() -> (Arc<DaemonState>, tempfile::TempDir) {
        std::env::set_var("MTDSS_TEST_SERVE_TIMEOUT_MS", "300");
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("docs")).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(16);
        #[cfg(windows)]
        let update = std::sync::Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        #[cfg(not(windows))]
        let update = ();
        let state = Arc::new(
            DaemonState::load(
                home.path(),
                home.path().join("inbox"),
                None,
                crate::inbox_dest::staging_dir(home.path()),
                false,
                // 测试台无照片桥(R7;photo 臂整体不进)
                false,
                Default::default(),
                Default::default(),
                ctrl_default_tuning(),
                events,
                update,
            )
            .unwrap(),
        );
        state.set_roots(vec![
            crate::roots::RootSpec {
                name: "收件箱".into(),
                path: "/收件箱".into(),
                source: crate::roots::RootSource::Bridge,
                visible: true,
            },
            crate::roots::RootSpec {
                name: "暂存".into(),
                path: "/暂存区".into(),
                source: crate::roots::RootSource::Bridge,
                visible: false,
            },
            // fs 根对照(Copy 第二用例的合法源;亦证 fs/bridge 混合集下
            // fs 面行为不变)
            crate::roots::RootSpec {
                name: String::new(),
                path: home.path().join("docs").to_string_lossy().into_owned(),
                source: crate::roots::RootSource::Fs,
                visible: true,
            },
        ]);
        (state, home)
    }

    /// 不可达降级(简报矩阵):无应答 → List 桥 vpath 报「不可用」(非
    /// INVALID_PATH、非裸 fs NOT_FOUND);根列表不含桥根(快失败 + 桥级
    /// 负缓存);隐藏桥根不出列表、List 其 vpath 照常路由(可授权而不可
    /// 见);stat 同口径。
    #[tokio::test]
    async fn serve_unreachable_degrades_honestly() {
        let (state, _home) = test_state_with_serve_roots();
        let list_req = |path: &str| {
            handle_ctrl_request(
                state.clone(),
                CtrlRequest {
                    version: mtdss_proto::CTRL_VERSION,
                    body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                        mtdss_proto::ctrl::ListRequest {
                            path: path.to_string(),
                        },
                    )),
                },
            )
        };
        // List 桥 vpath:NOT_FOUND + 「服务目录不可用」(诚实报错,不挂死)
        let resp = list_req("/收件箱").await;
        assert!(!resp.ok, "桥不可达 List 应报错: {resp:?}");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                assert_eq!(e.code, "NOT_FOUND", "原码 NOT_FOUND: {e:?}");
                assert!(
                    e.message.contains("服务目录不可用"),
                    "文案点名桥不可用: {e:?}"
                );
                assert!(e.message.contains("应用未连接"), "快失败文案: {e:?}");
            }
            other => panic!("应得错误体, got {other:?}"),
        }
        // 深层 vpath / 隐藏根 vpath 同口径路由(隐藏根可授权而不可见)
        for path in ["/收件箱/子目录/x.pdf", "/暂存区/y.pdf"] {
            let resp = list_req(path).await;
            assert!(!resp.ok, "{path} 应路由服务桥并诚实报错: {resp:?}");
            match resp.body {
                Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                    assert!(e.message.contains("服务目录不可用"), "{path}: {e:?}");
                }
                other => panic!("{path} 应得错误体, got {other:?}"),
            }
        }
        // stat:子路径与根自身同口径(不可用 → NOT_FOUND)
        for path in ["/收件箱", "/收件箱/子目录"] {
            let resp = handle_ctrl_request(
                state.clone(),
                CtrlRequest {
                    version: mtdss_proto::CTRL_VERSION,
                    body: Some(mtdss_proto::ctrl::ctrl_request::Body::Stat(
                        mtdss_proto::ctrl::StatRequest {
                            path: path.to_string(),
                        },
                    )),
                },
            )
            .await;
            assert!(!resp.ok, "{path} 桥不可达 stat 应报错");
        }
        // 根列表:桥根(含隐藏)不出列——可见根被桥探针隐藏,隐藏根本就
        // 不在 roots_listing
        let resp = list_req("").await;
        assert!(resp.ok, "列根应放行: {resp:?}");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::List(r)) => {
                let paths: Vec<&str> = r.entries.iter().map(|e| e.path.as_str()).collect();
                assert!(
                    !paths.iter().any(|p| p.contains("收件箱") || p.contains("暂存")),
                    "桥不可达 + 隐藏:列根不得出现桥根: {paths:?}"
                );
            }
            other => panic!("列根应得 List 体, got {other:?}"),
        }
    }

    /// 越权与只读矩阵(简报矩阵):`..` 逃逸/字节前缀/集外 vpath →
    /// INVALID_PATH(守卫原口径);Move/Copy/CleanupOutbox 触桥 vpath →
    /// 只读拒;Delete 桥 vpath 不被守卫拦(路由服务桥,不可达时逐条失败
    /// 表诚实报错——批不半途弃废)。
    #[tokio::test]
    async fn serve_escape_and_readonly_matrix() {
        let (state, _home) = test_state_with_serve_roots();
        let req = |body: mtdss_proto::ctrl::ctrl_request::Body| {
            handle_ctrl_request(
                state.clone(),
                CtrlRequest {
                    version: mtdss_proto::CTRL_VERSION,
                    body: Some(body),
                },
            )
        };
        let list = |path: &str| {
            req(mtdss_proto::ctrl::ctrl_request::Body::List(
                mtdss_proto::ctrl::ListRequest {
                    path: path.to_string(),
                },
            ))
        };
        // `..` 逃逸:规范化后出 vpath → 守卫拒(INVALID_PATH,非桥文案)
        for path in ["/收件箱/../evil", "/收件箱/../../etc"] {
            let resp = list(path).await;
            assert!(!resp.ok, "{path} 逃逸应拒: {resp:?}");
            match resp.body {
                Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                    assert_eq!(e.code, "INVALID_PATH", "{path}: {e:?}");
                }
                other => panic!("{path} 应得错误体, got {other:?}"),
            }
        }
        // 字节前缀坑:整组件判定
        let resp = list("/收件箱-x").await;
        assert!(!resp.ok, "字节前缀应拒");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                assert_eq!(e.code, "INVALID_PATH", "{e:?}");
            }
            other => panic!("应得错误体, got {other:?}"),
        }
        // 集外 vpath:守卫拒
        let resp = list("/其他根").await;
        assert!(!resp.ok);

        // Move:from/to 任一触桥 → 只读拒
        let resp = req(mtdss_proto::ctrl::ctrl_request::Body::Move(
            mtdss_proto::ctrl::MoveRequest {
                pairs: vec![mtdss_proto::ctrl::MovePair {
                    from: "/收件箱/a.pdf".into(),
                    to: "/收件箱/b.pdf".into(),
                }],
                policy: None,
            },
        ))
        .await;
        assert!(!resp.ok, "Move 桥 vpath 应拒");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                assert_eq!(e.code, "INVALID_PATH");
                assert!(e.message.contains("只读"), "文案点名只读: {e:?}");
            }
            other => panic!("应得错误体, got {other:?}"),
        }
        // Copy:源与落盘目录触桥均拒(第二用例源取 fs 根内真实路径,钉
        // 「落盘目录触桥」独立拒因)
        let (state2, home2) = test_state_with_serve_roots();
        let docs_src = home2.path().join("docs").to_string_lossy().into_owned();
        for (paths, dir) in [
            (vec!["/收件箱/a.pdf".to_string()], "/tmp-dst".to_string()),
            (vec![docs_src], "/收件箱".to_string()),
        ] {
            let resp = handle_ctrl_request(
                state2.clone(),
                CtrlRequest {
                    version: mtdss_proto::CTRL_VERSION,
                    body: Some(mtdss_proto::ctrl::ctrl_request::Body::Copy(
                        mtdss_proto::ctrl::CopyRequest {
                            paths,
                            dir,
                            policy: None,
                        },
                    )),
                },
            )
            .await;
            assert!(!resp.ok, "Copy 触桥应拒");
            match resp.body {
                Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                    assert!(e.message.contains("只读"), "{e:?}");
                }
                other => panic!("应得错误体, got {other:?}"),
            }
        }
        drop(state2);
        // CleanupOutbox:非收件箱桥根触桥拒(只读);收件箱形态(哨兵
        // 跨平台/unix vpath)路由收件面不再拒(smoke 票⑦——清理语义在
        // serve_e2e 钉,此处钉守卫分派形态;空 rels → Ok cleaned=0)。
        let resp = req(mtdss_proto::ctrl::ctrl_request::Body::CleanupOutbox(
            mtdss_proto::ctrl::CleanupOutboxRequest {
                dir: "/暂存区".into(),
                rels: vec![],
            },
        ))
        .await;
        assert!(!resp.ok, "CleanupOutbox 非收件桥根应拒");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                assert!(e.message.contains("只读"), "文案点名只读: {e:?}");
            }
            other => panic!("应得错误体, got {other:?}"),
        }
        for dir in ["inbox", "/收件箱"] {
            // 期望=守卫同款判定单源:unix 两串皆收件箱形态(放行);
            // Windows vpath 常量不参与编译,该串落集外按旧口径拒。
            let expect_ok = cleanup_dir_is_inbox(dir);
            let resp = req(mtdss_proto::ctrl::ctrl_request::Body::CleanupOutbox(
                mtdss_proto::ctrl::CleanupOutboxRequest {
                    dir: dir.into(),
                    rels: vec![],
                },
            ))
            .await;
            assert_eq!(resp.ok, expect_ok, "CleanupOutbox dir={dir}: {resp:?}");
            if expect_ok {
                match resp.body {
                    Some(mtdss_proto::ctrl::ctrl_response::Body::CleanupOutbox(r)) => {
                        assert_eq!(r.cleaned, 0, "空 rels 恒零清理: {r:?}");
                    }
                    other => panic!("应得 CleanupOutbox 体, got {other:?}"),
                }
            }
        }

        // Delete:桥 vpath 不被守卫拦(唯一变更面例外);不可达 → ok=true
        // 批语义 + 逐条失败表(INTERNAL,文案携因),不挂死
        let resp = req(mtdss_proto::ctrl::ctrl_request::Body::Delete(
            mtdss_proto::ctrl::DeleteRequest {
                paths: vec!["/收件箱/a.pdf".into()],
                force_permanent: true,
            },
        ))
        .await;
        assert!(resp.ok, "Delete 批语义应 ok(逐条失败表承载): {resp:?}");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Delete(r)) => {
                assert_eq!(r.deleted, 0);
                assert!(!r.recycled, "桥删无回收面");
                assert_eq!(r.failed.len(), 1, "不可达逐条诚实失败: {r:?}");
                assert_eq!(r.failed[0].code, "INTERNAL");
                assert!(
                    r.failed[0].message.contains("应用未连接"),
                    "失败文案携桥因: {r:?}"
                );
            }
            other => panic!("应得 Delete 体, got {other:?}"),
        }
    }

    /// roots.set 热换竞窗(评审 Important 修的回归钉):List/Stat/Delete 的
    /// 桥路由在臂内**单守卫快照**一次取定——请求间换根(App 撤销/重授 SAF
    /// 根)后:原 vpath 立即按新守卫口径收口(换 fs 集授权拒、换回 bridge
    /// 恢复桥路由),分发全程不 panic、不挂死。请求内双读竞态本身随单快照
    /// 结构消除(代码结构即钉:分发路径零 `.expect` 于 bridge_route)。
    #[tokio::test]
    async fn serve_routes_survive_roots_hot_swap() {
        let (state, home) = test_state_with_serve_roots();
        let req = |body: mtdss_proto::ctrl::ctrl_request::Body| {
            handle_ctrl_request(
                state.clone(),
                CtrlRequest {
                    version: mtdss_proto::CTRL_VERSION,
                    body: Some(body),
                },
            )
        };
        let list = |path: &str| {
            req(mtdss_proto::ctrl::ctrl_request::Body::List(
                mtdss_proto::ctrl::ListRequest {
                    path: path.to_string(),
                },
            ))
        };
        let stat = |path: &str| {
            req(mtdss_proto::ctrl::ctrl_request::Body::Stat(
                mtdss_proto::ctrl::StatRequest {
                    path: path.to_string(),
                },
            ))
        };
        // ① bridge 根在册:List/Stat 桥 vpath → 桥路由(不可达诚实报错)
        for f in [list("/收件箱"), stat("/收件箱")] {
            let resp = f.await;
            assert!(!resp.ok, "桥在册应路由服务桥(无应答器 → 报错): {resp:?}");
            match resp.body {
                Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                    assert!(e.message.contains("服务目录不可用"), "{e:?}");
                }
                other => panic!("应得错误体, got {other:?}"),
            }
        }
        // ② 换 fs 集(桥根全撤):同一 vpath 立即回落守卫口径(热生效,
        // 分发不 panic;文案按平台管线:授权集外 / 绝对形态非法——共同点
        // 是**不再是桥路由**)。真 fs 根照旧放行。
        state.set_roots(vec![crate::roots::RootSpec {
            name: String::new(),
            path: home.path().join("docs").to_string_lossy().into_owned(),
            source: crate::roots::RootSource::Fs,
            visible: true,
        }]);
        for f in [list("/收件箱"), stat("/收件箱"), list("/收件箱/x.pdf")] {
            let resp = f.await;
            assert!(!resp.ok, "换 fs 集后桥 vpath 应拒: {resp:?}");
            match resp.body {
                Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                    assert_eq!(e.code, "INVALID_PATH", "守卫原码: {e:?}");
                    assert!(
                        !e.message.contains("服务目录"),
                        "换集后不得再走桥路由: {e:?}"
                    );
                }
                other => panic!("应得错误体, got {other:?}"),
            }
        }
        let resp = list(&home.path().join("docs").to_string_lossy()).await;
        assert!(resp.ok, "fs 根内照旧放行: {resp:?}");
        // ③ 换回 bridge 集:桥路由恢复(同 vpath 又是桥文案)
        state.set_roots(vec![crate::roots::RootSpec {
            name: "收件箱".into(),
            path: "/收件箱".into(),
            source: crate::roots::RootSource::Bridge,
            visible: true,
        }]);
        let resp = list("/收件箱").await;
        assert!(!resp.ok);
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => {
                assert!(e.message.contains("服务目录不可用"), "桥路由恢复: {e:?}");
            }
            other => panic!("应得错误体, got {other:?}"),
        }
        // 换根后桥槽也随集重建(state.serve 语义):Delete 桥 vpath 照常
        // 分流(不可达逐条失败,非守卫拒)
        let resp = req(mtdss_proto::ctrl::ctrl_request::Body::Delete(
            mtdss_proto::ctrl::DeleteRequest {
                paths: vec!["/收件箱/x.pdf".into()],
                force_permanent: true,
            },
        ))
        .await;
        assert!(resp.ok, "Delete 分流应保持批语义: {resp:?}");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::Delete(r)) => {
                assert_eq!(r.failed.len(), 1);
                assert_eq!(r.failed[0].code, "INTERNAL", "桥臂(非守卫拒): {r:?}");
            }
            other => panic!("应得 Delete 体, got {other:?}"),
        }
    }

    // ---------- 池命中发送 × 单飞锁解耦(field-fix 回归,2026-11-21)----------
    //
    // 场景:对端慢产(视频预览首帧悬 5s 池命中预算内 / 慢盘大目录悬 15s)时,
    // 池命中臂的**应答等待**原先横跨 per-device 单飞锁——同设备一切交互请求
    // (list/stat/thumb/取消拨号)排队到锁后,对端半死时预览流量放大重试,
    // 全部请求积压=「整机卡死」。修复后:单飞锁只串行「拨号+入池」段,发送
    // 与应答等待全程锁外。两测同构镜像,各钉一面(慢预览不堵交互 / 慢 list
    // 不堵预览)。
    //
    // rig:进程内真实 QUIC 对(core tests/ctrl.rs 的 make_dual_endpoint 房风;
    // e2e 打洞栈不可达,池条目 warm_insert 直插,免信令)——对端 serve_conn
    // 按请求体分速(每流 spawn 一任务,慢答不堵他流):一速睡 SLOW 后回流
    // (池命中首帧预算 5s 内),另一速即答。确定性锚 = oneshot「对端已收到
    // 慢请求」:此刻发起端必在等慢应答,并发对同一设备发第二请求,其耗时
    // 不得达到慢窗量级(修复前 ≈ 慢窗级排队,恰红)。

    use mtdss_core::identity::DeviceIdentity;
    use mtdss_core::transport::ctrl::CtrlStreamOut;
    use mtdss_core::transport::endpoint as ep;

    /// 慢应答窗(远小于池命中 5s 首帧预算;判定阈取其半,双侧余量)。
    const SLOW_RESPONSE_MS: u64 = 2500;

    /// 进程内 QUIC 对(A=发起端身份,B=对端):返回 (A 端点[warm_insert
    /// 保活锚], A 侧连接[入池], B 侧连接[挂 serve])。房式沿
    /// relaymem::loopback_pair / fallback::loopback_conn(make_server_endpoint
    /// + make_endpoint——daemon 单测进程内实证可用的回环 recipe;accept
    ///   必须与 connect 并发,顺序 await 死锁)。
    async fn pool_pair() -> (quinn::Endpoint, quinn::Connection, quinn::Connection) {
        use mtdss_core::transport::endpoint::{accept_pinned, make_endpoint, make_server_endpoint};
        let a = DeviceIdentity::generate();
        let b = DeviceIdentity::generate();
        let allowed_a: HashMap<String, VerifyingKey> =
            [(a.device_id.clone(), a.public_key())].into_iter().collect();
        let ep_b =
            make_server_endpoint(std::net::SocketAddr::from(([127, 0, 0, 1], 0)), &b, &allowed_a)
                .unwrap();
        let addr = ep_b.local_addr().unwrap();
        let ep_a = make_endpoint(std::net::SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let acc = tokio::spawn(async move { accept_pinned(&ep_b, &allowed_a).await.unwrap() });
        let conn = ep::connect_pinned(&ep_a, addr, &b.public_key(), &a).await.unwrap();
        let (server, peer_dev) = acc.await.unwrap();
        assert_eq!(peer_dev, a.device_id, "accept 侧对端身份必须吻合发起端");
        (ep_a, conn, server)
    }

    /// 单帧流式应答(一个 chunk 即 DataEnd;首帧 outcome 面足够)。
    fn one_chunk_stream() -> CtrlReply {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            let _ = tx.send(Ok(b"m4s".to_vec())).await;
        });
        CtrlReply::Stream(CtrlStreamOut { chunks: rx })
    }

    /// 对端在线目录快照(离线预检放行;本测试全程池命中,不触信令)。
    fn online_devices(peer: &str) -> Vec<serde_json::Value> {
        vec![serde_json::json!({"device_id": peer, "online": true, "name": "对端"})]
    }

    fn list_request(path: &str) -> CtrlRequest {
        CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                mtdss_proto::ctrl::ListRequest { path: path.into() },
            )),
        }
    }

    fn preview_request() -> mtdss_proto::ctrl::FileReadRangeRequest {
        mtdss_proto::ctrl::FileReadRangeRequest {
            device_id: "self".into(),
            path: "/影片.mp4".into(),
            mtime: 0,
            size: 0,
            offset: 0,
            len: 1,
        }
    }

    /// 慢预览(视频/段拉 = preview_streaming 池命中臂)在途时,同设备交互
    /// list 必须不被单飞锁挡住:耗时 << 慢窗,且先于慢应答完成。
    /// T6 快败面(V4-1b):拨号挂死注入 → preview_read_range 在建立期
    /// 总闸(20s,start_paused 注入钟)内 Timeout 上抛、体携稳定词;拨号
    /// 计数恰 1(超界无整程重试风暴)。总闸只罩 outcome 前——流消费不受
    /// 掐的断言由既有慢流用例(interactive_list_not_queued…族)承载。
    #[tokio::test(start_paused = true)]
    async fn preview_setup_budget_fails_fast_on_hung_dial() {
        let state = test_state();
        let peer = "peer-hung-dial".to_string();
        state.set_devices(online_devices(&peer));
        let pool = Arc::new(CtrlPool::new(ctrl_default_tuning()));
        pool.dial_hang
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let t0 = tokio::time::Instant::now();
        let err = match pool
            .preview_read_range(&state, &peer, preview_request())
            .await
        {
            Err(e) => e,
            Ok(_) => panic!("挂死拨号必失败"),
        };
        assert!(
            t0.elapsed() >= PREVIEW_SETUP_BUDGET,
            "建立期总闸内快败(注入钟): {:?}",
            t0.elapsed()
        );
        assert!(
            format!("{err:?}").contains(PREVIEW_SETUP_TIMEOUT_WORD),
            "稳定词直显: {err:?}"
        );
        assert_eq!(
            pool.dial_count
                .load(std::sync::atomic::Ordering::SeqCst),
            1,
            "拨号恰一次(超界无重试风暴)"
        );
    }

    #[tokio::test]
    async fn interactive_list_not_queued_behind_slow_preview_response() {
        let state = test_state();
        let peer = "peer-slow-preview".to_string();
        state.set_devices(online_devices(&peer));

        let (ep_a, conn, server) = pool_pair().await;
        let pool = Arc::new(CtrlPool::new(ctrl_default_tuning()));
        assert!(pool.warm_insert(&peer, ep_a, conn.clone(), None, false), "空池首插必入");

        // 对端 serve:FileReadRange 慢产(睡后再回流);List 即答。
        let (slow_tx, mut slow_rx) = tokio::sync::mpsc::channel::<()>(1);
        tokio::spawn(serve_conn(server, move |req| {
            let slow_tx = slow_tx.clone();
            async move {
                match req.body {
                    Some(mtdss_proto::ctrl::ctrl_request::Body::FileReadRange(_)) => {
                        let _ = slow_tx.send(()).await;
                        tokio::time::sleep(Duration::from_millis(SLOW_RESPONSE_MS)).await;
                        one_chunk_stream()
                    }
                    Some(mtdss_proto::ctrl::ctrl_request::Body::List(_)) => CtrlReply::Frame(
                        CtrlResponse {
                            version: mtdss_proto::CTRL_VERSION,
                            ok: true,
                            body: Some(mtdss_proto::ctrl::ctrl_response::Body::List(
                                mtdss_proto::ctrl::ListResponse {
                                    entries: Vec::new(),
                                    truncated: false,
                                },
                            )),
                        },
                    ),
                    _ => CtrlReply::Frame(CtrlResponse {
                        version: mtdss_proto::CTRL_VERSION,
                        ok: false,
                        body: None,
                    }),
                }
            }
        }));

        // ① 慢预览在途(preview_streaming 池命中臂;首帧预算 5s > 慢窗)
        let p_pool = pool.clone();
        let p_state = state.clone();
        let p_peer = peer.clone();
        let preview = tokio::spawn(async move {
            p_pool
                .preview_read_range(&p_state, &p_peer, preview_request())
                .await
        });
        // 确定性锚:对端已收到慢请求(发起端此刻正在等慢应答——修复前该
        // 等待正持单飞锁,修复后锁已放)
        tokio::time::timeout(Duration::from_secs(5), slow_rx.recv())
            .await
            .expect("慢请求须在首帧预算内送达对端")
            .expect("对端 serve 未断");

        // ② 同设备交互请求并发:list 不得排在慢应答后
        let t0 = std::time::Instant::now();
        let resp = pool
            .request(&state, &peer, list_request("/"))
            .await
            .expect("池命中 list 必成功");
        let list_elapsed = t0.elapsed();
        assert!(resp.ok, "list 应答: {resp:?}");
        assert!(
            list_elapsed < Duration::from_millis(SLOW_RESPONSE_MS / 2),
            "交互 list 不得排在慢预览应答后(修复前 ≈ {SLOW_RESPONSE_MS}ms 级): {list_elapsed:?}"
        );
        assert!(
            !preview.is_finished(),
            "完成序:交互请求须先于慢应答完成(慢答窗未到,预览不得已收尾)"
        );

        // ③ 慢预览最终成功(流式 outcome 首帧到手)
        let outcome = tokio::time::timeout(Duration::from_secs(10), preview)
            .await
            .expect("预览最终须完成")
            .expect("join 不 panic")
            .expect("预览池命中臂必成功");
        assert!(
            matches!(outcome, CtrlStreamOutcome::Stream(_)),
            "应得流式 outcome(Frame 面 = 慢答臂误配)"
        );
    }

    /// 镜像面:慢 list(慢盘大目录 = request 池命中臂)在途时,同设备预览
    /// (preview_streaming)必须不被单飞锁挡住:耗时 << 慢窗,且先于慢应答
    /// 完成。
    #[tokio::test]
    async fn preview_not_queued_behind_slow_list_response() {
        let state = test_state();
        let peer = "peer-slow-list".to_string();
        state.set_devices(online_devices(&peer));

        let (ep_a, conn, server) = pool_pair().await;
        let pool = Arc::new(CtrlPool::new(ctrl_default_tuning()));
        assert!(pool.warm_insert(&peer, ep_a, conn.clone(), None, false), "空池首插必入");

        // 对端 serve:List 慢(睡后再答);FileReadRange 即答。
        let (slow_tx, mut slow_rx) = tokio::sync::mpsc::channel::<()>(1);
        tokio::spawn(serve_conn(server, move |req| {
            let slow_tx = slow_tx.clone();
            async move {
                match req.body {
                    Some(mtdss_proto::ctrl::ctrl_request::Body::List(_)) => {
                        let _ = slow_tx.send(()).await;
                        tokio::time::sleep(Duration::from_millis(SLOW_RESPONSE_MS)).await;
                        CtrlReply::Frame(CtrlResponse {
                            version: mtdss_proto::CTRL_VERSION,
                            ok: true,
                            body: Some(mtdss_proto::ctrl::ctrl_response::Body::List(
                                mtdss_proto::ctrl::ListResponse {
                                    entries: Vec::new(),
                                    truncated: false,
                                },
                            )),
                        })
                    }
                    Some(mtdss_proto::ctrl::ctrl_request::Body::FileReadRange(_)) => {
                        one_chunk_stream()
                    }
                    _ => CtrlReply::Frame(CtrlResponse {
                        version: mtdss_proto::CTRL_VERSION,
                        ok: false,
                        body: None,
                    }),
                }
            }
        }));

        // ① 慢 list 在途(request 池命中臂;上界 15s >> 慢窗)
        let s_pool = pool.clone();
        let s_state = state.clone();
        let s_peer = peer.clone();
        let slow = tokio::spawn(async move {
            s_pool.request(&s_state, &s_peer, list_request("/大目录")).await
        });
        // 确定性锚:对端已收到慢 list(发起端正在等慢应答)
        tokio::time::timeout(Duration::from_secs(5), slow_rx.recv())
            .await
            .expect("慢请求须送达对端")
            .expect("对端 serve 未断");

        // ② 同设备预览并发:不得排在慢 list 后
        let t0 = std::time::Instant::now();
        let outcome = pool
            .preview_read_range(&state, &peer, preview_request())
            .await
            .expect("预览池命中臂必成功");
        let preview_elapsed = t0.elapsed();
        assert!(
            matches!(outcome, CtrlStreamOutcome::Stream(_)),
            "应得流式 outcome(Frame 面 = 慢答臂误配)"
        );
        assert!(
            preview_elapsed < Duration::from_millis(SLOW_RESPONSE_MS / 2),
            "预览不得排在慢 list 应答后(修复前 ≈ {SLOW_RESPONSE_MS}ms 级): {preview_elapsed:?}"
        );
        assert!(
            !slow.is_finished(),
            "完成序:预览须先于慢应答完成(慢答窗未到,list 不得已收尾)"
        );

        // ③ 慢 list 最终成功
        let resp = tokio::time::timeout(Duration::from_secs(10), slow)
            .await
            .expect("慢 list 最终须完成")
            .expect("join 不 panic")
            .expect("池命中臂必成功");
        assert!(resp.ok, "慢 list 应答: {resp:?}");
    }
}
