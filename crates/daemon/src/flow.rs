//! send/recv 信令 + 连接编排。
//!
//! 安全模型（不可妥协）：
//! - 对端公钥永远从服务器目录（GET /devices，按 device_id）解析，再用
//!   `PeersCache` 做 TOFU 固定：首次记录，之后必须一致。信封内的
//!   `sender_device_id` 字段是未签名数据，绝不用于密钥解析——验签一律用
//!   服务器目录 + TOFU 得到的公钥。入站信令的解析/固定/验签收口在枢纽
//!   (`crate::hub`,单连接收敛后唯一信令连接由它独占),本文件只编排
//!   发送面与接收落盘。
//! - 任何面向对端的信封（seal）之前必须先完成 TOFU 校验。
//! - 所有信令等待整体受 `SIGNAL_TIMEOUT` 约束,错误帧/连接关闭立即上抛;
//!   互拨连接（punch_connect）受其 PunchConfig 预算约束（默认 10s）。
//!
//! V3-6 T9(spec §4.4 语义③):落在中继路径的传输轮两端各自登记活跃中继
//! 轮([`RelayRoundGuard`]:构造即 register,Drop 即按连接认领 clear——轮
//! 终局全出口含 panic 展开统一收口);探洞豁免与回切轮换的消费面在
//! warm.rs,记忆本体见 [`crate::relaymem::PunchMemory`]。

use crate::fallback::{self, FallbackErr, FallbackRole, RelayPurpose};
use crate::hub::{wait_signal, SignalHub};
use crate::jobs::lock_ok;
use crate::mux::{XferHandoff, WARM_XFER_HANDOFF_TIMEOUT};
use crate::session::{PeersCache, Session};
use anyhow::{anyhow, Context, Result};
use ed25519_dalek::VerifyingKey;
use mtdss_core::identity::DeviceIdentity;
use mtdss_core::net::stun::gather_candidates;
use mtdss_core::protocol::manifest::SourceFile;
use mtdss_core::signaling::client::{ClientEvent, SignalingClient};
use mtdss_core::signaling::envelope::{seal, SignalBody, TransferPolicySig};
use mtdss_core::transport::intake::{DestIo, FsDestIo, INBOX_SENTINEL};
use mtdss_core::transport::{endpoint as ep, punch, transfer};
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::mpsc;

/// 单条信令往返的整体超时:枢纽 `wait_signal` 等对端信令(Accept/Candidates)
/// 各受它约束;信令连接建立另有同值上界(signaling_connect)。常驻接收的
/// 等来件无期限(recv 的语义就是长期等待),不受此常量约束。
pub(crate) const SIGNAL_TIMEOUT: Duration = Duration::from_secs(10);
/// 单次 relay 写入的超时：`SignalingClient::relay` 内部无超时，WS sink
/// 停滞/半死连接会让 mpsc send 永久 pending，必须在外层截断。
pub(crate) const RELAY_TIMEOUT: Duration = Duration::from_secs(10);
/// REST 请求超时。
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

// ---------- 身份与服务器目录 ----------

/// 加载 `home` 下的本机身份；首次运行自动生成并落盘 `identity.seed`（0600）。
/// home 由调用方显式传入（CLI 入口构造一次 mtdss_home() 后下传），同一进程
/// 内可并发驱动多个互不干扰的设备目录（集成测试依赖这一点）。
/// Task 8 撤 shim 后无外部调用者,收敛为 pub(crate)（对外入口是 account::
/// load_identity 与 daemon 内部编排）。
pub(crate) fn load_identity(home: &Path) -> Result<DeviceIdentity> {
    let p = home.join("identity.seed");
    if p.exists() {
        DeviceIdentity::from_seed_file(&p)
    } else {
        let id = DeviceIdentity::generate();
        id.save_seed(&p)?;
        Ok(id)
    }
}

// GET /devices 的 REST 面与 401 自愈统一收口在 `crate::account`
// (fetch_devices / fetch_devices_with_refresh),本文件不再保留重复实现
// (v3p6 修复:原双份实现同文案同行为,收口单份后 401 可检测、就地轮换
// 重试才覆盖全部调用面)。

/// REST 客户端：`ca` 存在时把它加为根证书（自签 https 场景），
/// None 用默认 webpki 根。
fn http_client(ca: Option<&Path>) -> Result<reqwest::Client> {
    let mut b = reqwest::Client::builder().timeout(HTTP_TIMEOUT);
    if let Some(ca) = ca {
        let pem = std::fs::read(ca).with_context(|| format!("read ca {}", ca.display()))?;
        let cert = reqwest::Certificate::from_pem(&pem)?;
        b = b.add_root_certificate(cert);
    }
    b.build().context("build http client")
}

/// 信令 WS 地址：server 的 http(s) 前缀重写为 ws(s) 后接 `/ws`。
/// 前缀逐字匹配，不做子串替换（旧实现对任意位置出现的 "http" 都会改写，
/// 会在带该子串的 host/路径里破坏 URL）；已是 ws(s):// 则透传；裸地址按
/// ws:// 处理。
fn ws_url(server: &str) -> String {
    let s = server.trim_end_matches('/');
    if let Some(rest) = s.strip_prefix("https://") {
        format!("wss://{rest}/ws")
    } else if let Some(rest) = s.strip_prefix("http://") {
        format!("ws://{rest}/ws")
    } else if s.starts_with("ws://") || s.starts_with("wss://") {
        format!("{s}/ws")
    } else {
        format!("ws://{s}/ws")
    }
}

/// 连接信令通道（握手本身也有超时，避免对端无响应时无限挂起）。
/// `pub(crate)`：Task 6 在线循环复用同一连接入口。
pub(crate) async fn signaling_connect(
    session: &Session,
    device_id: &str,
) -> Result<(SignalingClient, mpsc::Receiver<ClientEvent>)> {
    let url = ws_url(&session.server);
    let (client, ev) = tokio::time::timeout(
        SIGNAL_TIMEOUT,
        SignalingClient::connect_with(
            &url,
            &session.jwt,
            device_id,
            session.ca.as_deref(),
            mtdss_core::signaling::client::Keepalive::default(),
        ),
    )
    .await
    .map_err(|_| anyhow!("timed out connecting signaling at {url}"))?
    .context("connect signaling ws")?;
    Ok((client, ev))
}

/// 从服务器目录解析某 device_id 的 Ed25519 公钥。
/// 目录里没有该设备（或字段畸形）一律报错——绝不回退到信封内字段。
/// `pub(crate)`:枢纽控制通道(Task 4)按同一口径解析目标设备。
pub(crate) fn peer_pk_from(devices: &[serde_json::Value], device_id: &str) -> Result<VerifyingKey> {
    let entry = devices
        .iter()
        .find(|d| d["device_id"].as_str() == Some(device_id))
        .ok_or_else(|| anyhow!("device {device_id} not found in account directory"))?;
    let hexk = entry["pubkey"].as_str().context("peer pubkey missing")?;
    let bytes = hex::decode(hexk).context("peer pubkey is not hex")?;
    let arr: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("peer pubkey is not 32 bytes"))?;
    Ok(VerifyingKey::from_bytes(&arr)?)
}

/// TOFU 固定并持久化：首次记录，之后必须一致，变更即硬错误。
/// 缓存文件固定在 `home`（每设备目录独立）。`pub(crate)`:枢纽对入站信令
/// 开箱前同样经此固定(收发两侧同一份 peers.json,口径一致)。
pub(crate) fn tofu_pin(home: &Path, device_id: &str, pk: &VerifyingKey) -> Result<()> {
    let path = home.join("peers.json");
    let mut cache = PeersCache::load(&path)?;
    cache.expected_peer(device_id, pk)?;
    cache.save(&path)?;
    Ok(())
}

/// 会话 id 随机数(16 字节,防跨会话信令串扰)。`pub(crate)`:枢纽控制
/// 通道(ctrl.rs,Task 4)与发送/接收编排共用同一随机面。
pub(crate) fn rand_session_id() -> Vec<u8> {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    b.to_vec()
}

// ---------- 有界等待 ----------

/// 给任何可能无限 pending 的 `Result` 型 future 加超时上限（超时即 Err）。
/// 契约：future 在 `d` 内不完成 → 返回带 `label` 的超时错误，绝不永久挂起。
/// 公开以便测试直接用永不完成的 future 固定该契约;`SignalHub::relay`
/// 经它对无内建超时的 relay 写入截断。
pub async fn bounded<T>(
    label: &'static str,
    d: Duration,
    fut: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(d, fut)
        .await
        .map_err(|_| anyhow!("{label} timed out after {d:?} (peer unresponsive)"))?
}

// ---------- 信令等待 ----------

// 入站信令等待已收口到枢纽:hub.rs 的 wait_signal(定向等一条已验签信令)
// 与 wait_incoming_request(常驻接收等 ConnectRequest,发送方未知)取代旧
// wait_opened/wait_hello_stun/wait_connect_request——信封开箱/密钥解析/
// TOFU 固定统一在枢纽完成,本文件不再直接消费 mpsc 信令流。

// ---------- 打洞编排 ----------

/// 解析对端候选字符串 → SocketAddr（跳过不可解析并告警，截断 MAX_CANDIDATES）。
/// `pub(crate)`:枢纽控制通道(Task 4)复用同一候选交换消息格式。
pub(crate) fn parse_candidates(addrs: &[String]) -> Vec<SocketAddr> {
    addrs
        .iter()
        .filter_map(|a| match a.parse::<SocketAddr>() {
            Ok(s) => Some(s),
            Err(_) => {
                tracing::warn!("peer sent unparsable candidate {a}");
                None
            }
        })
        .take(mtdss_core::net::MAX_CANDIDATES)
        .collect()
}

/// 绑定 raw socket → STUN 候选收集 → 移交 quinn 建双角色端点(白名单=对端)。
/// 返回 (端点, 本端候选, 本侧对称 NAT 标记, STUN 可达标记)。候选收集是阻塞式查询
/// （最坏约 4s：primary 慢成功 + alt 超时，每次查询上限 2s）：必须在
/// socket 移交 quinn 之前完成，仍在对端 `SIGNAL_TIMEOUT`（10s）等待窗口内；
/// 通告为空或 STUN 不可达时降级为仅本地候选（stun_ok=false）。
/// **阻塞段(建 socket + STUN 收集)经 `spawn_blocking` 落阻塞线程池,端点构建
/// (轻量)留在异步侧**(V3-5 CI 根修:warmer 让打洞并发化、自动化后,
/// 2-worker 测试运行时上多台 daemon 的并发 gather 直跑会饿死异步 worker——
/// 响应端 accept 不到位 → 互拨 10s 预算耗尽;M3b「std 阻塞调用 spawn_blocking」
/// 同款债,此前打洞稀少而潜伏。测试空 STUN 场景 primary=本地地址查询必超时,
/// 每次打洞吃满 4s 阻塞,是最坏放大器)。
/// `tuning` 注入到端点服务端 config:本端 **accept** 的连接按它做 keep-alive/
/// 空闲超时(拨号侧经 `PunchConfig.tuning` 另行注入,两侧调优由此贯通)。
/// `pub(crate)`:枢纽控制通道(Task 4)按同一编舞建端点。
pub(crate) async fn setup_punch_endpoint(
    me: &DeviceIdentity,
    peer_id: &str,
    peer_pk: &VerifyingKey,
    stun: &[String],
    tuning: ep::TransportTuning,
) -> Result<(quinn::Endpoint, Vec<SocketAddr>, bool, bool)> {
    let stun_list: Vec<String> = stun.to_vec();
    // 阻塞段:bind + STUN 收集(每次查询上限 2s,最坏 4s)——不占异步 worker。
    let (sock, g) = tokio::task::spawn_blocking(move || -> Result<_> {
        let sock = std::net::UdpSocket::bind("0.0.0.0:0")?;
        let parsed: Vec<SocketAddr> = stun_list.iter().filter_map(|s| s.parse().ok()).collect();
        let (primary, alt) = match (parsed.first(), parsed.get(1)) {
            (Some(p), Some(a)) => (*p, *a),
            // 单条通告:主备同址。备端口查询与主端口同映射(自然判非对称),
            // gather 照常发生——不再误入本地降级分支。
            (Some(p), None) => (*p, *p),
            _ => {
                tracing::warn!("no usable STUN endpoints advertised; local candidates only");
                let local = sock.local_addr()?;
                (local, local) // primary 查询必失败 → gather 降级本地
            }
        };
        let g = gather_candidates(&sock, primary, alt)?;
        Ok((sock, g))
    })
    .await
    .context("punch endpoint setup (blocking pool)")??;
    if !g.stun_ok {
        tracing::warn!("STUN unreachable; local candidates only");
    }
    // 候选行稳定格式(netns 矩阵 grep 依赖 "candidates: local=[" 前缀):
    // local 不含 srflx 重复项;srflx 为空串表示无映射(STUN 不可达或映射==本地)。
    let srflx = g.srflx.map(|a| a.to_string()).unwrap_or_default();
    let locals: Vec<String> = g
        .addrs
        .iter()
        .filter(|a| Some(**a) != g.srflx)
        .map(|a| a.to_string())
        .collect();
    tracing::info!(
        "candidates: local=[{}] srflx=[{}] symmetric={}",
        locals.join(","),
        srflx,
        g.nat_symmetric
    );
    let mut allowed: HashMap<String, VerifyingKey> = HashMap::new();
    allowed.insert(peer_id.to_string(), *peer_pk);
    let epn = ep::make_dual_endpoint_tuned(sock, me, &allowed, tuning)?;
    Ok((epn, g.addrs, g.nat_symmetric, g.stun_ok))
}

/// punch 失败的统一诊断包装（spec §7：文案恒含本侧 NAT 类型）。
/// 对称时附建议；非对称追加 "local NAT non-symmetric"（排障可据此排除
/// 本侧 NAT 因素）。`pub(crate)`:枢纽控制通道(ctrl.rs,Task 4)把诊断
/// 全文收进 CtrlErr::Punch,与传输面同一文案口径。
pub(crate) fn punch_err(e: anyhow::Error, nat_symmetric: bool, mine: usize) -> anyhow::Error {
    let mut msg = format!("{e:#}; local candidates: {mine}");
    if nat_symmetric {
        msg.push_str("; local NAT appears symmetric (直连成功率较低,建议换网络或同网段)");
    } else {
        msg.push_str("; local NAT non-symmetric");
    }
    anyhow::anyhow!(msg)
}

// ---------- send / recv 编排选项 ----------

/// 重连策略:发送侧重试轮数与退避基数,接收侧断后接收窗口。
/// 退避 = backoff_base × 2^(attempt-1)(默认 1/2/4/8/16s,attempt 从 1 起)。
#[derive(Debug, Clone, Copy)]
pub struct RetryTuning {
    /// 发送方最大重连次数(总尝试 = max_reconnects + 1)。
    pub max_reconnects: u32,
    /// 退避基数(第 n 次重试前睡 backoff_base × 2^(n-1))。
    pub backoff_base: Duration,
    /// 接收方首次断连后的接收窗口:窗口内继续等来件,超窗报错。
    pub recv_window: Duration,
}

impl Default for RetryTuning {
    fn default() -> Self {
        Self {
            max_reconnects: 5,
            backoff_base: Duration::from_secs(1),
            recv_window: Duration::from_secs(300),
        }
    }
}

/// 发送编排选项(测试可注入小预算/短退避)。
#[derive(Debug, Clone, Copy, Default)]
pub struct SendOpts {
    pub retry: RetryTuning,
    pub punch: punch::PunchConfig,
    /// 中继强制注错(v2-P1c 测试面,沿 fault_close_after_files 先例):
    /// true = 跳过直连段直接走兜底编排(同机回环直连必通,e2e 测不到中继
    /// 路径);生产恒 false。
    #[doc(hidden)]
    pub fault_force_relay: bool,
    /// 暖传输复用禁用(V3-5 Stage B T5 测试面,沿 fault_force_relay 房风):
    /// true = 发送端暖臂整体回退(ConnectRequest 恒不带 warm_reuse,逐作业
    /// 打洞,行为=现状);false(derive Default)= 暖直连在场即免打洞复用。
    /// 生产恒 false;env `MTDSS_TEST_DISABLE_WARM_XFER=1` 经
    /// [`apply_test_env`] 注入(mtdssd 真实二进制的测试面)。
    #[doc(hidden)]
    pub fault_disable_warm_xfer: bool,
}

/// 接收编排选项。`fault_close_after_files` 为重连 e2e 的注错钩子
/// (第 n 个新 finalize 落盘后主动断连),生产恒为 None;`fault_force_relay`
/// 同 SendOpts(常驻接收的响应方兜底注错)。
#[derive(Debug, Clone, Copy, Default)]
pub struct RecvOpts {
    pub retry: RetryTuning,
    pub punch: punch::PunchConfig,
    #[doc(hidden)]
    pub fault_close_after_files: Option<usize>,
    #[doc(hidden)]
    pub fault_force_relay: bool,
}

/// 读单个环境调优值:缺失 → None;非法(非数字/空串/超界)→ warn 并返回
/// None(保持默认,绝不 panic)。`get` 抽象环境访问,便于单测注入。
fn test_env_num<T: std::str::FromStr>(
    get: &impl Fn(&str) -> Option<String>,
    key: &str,
) -> Option<T> {
    let raw = get(key)?;
    match raw.parse::<T>() {
        Ok(v) => Some(v),
        Err(_) => {
            tracing::warn!("ignored invalid {key}={raw:?} (keep default)");
            None
        }
    }
}

/// 测试注入面:从环境读调优旋钮写入两侧编排选项(五个数值旋钮 +
/// `MTDSS_TEST_DISABLE_WARM_XFER` 布尔旋钮,V3-5 Stage B T5)。生产
/// main.rs 以 `|k| std::env::var(k).ok()` 调用(经 `Daemon::start` →
/// start_inner,即 main.rs 入口的 env 推导路径);netns 矩阵/混沌测试靠
/// 它对**真实二进制**调参(没有源码级入口)。非法值 warn 后保持默认;
/// `MTDSS_TEST_KEEPALIVE_MS=0` 表示关闭 keep-alive(静默死链超时测试
/// 专用)。毫秒级注入不触碰 Task 4 在 transport_config 里的亚毫秒
/// debug_assert(0 已由本函数转成 None)。
///
/// 旋钮覆盖:`MAX_RECONNECTS` 只作用于**发送侧**重连循环(接收侧重连由
/// 窗口驱动,不读该字段,故不写 recv)。任一旋钮成功解析即 info 命名生效项。
pub fn apply_test_env(
    send: &mut SendOpts,
    recv: &mut RecvOpts,
    get: impl Fn(&str) -> Option<String>,
) {
    let mut applied: Vec<&str> = Vec::new();
    // IDLE_TIMEOUT_MS=0 不在表内语义中:quinn 把 0ms 空闲超时当作"不限",
    // 与本旋钮意图相反,且会触发 transport_config 的亚毫秒 debug_assert
    // (Task 4)——按非法值处理保持默认,保证注入面永不触碰该断言。
    if let Some(ms) = test_env_num::<u64>(&get, "MTDSS_TEST_IDLE_TIMEOUT_MS") {
        if ms == 0 {
            tracing::warn!("MTDSS_TEST_IDLE_TIMEOUT_MS=0 would disable the idle timeout; keep default");
        } else {
            let d = Duration::from_millis(ms);
            send.punch.tuning.max_idle_timeout = d;
            recv.punch.tuning.max_idle_timeout = d;
            applied.push("MTDSS_TEST_IDLE_TIMEOUT_MS");
        }
    }
    if let Some(ms) = test_env_num::<u64>(&get, "MTDSS_TEST_KEEPALIVE_MS") {
        // 0 → None:关闭 keep-alive(其余值换算毫秒间隔)
        let ka = (ms > 0).then(|| Duration::from_millis(ms));
        send.punch.tuning.keep_alive_interval = ka;
        recv.punch.tuning.keep_alive_interval = ka;
        applied.push("MTDSS_TEST_KEEPALIVE_MS");
    }
    if let Some(n) = test_env_num::<u32>(&get, "MTDSS_TEST_MAX_RECONNECTS") {
        send.retry.max_reconnects = n;
        applied.push("MTDSS_TEST_MAX_RECONNECTS(send)");
    }
    if let Some(ms) = test_env_num::<u64>(&get, "MTDSS_TEST_BACKOFF_MS") {
        send.retry.backoff_base = Duration::from_millis(ms);
        applied.push("MTDSS_TEST_BACKOFF_MS");
    }
    if let Some(ms) = test_env_num::<u64>(&get, "MTDSS_TEST_RECV_WINDOW_MS") {
        recv.retry.recv_window = Duration::from_millis(ms);
        applied.push("MTDSS_TEST_RECV_WINDOW_MS");
    }
    // 暖传输复用禁用(V3-5 Stage B T5):「1」= 禁用(发送端暖臂回退打洞,
    // 行为=现状);其余值按非法处理保持默认(暖复用开)——布尔旋钮无 0
    // 特殊语义,缺失即不进(applied 面零噪音)。
    if let Some(v) = get("MTDSS_TEST_DISABLE_WARM_XFER") {
        if v == "1" {
            send.fault_disable_warm_xfer = true;
            applied.push("MTDSS_TEST_DISABLE_WARM_XFER(send)");
        } else {
            tracing::warn!(
                "ignored invalid MTDSS_TEST_DISABLE_WARM_XFER={v:?} (keep default: warm xfer reuse enabled)"
            );
        }
    }
    if !applied.is_empty() {
        tracing::info!("test tuning applied via MTDSS_TEST_* env: {}", applied.join(","));
    }
}

/// ctrl 直连调优的 env 推导(V3-5 测试注入面):读 `MTDSS_TEST_CTRL_KEEPALIVE_MS`
/// / `MTDSS_TEST_CTRL_IDLE_MS`,在默认直连调优(ctrl_default_tuning,15s
/// 心跳)上覆写对应字段;两旋钮全缺(或全非法)→ None(DaemonOpts
/// .ctrl_tuning 的缺省语义)。生产 main.rs 以 `|k| std::env::var(k).ok()`
/// 调用,沿 [`apply_test_env`] 房风;`*_MS=0` 同按非法处理保持默认——ctrl
/// 面不需要「0=关心跳」语义,而 keepalive 0 在 quinn 即关保活、idle 0 即
/// 空闲不限,都与旋钮意图相反。
pub fn ctrl_tuning_from_env(
    get: impl Fn(&str) -> Option<String>,
) -> Option<mtdss_core::transport::endpoint::TransportTuning> {
    let mut t = crate::ctrl::ctrl_default_tuning();
    let mut applied: Vec<&str> = Vec::new();
    if let Some(ms) = test_env_num::<u64>(&get, "MTDSS_TEST_CTRL_KEEPALIVE_MS") {
        if ms == 0 {
            tracing::warn!("MTDSS_TEST_CTRL_KEEPALIVE_MS=0 would disable the keep-alive; keep default");
        } else {
            t.keep_alive_interval = Some(Duration::from_millis(ms));
            applied.push("MTDSS_TEST_CTRL_KEEPALIVE_MS");
        }
    }
    if let Some(ms) = test_env_num::<u64>(&get, "MTDSS_TEST_CTRL_IDLE_MS") {
        if ms == 0 {
            tracing::warn!("MTDSS_TEST_CTRL_IDLE_MS=0 would disable the idle timeout; keep default");
        } else {
            t.max_idle_timeout = Duration::from_millis(ms);
            applied.push("MTDSS_TEST_CTRL_IDLE_MS");
        }
    }
    if applied.is_empty() {
        None
    } else {
        tracing::info!("ctrl test tuning applied via MTDSS_TEST_CTRL_* env: {}", applied.join(","));
        Some(t)
    }
}

// ---------- 多路径输入收集 ----------

/// 多路径输入收集:文件 → file_name;目录 → 递归展开(read_dir 按名排序
/// 保稳定序),rel = `输入目录名/内部相对路径`。**空目录是合法传输项**
/// (spec §15.3):子树无可传文件的目录(真空/仅含被滤条目)按**目录行**
/// (rel 尾 `/`)成行,接收端建目录即成——顶层输入整树无文件也照常成行,
/// 不再「无可传内容」Err。预检:不存在 Err、符号链接跳过(记 warn)、
/// 跨输入 rel 重复 Err、输入名 `.mtdss`(目录或文件,大小写不敏感)Err
/// (接收方 intake 保留段)。目录内部路径以 `/` 拼接,与清单校验的分隔
/// 约定一致;目录行清单校验(尾 '/' 零文件零分块)见 manifest。
pub fn collect_items(paths: &[PathBuf]) -> Result<Vec<(PathBuf, String)>> {
    let mut items: Vec<(PathBuf, String)> = Vec::new();
    for input in paths {
        // symlink_metadata 不跟随符号链接:顶层 symlink 输入跳过(含存在性检查)
        let meta = std::fs::symlink_metadata(input)
            .with_context(|| format!("input path not accessible: {}", input.display()))?;
        if meta.is_symlink() {
            tracing::warn!("skip symlink input {}", input.display());
            continue;
        }
        let base = input
            .file_name()
            .and_then(|n| n.to_str())
            .context("input path has no UTF-8 file name")?
            .to_string();
        anyhow::ensure!(
            !base.eq_ignore_ascii_case(".mtdss"),
            "input name .mtdss is reserved for the receiver intake area: {}",
            input.display()
        );
        if meta.is_dir() {
            let before = items.len();
            walk_dir(input, &base, &mut items)?;
            if items.len() == before {
                // 整树无可传文件(空目录/仅含被滤条目):输入自身按目录行
                // 成行(§15.3)——接收端 mkdir 对端同名目录,零文件
                items.push((input.clone(), format!("{base}/")));
            }
        } else {
            anyhow::ensure!(
                meta.is_file(),
                "input {} is neither a regular file nor a directory",
                input.display()
            );
            items.push((input.clone(), base));
        }
    }
    // 跨输入 rel 重复:两份内容会争同一个落盘路径,发送侧直接拒绝。
    // 判定键剥掉目录行的尾 '/'——目录行 `same/` 与文件行 `same` 争的是
    // 同一落盘名字(接收端 mkdir/落件撞名),同为跨输入重复
    let mut seen: HashSet<String> = HashSet::new();
    for (_, rel) in &items {
        let key = rel.strip_suffix('/').unwrap_or(rel.as_str());
        anyhow::ensure!(
            seen.insert(key.to_string()),
            "duplicate rel path across inputs: {rel}"
        );
    }
    anyhow::ensure!(
        !items.is_empty(),
        "nothing to send (inputs missing or all symlinks)"
    );
    Ok(items)
}

/// 深度优先展开目录:read_dir 按文件名排序(同目录内容跨平台稳定输出),
/// 子目录递归;符号链接条目跳过并告警;竞态消失的条目跳过。子目录递归
/// 零产出(子树无可传文件)时按目录行成行(§15.3)——**最深的空目录**
/// 成行即可,祖先目录由接收端 mkdir -p 免费补齐,不为中间空层重复发行。
fn walk_dir(dir: &Path, prefix: &str, out: &mut Vec<(PathBuf, String)>) -> Result<()> {
    let mut entries: Vec<std::fs::DirEntry> = std::fs::read_dir(dir)
        .with_context(|| format!("read dir {}", dir.display()))?
        .collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry
            .file_name()
            .to_str()
            .context("non-UTF-8 file name inside input directory")?
            .to_string();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue; // 竞态消失:跳过
        };
        if meta.is_symlink() {
            tracing::warn!("skip symlink {} in input directory", path.display());
            continue;
        }
        // 接收方 intake 保留段:目录内名为 .mtdss 的条目(文件或目录,
        // 大小写不敏感,与 core fs 列表过滤、manifest 首段校验同口径)
        // 整段跳过,避免清单 rel 与接收端 intake 目录相撞
        if name.eq_ignore_ascii_case(".mtdss") {
            tracing::warn!("skip reserved .mtdss entry {}", path.display());
            continue;
        }
        let rel = format!("{prefix}/{name}");
        if meta.is_dir() {
            let before = out.len();
            walk_dir(&path, &rel, out)?;
            if out.len() == before {
                // 子树无可传文件:目录行(尾 '/')成行,接收端建目录即成
                out.push((path, format!("{rel}/")));
            }
        } else {
            out.push((path, rel));
        }
    }
    Ok(())
}

/// 路径形态源表速构(v2-P3 T4 源侧泛化):顶层输入(文件/目录)经
/// [`collect_items`] 原样展开成 `(SourceFile::Path, rel)` 表——展开逻辑零
/// 改动(路径形态行为与泛化前逐字节一致),仅在外面包一层形态标记。
/// 阻塞走盘落线程池(原在 run_send_with 内联,泛化后由调用方先行物化:
/// bridge 形态的表由 jobs 驱动经 SourceResolver 逐文件解析,两种形态汇入
/// 同一 run_send_with)。
pub(crate) async fn path_sources(paths: &[PathBuf]) -> Result<Vec<(SourceFile, String)>> {
    let paths = paths.to_vec();
    tokio::task::spawn_blocking(move || {
        collect_items(&paths)
            .map(|v| v.into_iter().map(|(p, rel)| (SourceFile::Path(p), rel)).collect())
    })
    .await
    .map_err(|e| anyhow!("扫描任务失败: {e}"))?
}

// ---------- send ----------

/// 事件方法名:接收完成通知(常驻接收轮落盘 ≥1 文件时广播,UI 徽标/弹窗
/// 消费;与系统通知 notify_one 共用同一文案)。
const EV_NOTIFY: &str = "event.notify";

/// 发送定向规格(M3c Task 5):随 ConnectRequest 走密封信封(服务器不可
/// 见,ws 帧与 signal.proto 不动)。全空 = legacy M2 行为(默认收件目录、
/// 无任务绑定、无策略),线上不携带空消息。
#[derive(Debug, Clone, Default)]
pub(crate) struct SendSpec {
    /// 定向落盘目录(空 = 接收方默认收件目录)。合法性由接收方按 fs
    /// normalize 口径判定,非法回退默认目录——发送方不预检,互通语义
    /// 收口在接收侧(旧接收端忽略未知字段,天然按默认目录处理)。
    pub target_dir: String,
    /// 任务绑定 id(空 = legacy;Task 6/7 的 jobs 注册表接线)。
    pub job_id: String,
    /// 任务代表名(V3-1 §6):发起端建卡时按代表名规则算好,随
    /// ConnectRequest 密封信封下发;接收端会话行非空取之,空(旧发送端
    /// 缺省)回退现状——两端同名。遗留 send 由 RPC 面按同一规则现算。
    pub display_name: String,
    /// 冲突策略(skip/overwrite,引擎形态;空表 → 线上不携带 policy)。
    pub policy: mtdss_core::transport::intake::TransferPolicy,
    /// R6g:源端清单字节合计(接收端匿名卡进度分母托底;0 = 不托)。
    pub total_bytes: u64,
}

/// 发送编排控制柄(M3c Task 6:jobs 驱动的暂停/取消/进度注入面;全空 =
/// 遗留 send 的零行为差——`SendCtl::default()`)。
///
/// - [`pause`](Self::pause):暂停门随轮进 `SendOptions::pause`(发送引擎
///   每波前/每条块流开启前挂起);重试循环轮间也持同一门(见
///   [`run_send_with`] 的暂停归因)。
/// - [`cancel`](Self::cancel):取消观察(watch 接收端),流内 select 感知
///   ——门等待/退避睡眠中即时以「已取消」收束。注册表(jobs)另有任务级
///   abort 兜底,双保险:abort 杀任务,select 让取消路径有干净的错误语义。
/// - [`progress`](Self::progress):发送进度回调,与内置 SendTracker 串联
///   (先 tracker 后回调,同一次事件两侧都见)——jobs 注册表的
///   files/bytes 聚合与节流事件经它驱动;遗留 send 为 None。
/// - [`on_relay`](Self::on_relay)(v2-P1c T5):中继兜底生效即调恰一次
///   (jobs 据此印作业 relay 标记);遗留 send 为 None。
#[derive(Default)]
pub(crate) struct SendCtl {
    /// 暂停门(与接收侧可共用同一 `Arc`;遗留 send 为 None)。
    pub pause: Option<std::sync::Arc<transfer::PauseGate>>,
    /// 取消观察;None = 无取消面(遗留 send)。
    pub cancel: Option<tokio::sync::watch::Receiver<bool>>,
    /// 进度回调(引擎 SendProgress 透传);None = 无消费面(遗留 send)。
    #[allow(clippy::type_complexity)] // HRTB 回调的接口契约形态(brief 口径)
    pub progress: Option<std::sync::Arc<dyn Fn(&transfer::SendProgress<'_>) + Send + Sync>>,
    /// 兜底生效回调(恰一次);None = 无消费面(遗留 send)。
    pub on_relay: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

/// 取消观察现值快查(true = 已置取消)。
fn ctl_cancelled(rx: &mut Option<tokio::sync::watch::Receiver<bool>>) -> bool {
    rx.as_mut().is_some_and(|r| *r.borrow_and_update())
}

/// 等待取消沿:置 true 即返回;无取消面(None)与发送端消失(防御分支,
/// 注册表的发送端随作业常驻)都等价「永不取消」——永久挂起,不误报。
async fn ctl_wait_cancelled(rx: &mut Option<tokio::sync::watch::Receiver<bool>>) {
    match rx.as_mut() {
        None => std::future::pending::<()>().await,
        Some(r) => loop {
            if *r.borrow_and_update() {
                return;
            }
            if r.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        },
    }
}

/// 带选项的发送编排:清单一次构建(全部重试共用同一份字节与 transfer_id,
/// 接收方按 rel 对账,断点续传才可能跨轮成立);每轮经枢纽在当前信令连接
/// 上重打洞并重传(枢纽离线即轮失败,在线循环退避重连后自愈),仅
/// Network(含信令/打洞失败)续轮退避重试,Rejected/Protocol 立即终局;
/// 终局失败按 rel→原始输入路径出成败清单。`pub(crate)`:send RPC(api.rs)
/// 与 jobs 驱动(jobs.rs,Task 6)经它编排,签名含枢纽句柄,不外泄到
/// crate 面。
///
/// ctl(Task 6)的暂停语义:**轮间在暂停门上挂起**——暂停期间不烧重连
/// 预算、不退避、不重打洞;若网络失败发生时门处于暂停态(连接死于用户
/// 挂起期间,典型如对端 QUIC idle 超时),该失败按暂停归因,attempt 不增
/// (预算 re-arm),门上等恢复后按原预算重试。pause + 断链 + resume 由此
/// 收敛:恢复后既有重试循环重新打洞,接收方按 .mtdss 记录对账断点续传。
/// 取消语义:门等待/退避睡眠流内 select 取消观察,即时以「已取消」收束
/// (注册表另有任务级 abort 兜底)。
#[allow(clippy::too_many_arguments)] // brief 钉死的形态:定向规格(SendSpec)与控制柄(SendCtl)在既有参数上追加
pub(crate) async fn run_send_with(
    state: &std::sync::Arc<crate::state::DaemonState>,
    session: &Session,
    home: &Path,
    hub: &SignalHub,
    sources: Vec<(SourceFile, String)>,
    to_device: &str,
    spec: &SendSpec,
    out_report: &(dyn Fn(&str) + Sync),
    opts: &SendOpts,
    ctl: &SendCtl,
) -> Result<()> {
    // 起步扫描合并为一次 spawn_blocking:身份加载(种子文件读/生成)+
    // 清单构建(逐文件读+哈希)——全是阻塞调用,直跑占死 async worker,
    // 与 ctrl 面同一收口纪律。源表(v2-P3 T4 泛化)由调用方先行物化:
    // 路径形态经 [`path_sources`] 顶层展开、bridge 形态逐文件
    // request_source 解析(fd 不 Clone,spawn_blocking 的 'static 界要求
    // 整表搬移,故参数取 owned Vec);字节合计改取清单面(与逐文件
    // metadata 同源 fstat,免第二次走盘)。内部错误文案原样透传,
    // JoinError(运行时收尾边缘)归扫描失败。
    let scan_home = home.to_path_buf();
    let session_device = session.device_id.clone();
    let (me, items, man, total) = tokio::task::spawn_blocking(move || -> Result<_> {
        let me = load_identity(&scan_home)?;
        // 双 id 入错排障面(seed vs session 各自来自哪台 home 是定位关键)。
        anyhow::ensure!(
            me.device_id == session_device,
            "identity seed does not match session.json device_id (home {}, seed {}, session {})",
            scan_home.display(),
            me.device_id,
            session_device
        );
        let man = mtdss_core::protocol::manifest::build_manifest(&sources, &me)
            .context("building manifest")?;

        let total: u64 = man.files.iter().map(|f| f.size).sum();
        Ok((me, sources, man, total))
    })
    .await
    .map_err(|e| anyhow!("扫描任务失败: {e}"))??;

    // 清单就绪行:send_log 事件/CLI 输出的首行(清单规模先于传输可见,e2e
    // 事件断言以「清单行」为传输已进入编排的锚点)。
    out_report(&format!("清单: {} 个文件,共 {total} 字节", items.len()));

    // 对端公钥:服务器目录 + TOFU(首次记录/之后必须一致),整个 run 固定。
    // 发送目标现拉目录(REST 为权威),不经枢纽缓存——目标刚刚上线/注册的
    // 场景下新鲜目录才是准的。401 自愈就地轮换并写回 session.json(长连跨
    // 24h 令牌过期:job 起手是 REST 面,WS 面只在握手验签,不轮换就 401)。
    let devices = crate::account::fetch_devices_with_refresh(session, |rotated| {
        state.update_session(rotated.clone())
    })
    .await?;
    let peer_pk = peer_pk_from(&devices, to_device)?;
    tofu_pin(home, to_device, &peer_pk)?;

    let tracker = Mutex::new(SendTracker::default());
    let ctx = SendCtx {
        me: &me,
        state: state.as_ref(),
        hub,
        to_device,
        peer_pk: &peer_pk,
        man: &man,
        items: &items,
        spec,
        ctl,
        punch: opts.punch,
        disable_warm_xfer: opts.fault_disable_warm_xfer,
        force_relay: opts.fault_force_relay,
        tracker: &tracker,
    };

    // 重试即策略:每轮 = 经枢纽走信令 + 重打洞 + send_files(接收方按清单
    // 续传);轮次耗尽或终局错误 → 按文件成败清单报告(直接在失败点返回,
    // 错误就地携带,不留跨循环的可变暂存)。暂停归因与取消 select 的设计
    // 依据见函数文档(ctl 段)。
    let mut cancel_rx = ctl.cancel.clone();
    let mut attempt: u32 = 0;
    let mut attempts_made: u32 = 0;
    loop {
        if ctl_cancelled(&mut cancel_rx) {
            anyhow::bail!("已取消");
        }
        // 轮间暂停门:挂起可被取消打断(取消优先于恢复)
        if let Some(gate) = ctl.pause.as_ref() {
            if gate.paused() {
                tokio::select! {
                    _ = gate.wait() => {}
                    _ = ctl_wait_cancelled(&mut cancel_rx) => anyhow::bail!("已取消"),
                }
            }
        }
        if attempt > 0 {
            // 指数退避 backoff_base × 2^(attempt-1);指数封顶 16 防 u32 溢出;
            // 退避睡眠可被取消打断
            let shift = (attempt - 1).min(16);
            let backoff = opts.retry.backoff_base * (1u32 << shift);
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = ctl_wait_cancelled(&mut cancel_rx) => anyhow::bail!("已取消"),
            }
        }
        attempts_made += 1;
        match send_round(&ctx).await {
            Ok(report) => {
                out_report(&format!(
                    "sent {} bytes ({} files)",
                    report.bytes_sent,
                    items.len()
                ));
                return Ok(());
            }
            Err(e) => {
                let go_on = retryable(&e);
                tracing::warn!("send attempt {attempt} failed (retryable={go_on}): {e}");
                if !go_on {
                    // Rejected/Protocol:立即终局,不空耗轮次
                    let t = lock_ok(&tracker);
                    return Err(failure_report(&items, &t, attempts_made, &e));
                }
                // 暂停归因:失败发生时门处于暂停态 → 断链由用户挂起所致
                // (非网络健康问题),不烧重连预算(attempt 不增);回到
                // 顶部门上等恢复,按原预算重试
                if ctl.pause.as_ref().is_some_and(|g| g.paused()) {
                    continue;
                }
                attempt += 1;
                if attempt > opts.retry.max_reconnects {
                    let t = lock_ok(&tracker);
                    return Err(failure_report(&items, &t, attempts_made, &e));
                }
            }
        }
    }
}

/// run_send_with 的跨尝试不变上下文(会话只服务轮前的目录拉取,不进轮内:
/// 信令面经枢纽,不再需要每轮会话)。
struct SendCtx<'a> {
    me: &'a DeviceIdentity,
    /// 守护进程共享状态(V3-5 Stage B T5):暖资格判定(ctrl 池
    /// `try_xfer_lock`/`warm_xfer_conn`)与打洞计数(`note_xfer_dial`)
    /// 的取用面;随 run_send_with 增参注入(hub 保留,最小 diff)。
    state: &'a crate::state::DaemonState,
    hub: &'a SignalHub,
    to_device: &'a str,
    peer_pk: &'a VerifyingKey,
    man: &'a mtdss_proto::manifest::Manifest,
    items: &'a [(SourceFile, String)],
    /// 定向规格(目录/任务/策略),每轮原样封进 ConnectRequest(密封信封内)。
    spec: &'a SendSpec,
    /// 控制柄(Task 6):暂停门随轮进 SendOptions;取消观察在重试循环层。
    ctl: &'a SendCtl,
    punch: punch::PunchConfig,
    /// 暖复用禁用(SendOpts.fault_disable_warm_xfer,测试面;生产恒 false)。
    disable_warm_xfer: bool,
    /// 中继强制注错(SendOpts.fault_force_relay,测试面;生产恒 false)。
    force_relay: bool,
    tracker: &'a Mutex<SendTracker>,
}

/// 暖臂失败收口的驱逐闸(V3-6 Task 3,spec §7-2:驱逐仅连接级失败):
/// 失败后连接已死(quinn 连接态终结——对端关/重置/传输错误)= 连接级 →
/// 驱逐;连接仍活 = 非连接级(流级读超时/取消/协议外中断、本地源文件 io
/// 等)→ 保留。分类**不走 `SendError::Network` 的 detail 字符串**——它是
/// 异质桶(「连接/流读写失败或中断」与本地源文件 io 同型),按串归类不可
/// 靠;连接活性才是稳健分类缝(`crate::ctrl::conn_alive` 零等待一次性
/// 轮询,与 ctrl.rs `classify_failure` 请求失败收口同一口径)。驱逐健康
/// 条目只是放大器:QUIC 流隔离下池内连接照常可用,保留则下一轮暖闸
/// ([`crate::ctrl::CtrlPool::warm_xfer_conn`])重评,真死自会显形。
fn warm_evict_wanted(conn: &quinn::Connection) -> bool {
    !crate::ctrl::conn_alive(conn)
}

/// 中继轮登记守卫(V3-6 T9,spec §4.4 语义③):构造 = 登记活跃中继轮
/// ([`crate::relaymem::PunchMemory::register_relay_round`],连接克隆句柄
/// 入库,同 peer 多轮累积);Drop = 按连接认领清账([`crate::relaymem::
/// PunchMemory::clear_relay_round`],stable_id 认条目——evict_entry 同款
/// 房风)。生命周期覆盖轮终局全出口:成功/失败/取消的 return、登录翻转
/// 收尾、任务 panic 展开(drop 先于 unwind)统一收口,登记不泄漏;并发
/// 同对端多轮(发送轮+接收轮并存,T5 并发化)各守卫只清自己的 conn,
/// 互不误清。构造点两处:send_round 中继路径落地处、recv_round_task 来
/// 件轮中继路径落地处(各守到函数/任务尾)。
struct RelayRoundGuard<'a> {
    mem: &'a crate::relaymem::PunchMemory,
    peer: &'a str,
    conn: quinn::Connection,
}

impl<'a> RelayRoundGuard<'a> {
    fn new(
        mem: &'a crate::relaymem::PunchMemory,
        peer: &'a str,
        conn: quinn::Connection,
        sid: u64,
    ) -> RelayRoundGuard<'a> {
        mem.register_relay_round(peer, conn.clone(), sid);
        Self { mem, peer, conn }
    }
}

impl Drop for RelayRoundGuard<'_> {
    fn drop(&mut self) {
        self.mem.clear_relay_round(self.peer, &self.conn);
    }
}

/// 单轮发送尝试(V3-5 Stage B T5 起四段编舞;fix 轮修正③失败语义):
/// ① 暖资格判定——`!fault_disable_warm_xfer` ∧ `!fault_force_relay`(中继
/// 注错轮必须真走中继,暖臂不得旁路)∧ ctrl 池 per-device try-lock 拿到
/// (`try_xfer_lock`,同设备并发第二传占用即回退)∧ 池内该对端活 mux 直连
/// 在场(`warm_xfer_conn`;旧端/中继/死条目 None),决定 ConnectRequest
/// 的 `warm_reuse` 位;② 发 ConnectRequest → 等 ConnectAccept(解
/// `warm_ok` 应答位);③ `warm_ok=true` → 暖臂:暖连接上
/// [`transfer::send_files_tagged`](带 TAG_TRANSFER 标签的控制流,接收端按
/// 槽登记簿移交——见 `warm_xfer_round`),成功即返回(xfer 锁随臂 drop);
/// 暖发送 Network 失败 → **按连接活性收口(V3-6 Task 3,spec §7-2,
/// `warm_evict_wanted` 闸)**:连接级死亡才**驱逐暖条目**(`CtrlPool::
/// evict_entry`,stable_id 认条目)+ 当轮失败上抛,绝不落④(fix 裁定:
/// 接收端应 warm_ok:true 后在槽上等移交,不在该 sid 的握手/Candidates
/// 环节,落④必逐轮空等 SIGNAL_TIMEOUT;驱逐把死条目显形收敛到当轮,重试
/// 轮重评暖闸→纯打洞自愈);非连接级(流级失败/本地源文件 io)失败原样
/// 上抛**不驱逐**(驱逐健康条目是放大器,2026-11-11 实机驱逐风暴实锤;
/// QUIC 流隔离连接照常可用,可重试性不变,重试轮重评暖闸);
/// Rejected/Protocol 类终局直接上抛,语义不变;`warm_ok=false`
/// (占用/旧端/中继)→ 落④;④ 既有打洞尾段原样(端点/候选交换/
/// connect_with_fallback/send_files)——**不重发 ConnectRequest**(接收端
/// 在该 sid 的既有握手中,会应 Candidates)。枢纽离线(无当前代际)或
/// 代际更替(订阅收 Closed)一律按 Network 分类(连接层问题,值得重试,
/// 在线循环退避重连后自愈);send_files 的错误分类原样上抛由外层策略分派
/// (Relay 终局不重试)。
async fn send_round(ctx: &SendCtx<'_>) -> Result<transfer::SendReport, transfer::SendError> {
    let me = ctx.me;
    let to = ctx.to_device;
    let hub = ctx.hub;
    let net = |e: anyhow::Error| transfer::SendError::Network(format!("{e:#}"));

    // 先订阅再发信令:Accept/Candidates 不会早于订阅窗口(漏帧即轮失败重试)
    let mut rx = hub
        .subscribe()
        .ok_or_else(|| anyhow!("信令未在线,无法发起发送"))
        .map_err(net)?;
    // 中继事件同样轮首订阅(先订阅后打洞:分配推送与死亡通告都有落点);
    // None 同「信令未在线」——兜底无从感知,按 Network 轮失败重试
    let mut relay_rx = hub
        .relay_events()
        .ok_or_else(|| anyhow!("信令未在线,无法发起发送"))
        .map_err(net)?;
    let stun = hub.stun();
    let session_id = rand_session_id();
    // 会话定界 nonce(v3p7 票②):每握手一份——随本 ConnectRequest 带给
    // 响应方(其兜底等推凭它过滤),并随兜底分配请求下发(服务器双帧回显
    // 后两端对上同一串);重试轮重新生成(新握手新标签)。
    let rendezvous = fallback::rendezvous_nonce();

    // ① 暖资格判定(V3-5 Stage B T5,spec §3.2 单连接单活跃暖传输轮的
    // 发送端闸):禁用旋钮/中继注错/try-lock 占用(同设备并发第二暖轮
    // 在途)/池无活 mux 直连(旧端/中继条目/死条目)任一不成立即
    // warm_reuse=false(接收端走既有打洞握手,现状路径)。try-lock 拿到
    // 且暖连接在场 → (占用闸, 暖连接) 随暖臂持有:臂未走成(warm_ok=false
    // 落④)或走成后终局(成功/失败皆 return)时随块结束/返回释放,闸面只
    // 覆盖真在暖连接上的传输轮。
    let warm = if !ctx.disable_warm_xfer && !ctx.force_relay {
        match ctx.state.ctrl().try_xfer_lock(to) {
            Some(xfer_lock) => ctx
                .state
                .ctrl()
                .warm_xfer_conn(to)
                .map(|conn| (xfer_lock, conn)),
            None => None,
        }
    } else {
        None
    };
    let warm_reuse = warm.is_some();

    // ② 发 ConnectRequest(暖资格成立携 warm_reuse:true)→ 等 ConnectAccept
    hub.relay(
        to,
        &seal(
            me,
            ctx.peer_pk,
            &SignalBody::ConnectRequest {
                session_id: session_id.clone(),
                // 定向三字段(M3c Task 5):空 spec = legacy(线上全空,旧
                // 接收端按默认目录/空策略处理,互通不破)
                target_dir: ctx.spec.target_dir.clone(),
                job_id: ctx.spec.job_id.clone(),
                // 任务代表名(V3-1 §6):建卡算好的那一个串原样下发,接收
                // 端会话行非空取之(空 = 旧端形态,对端回退现状)
                display_name: ctx.spec.display_name.clone(),
                policy: TransferPolicySig::from_engine(&ctx.spec.policy),
                // R6g:清单合计(SendSpec 携;0 缺省不编码)
                total_bytes: ctx.spec.total_bytes,
                // V3-5 Stage B T5:暖复用请求位——①暖资格三闸全过才置
                // true(接收端据此走暖传输轮,见 warm_xfer_round);旧端/
                // 禁用/占用/中继恒 false(接收端回既有握手,互通不破)
                warm_reuse,
                // 会话定界 nonce(V3-7 票②):本握手的路由标签,响应方
                // 兜底等推据此精确过滤(空 = 旧端形态,不过滤)
                rendezvous: rendezvous.clone(),
            },
        ),
    )
    .await
    .map_err(net)?;
    let warm_ok = match wait_signal(
        &mut rx,
        to,
        |b| matches!(b, SignalBody::ConnectAccept { session_id: s, .. } if *s == session_id),
    )
    .await
    .context("waiting for ConnectAccept")
    .map_err(net)?
    {
        SignalBody::ConnectAccept { warm_ok, .. } => warm_ok,
        // 谓词已滤形态,此处不可达;防御按 false 落既有打洞段
        _ => false,
    };

    // ③ accept 后分派:warm_ok=true → 暖臂——暖连接上开带 TAG_TRANSFER 的
    // 控制流跳过打洞(send_opts 装配照旧:暂停门进引擎;暖臂恒直连——
    // rate_kbps None 不配速、on_relay 不调、无死亡通告臂)。
    if let Some((_xfer_lock, conn)) = warm {
        if warm_ok {
            let send_opts = transfer::SendOptions {
                pause: ctx.ctl.pause.clone(),
                rate_kbps: None,
                ..Default::default()
            };
            let progress = |p: &transfer::SendProgress<'_>| {
                lock_ok(ctx.tracker).track(p);
                if let Some(cb) = &ctx.ctl.progress {
                    cb(p);
                }
            };
            match transfer::send_files_tagged(&conn, ctx.man, ctx.items, &progress, &send_opts)
                .await
            {
                Ok(report) => {
                    // 暖臂成功 = 直连成功(spec §4.1:暖池命中亦清账面)——
                    // 暖闸(`warm_xfer_conn`)只交付直连条目,暖臂轮**构造上
                    // 不可能落中继路径**(无登记/无回切交互),解 armed 与一
                    // 发闸零耦合,顺手清账:armed 残留会让下一个非暖资格轮
                    // (槽占用/非暖发送端)空骑限速中继
                    ctx.state.punch_memory().note_direct_success(to);
                    return Ok(report);
                }
                // 暖臂 Network 失败 → **按连接活性收口驱逐(V3-6 Task 3,
                // spec §7-2,`warm_evict_wanted` 闸)**,两臂:
                // - 连接级(quinn 连接态已终结)→ **驱逐暖条目 + 当轮失败
                //   上抛,绝不落④**(fix 裁定,WSL 五例):接收端已应
                //   warm_ok:true 后坐在槽登记簿等 TAG_TRANSFER 移交(15s
                //   有界),不在该 sid 的握手/Candidates 环节——④的候选等待
                //   必逐轮烧穿 SIGNAL_TIMEOUT(重试预算全灭);驱逐把陈旧
                //   条目(静默死连 conn_alive 假活 ≤60s/kill 重启留活弃新)
                //   的显形窗收敛到当轮,外层重试轮重评暖闸(条目已驱 →
                //   warm_xfer_conn None)→ 纯打洞 ConnectRequest
                //   (warm_reuse:false)→ 接收端回既有握手 → 自愈。
                // - 非连接级(连接仍活:流级读超时/取消/登录翻转,或本地
                //   源文件 io——Network 是异质桶,串归类不可靠)→ **不驱逐**,
                //   失败原样上抛:QUIC 流隔离,池内连接照常可用;驱逐健康
                //   条目只是放大器(每拆一次健康暖连,下一轮必烧一次打洞
                //   ——2026-11-11 实机驱逐风暴实锤)。可重试性不变(Network
                //   仍 retryable,外层重试轮重评暖闸)。
                Err(transfer::SendError::Network(detail))
                    if warm_evict_wanted(&conn) =>
                {
                    tracing::warn!(
                        detail = %detail,
                        "暖臂发送失败(连接级),驱逐暖条目并当轮失败(重试轮重评暖闸走打洞)"
                    );
                    ctx.state.ctrl().evict_entry(to, &conn);
                    return Err(transfer::SendError::Network(format!(
                        "暖臂发送失败(已驱逐暖条目,重试轮走打洞): {detail}"
                    )));
                }
                // 非连接级:暖条目保留,失败原样上抛(重试轮重评暖闸)
                Err(transfer::SendError::Network(detail)) => {
                    tracing::warn!(
                        detail = %detail,
                        "暖臂发送失败(非连接级),保留暖条目(流隔离,失败原样上抛)"
                    );
                    return Err(transfer::SendError::Network(detail));
                }
                // Rejected/Protocol 终局:直接上抛,语义不变(连接健在携
                // 拒绝帧/协议裁定,不驱逐)
                Err(e) => return Err(e),
            }
        }
        // 臂未走成(warm_ok=false——接收端确在该 sid 的既有握手,会应
        // Candidates)→ 落④:不重发 ConnectRequest,xfer 锁随本块结束释放。
        // (暖臂走成后的失败一律上方 return,不经此——fix 红线。)
    }

    // ④ 既有打洞尾段原样。打洞尾段入口计数(V3-5 Stage B T5,「真打过洞」
    // 观测面):暖臂/池命中不经此——连续两作业计数不变即免打洞验收线的
    // 证据面。
    ctx.state.note_xfer_dial();

    // Accept 后建双角色端点,回发本端 Candidates,再等对端 Candidates,
    // 双方互拨(punch_connect 内部完成 accept 竞速与角色固定)
    let (epn, mine, nat_symmetric, _stun_ok) =
        setup_punch_endpoint(me, to, ctx.peer_pk, &stun, ctx.punch.tuning)
            .await
            .map_err(net)?;
    hub.relay(
        to,
        &seal(
            me,
            ctx.peer_pk,
            &SignalBody::Candidates {
                session_id: session_id.clone(),
                addrs: mine.iter().map(|a| a.to_string()).collect(),
            },
        ),
    )
    .await
    .map_err(net)?;
    let theirs = match wait_signal(
        &mut rx,
        to,
        |b| matches!(b, SignalBody::Candidates { session_id: s, .. } if *s == session_id),
    )
    .await
    .context("waiting for peer Candidates")
    .map_err(net)?
    {
        SignalBody::Candidates { addrs, .. } => parse_candidates(&addrs),
        other => {
            return Err(transfer::SendError::Protocol {
                reason: format!("unexpected signal body {other:?}"),
            })
        }
    };

    let mut allowed: HashMap<String, VerifyingKey> = HashMap::new();
    allowed.insert(to.to_string(), *ctx.peer_pk);
    // punch 段换 connect_with_fallback(两侧端点/白名单/候选交换流程不动,
    // 仅互拨段替换):直连 Ok 即直连;穷尽且资格在手走中继兜底;错误面按
    // FallbackErr 分派——Denied(4/5)终局,Direct/Failed(含拒 6 超并发,
    // 修复轮裁定改可重试)归 Network 照旧可重试。armed 记忆消费(V3-6
    // Task 6,spec §4.3):记忆面随 state 下传——armed ∧ 资格在手跳直连段
    // 直分配,中继 RelayFailed 反转补拨直连;拨号 Ok 清账 / Err 记账。
    let outcome = fallback::connect_with_fallback(
        hub,
        &mut relay_rx,
        me,
        to,
        ctx.peer_pk,
        &epn,
        &theirs,
        ctx.punch,
        FallbackRole::Initiator,
        RelayPurpose::Transport,
        // 会话定界 nonce(V3-7 票②):与本 ConnectRequest 同串——兜底
        // 分配请求携入,服务器回显后响应方凭它锁定本握手推送
        &rendezvous,
        ctx.force_relay,
        Some(ctx.state.punch_memory()),
    )
    .await;
    let (conn, relay_path) = match outcome {
        Ok(o) => (o.conn, o.relay),
        Err(FallbackErr::Direct(e)) => {
            // 直连败且无兜底:今日 punch_err 口径(NAT 标签 + 候选数)
            return Err(transfer::SendError::Network(format!(
                "{}",
                punch_err(e, nat_symmetric, mine.len())
            )));
        }
        Err(FallbackErr::RelayDenied { code }) => {
            // 终局(裁定 G):文案映射收口在 fallback,外层 retryable()=false
            return Err(transfer::SendError::Relay {
                code,
                message: fallback::denied_message(code),
            });
        }
        Err(FallbackErr::RelayFailed(m)) => {
            // 分配 2/等待超窗/兜底互拨败:照旧可重试
            return Err(transfer::SendError::Network(m));
        }
    };

    // 传输(大文件耗时合法,不限时;QUIC 断连自行报错,由外层重试策略分派)。
    // ctl(Task 6):暂停门进 SendOptions——发送引擎每波前/每条块流开启前
    // 挂起(在途写不受影响,接收侧靠 QUIC 流控背压);进度回调与内置
    // SendTracker 串联(先 tracker 后回调,跨轮累计语义两侧一致)。
    // T6 注入点(裁定 Ruling 1)已接线:中继路径把分配速率下发发送引擎——
    // 发送端按速率配速(合作式,决策 2;服务端令牌桶仍权威),直连 None
    // 不配速(传输面零改动)。
    let send_opts = transfer::SendOptions {
        pause: ctx.ctl.pause.clone(),
        rate_kbps: relay_path.as_ref().map(|rp| rp.rate_kbps),
        ..Default::default()
    };
    let progress = |p: &transfer::SendProgress<'_>| {
        lock_ok(ctx.tracker).track(p);
        if let Some(cb) = &ctx.ctl.progress {
            cb(p);
        }
    };
    // 兜底生效即报恰一次(jobs 印 relay 标记;遗留 send 无回调面);中继
    // 路径的传输段增死亡通告臂:Dead{sid} 命中按死因经 relay_dead_err 收束
    // (quota/disabled 终局,idle/空 Network 可重试),直连无死亡面该臂
    // 恒挂起(等传输侧结算)。
    // 中继轮登记守卫槽(T9,spec §4.4 语义③):本轮落在中继路径即在
    // on_relay 处登记,守卫活到函数尾——轮终局(成功/失败)Drop 按连接
    // 认领清账(panic 展开同收);登记判据面(探洞豁免/回切轮换)在
    // warm.rs 消费。
    let mut _relay_guard: Option<RelayRoundGuard> = None;
    if let Some(rp) = &relay_path {
        if let Some(cb) = &ctx.ctl.on_relay {
            cb();
        }
        // 中继轮登记(T9,spec §4.4 语义③):本轮落在中继路径 → 守卫
        // 登记活跃中继轮(守卫持克隆,传输用本体;会话号随登记——回切
        // 轮换除 close 半连外还要显式释放会话);Drop = 按连接认领清账
        _relay_guard = Some(RelayRoundGuard::new(
            ctx.state.punch_memory(),
            to,
            conn.clone(),
            rp.sid,
        ));
    }
    let relay_sid = relay_path.as_ref().map(|rp| rp.sid);
    // 竞速子形态一(2026-12-11 CI 两连红根修):select 双臂齐备时随机取一
    // ——随机取了传输臂,dead_watch 已消费的 Dead{sid} 死因随败臂丢弃,
    // 缓冲里也收不回(broadcast 收过即过)。臂体内先捕获死因,让下方收束
    // 面确定性拿到,不再赌随机。
    let mut dead_reason: Option<String> = None;
    let dead_watch = async {
        match relay_sid {
            Some(sid) => fallback::wait_relay_dead(&mut relay_rx, sid).await,
            None => std::future::pending::<String>().await,
        }
    };
    let r = tokio::select! {
        r = transfer::send_files(&conn, ctx.man, ctx.items, &progress, &send_opts) => r,
        reason = dead_watch => {
            let e = fallback::relay_dead_err(&reason);
            dead_reason = Some(reason);
            Err(e)
        }
    };
    // 竞速收束(终局死因不误判 retryable):数据面(QUIC)与信令面(Dead
    // 广播)无跨信道顺序保证——负载下 send_files 的 Network 错常先于信令
    // 面 Dead{sid} 帧到达,select 归 Network → retryable()=true → 空耗
    // 一轮重试(quota_kill_terminal 两连红:「共尝试 2 轮」)。传输臂网络
    // 错时按两路补死因:select 已捕获的(双臂齐备子形态)优先;否则
    // 1s 有界宽限扫描广播缓冲(竞速子形态二:数据面错先达、死因帧
    // 随后落盘;250ms 在 2026-12-11 极慢跑机上仍漏——Dead 帧跨信道
    // 迟滞可超 250ms,纯错误路径有界 1s 不伤成功路径)。命中按
    // relay_dead_err 收束——quota/disabled 终局,
    // idle/空良性死因仍 Network 可重试不放大;窗尽无 Dead = 真网络错,
    // 原错误原样上报不另造。dead_watch 臂(Dead 先达的正常序)不受影响。
    if matches!(r, Err(transfer::SendError::Network(_))) {
        if dead_reason.is_none() {
            if let Some(sid) = relay_sid {
                dead_reason =
                    fallback::wait_relay_dead_grace(&mut relay_rx, sid, Duration::from_millis(1000))
                        .await;
            }
        }
        if let Some(reason) = dead_reason {
            return Err(fallback::relay_dead_err(&reason));
        }
    }
    r
}

/// 重试分类:仅网络层错误值得重连;对端明确拒绝与协议违规是终局,
/// 空耗重试轮次没有意义。v2-P1c:中继终局(`SendError::Relay`——分配被拒
/// 4/5 或会话死于 quota/disabled,裁定 G)同属不可重试;拒 6 超并发经
/// RelayFailed 归 Network 可重试(修复轮裁定:容量瞬态自愈)。
/// `pub`:flow_unit 集成测试直驱钉死该契约(Relay 恒 false)。
pub fn retryable(e: &transfer::SendError) -> bool {
    matches!(e, transfer::SendError::Network(_))
}

/// 跨尝试累计的发送进度(终局失败报告的数据源):FileDone 记已在对端完整
/// 落盘的文件;Bytes 记每文件最后一次快照(后续轮次计数从 0 重新累计,
/// 因此跨尝试取最大值)。
#[derive(Default)]
struct SendTracker {
    done: HashSet<String>,
    bytes: HashMap<String, (u64, u64)>,
}

impl SendTracker {
    fn track(&mut self, p: &transfer::SendProgress<'_>) {
        match p {
            transfer::SendProgress::FileBegin { .. } => {
                // 调度决策事件:不进 tracker 聚合(完成/字节两口径不变)
            }
            transfer::SendProgress::FileDone { rel } => {
                self.done.insert(rel.to_string());
            }
            transfer::SendProgress::Bytes { rel, done, total } => {
                let e = self.bytes.entry(rel.to_string()).or_insert((0, *total));
                if *done > e.0 {
                    e.0 = *done;
                }
                e.1 = *total;
            }
        }
    }
}

/// 终局失败报告:rel 映射回用户原始输入路径,按 已完成/部分传输/未完成
/// 分栏列出(空栏保留标题,便于调用方稳定解析文案)。
fn failure_report(
    items: &[(SourceFile, String)],
    tracker: &SendTracker,
    attempts: u32,
    last: &transfer::SendError,
) -> anyhow::Error {
    let mut done: Vec<String> = Vec::new();
    let mut partial: Vec<String> = Vec::new();
    let mut never: Vec<String> = Vec::new();
    for (orig, rel) in items {
        // 显示面:路径原样;fd 形态无路径可显,以形态占位(rel 仍在行内,
        // bridge 条目的可读锚点即 rel)
        let orig = match orig {
            SourceFile::Path(p) => p.display().to_string(),
            #[cfg(unix)]
            SourceFile::Fd(_) => "(bridge 源)".to_string(),
        };
        if tracker.done.contains(rel) {
            done.push(format!("  {} ({})", orig, rel));
        } else if let Some(&(d, t)) = tracker.bytes.get(rel).filter(|(d, _)| *d > 0) {
            partial.push(format!("  {} ({}) {d}/{t} 字节", orig, rel));
        } else {
            never.push(format!("  {} ({})", orig, rel));
        }
    }
    let mut msg = format!("发送失败(共尝试 {attempts} 轮,最后错误: {last})");
    for (title, list) in [
        ("已完成", &done),
        ("部分传输", &partial),
        ("未完成", &never),
    ] {
        msg.push_str(&format!("\n{} {} 项:", title, list.len()));
        if list.is_empty() {
            msg.push_str("(无)");
        } else {
            for line in list {
                msg.push_str(&format!("\n{line}"));
            }
        }
    }
    anyhow::anyhow!(msg)
}

// ---------- recv ----------

// 单连接收敛后,接收编排只剩常驻接收一路(等 ConnectRequest 在枢纽的来件
// 请求通道上;信封开箱/密钥解析/TOFU 固定统一由枢纽完成)。旧的一次性
// CLI 接收面(run_recv/run_recv_with:自建信令连接 + 接收窗口)随 CLI 转
// 纯 IPC 客户端、信令连接收敛为枢纽单连一并移除——自建连接正是 presence
// 槽互抢 bug 的根源。

/// 来件请求(常驻接收从定向通道取出的已验签 ConnectRequest,解构后的
/// 平铺形态):`target_dir`/`job_id`/`policy` 为 M3c Task 5 的定向三字段,
/// 空值 = legacy;`display_name` 为 V3-1 §6 的任务代表名,空(旧发送端
/// 缺省)= 接收端会话行回退现状;`warm_reuse` 为 V3-5 Stage B 的暖复用
/// 请求位(发送端①暖资格三闸全过才置位,T5 已接线——见 `send_round`;
/// 旧端/占用/中继恒 false);`rendezvous` 为 V3-7 票②的会话定界 nonce
/// (发送端每握手生成,接收端兜底等推凭它过滤本握手推送;空 = 旧发送端
/// 形态,不过滤)。
struct IncomingRequest {
    from: String,
    session_id: Vec<u8>,
    target_dir: String,
    job_id: String,
    display_name: String,
    policy: Option<TransferPolicySig>,
    warm_reuse: bool,
    rendezvous: String,
    /// R6g:源端清单合计(接收端匿名卡 seed_total_floor 托进度分母)。
    total_bytes: u64,
}

/// 直读枢纽来件请求通道等第一条 ConnectRequest:发送方未知,不能用
/// `wait_signal` 的定向过滤。无期限(常驻接收语义:recv 就是长期等来件);
/// 通道随枢纽代际安装即存在,取件晚于来件时来件在缓冲排队(广播无订阅者
/// 即丢,来件请求不可丢);通道关闭(连接代际更替)→ Err,调用方回外层
/// 重取下一代际的接收端。
async fn wait_incoming_request(
    rx: &mut mpsc::Receiver<crate::hub::SignalEvt>,
) -> Result<IncomingRequest> {
    loop {
        match rx.recv().await {
            Some((
                from,
                SignalBody::ConnectRequest {
                    session_id,
                    target_dir,
                    job_id,
                    display_name,
                    policy,
                    warm_reuse,
                    rendezvous,
                    total_bytes,
                },
            )) => {
                return Ok(IncomingRequest {
                    from,
                    session_id,
                    target_dir,
                    job_id,
                    display_name,
                    total_bytes,
                    policy,
                    warm_reuse,
                    rendezvous,
                });
            }
            Some(_) => {} // 其他体(通道只投递请求类,防御分支):忽略
            None => anyhow::bail!("信令连接代际更替(等待来件被打断)"),
        }
    }
}

/// 绝对形态判定(core `fs::normalize` 的同口径镜像,daemon 侧只读判定):
/// Windows = `X:` 盘符,长度>2 时第三字符必须是 `\`/`/`——`C:foo` 是「C 盘
/// 当前目录下的 foo」盘符相对形态,语义随进程当前目录漂移,Task 1 起拒不
/// 接受;Unix = `/` 前缀。接收侧用于信令 target_dir 的合法性判定(非法回
/// 退默认收件目录);发送侧 jobs 面(Task 6)用同一口径在 transfer.start
/// 即拒非法 dir(作业化传输有同步反馈面,不把坏目录放进异步驱动)。
#[cfg(windows)]
pub(crate) fn absolute_form(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')
}

#[cfg(unix)]
pub(crate) fn absolute_form(path: &str) -> bool {
    path.starts_with('/')
}

/// **平台无关**绝对形态:Windows 形(`X:` / `X:\…` / `X:/…`)或 Unix 形
/// (`/…`)任一即真。用于**远端目录**的作业面预检(upload/remote_copy 的
/// 目标、编排回显的 target_dir)——目录属于**对端设备**,本机无从用本机
/// 规则判其对错(公网跨平台实测翻车点:Windows 操作端 put 到 Linux 的
/// `/home/…` 被本机 Windows 规则拒;Linux 源端回拒 Windows 操作端
/// download 的 `G:\…` 落盘目录)。真正的合法性由接收端在 ConnectRequest
/// 落地时按其自身平台判定(非法 warn + 回退默认收件目录,Task 5 语义)。
/// 本机目录(download 落盘 / local_copy)不走本函数——用 [`absolute_form`]
/// 本平台严格判。
///
/// 例外(v2-P3 T6):收件箱哨兵 `INBOX_SENTINEL` 视为合法远端形态——
/// 远端目的地可能是 Android 收件箱(接收端 resident loop 哨兵路由接
/// InboxDestIo,P4a 私有暂存),与「真合法性由接收端判定」同一口径(发送端无从否决;
/// 对端若是桌面,落地时按非法回退默认收件目录)。
pub(crate) fn remote_absolute_form(path: &str) -> bool {
    if path.contains('\0') || path.is_empty() {
        return false;
    }
    if path == INBOX_SENTINEL {
        return true;
    }
    // Unix 形:单前导 `/`(忽略多斜杠差异,`//x` 也算绝对——POSIX 容许)
    if path.starts_with('/') {
        return true;
    }
    // Windows 形:与 windows 版 absolute_form 同规则
    let b = path.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')
}

/// 接收轮重进前的固定小歇(防快败热旋:信令不可达/打洞失败等)。
/// V3-6 并发化后仅用于**派发器自身**的小歇(代际等待轮询、身份加载
/// 失败);轮任务尾的失败 pacing 已裁撤(见 [`resident_recv_loop`] 的
/// 裁撤注记)。
const RECV_ROUND_PACE: Duration = Duration::from_millis(500);

/// 并发接收轮上限(V3-6 spec §3):全局信号量限**同时在途**的轮任务数,
/// 默认 3。溢出来件不拒:在请求通道缓冲排队(REQUEST_CAP 有界),有轮
/// 释放许可证即依 FIFO 派发。
pub(crate) const RECV_ROUND_CONCURRENCY: usize = 3;

/// 并发上限的进程内生效值(env 注入缝,OnceLock 一次读定;
/// warm_debounce / punch_mem_ttl 同款 `_from` 房风):`MTDSS_RECV_CONCURRENCY`
/// = 并发上限(生产调优旋钮,非 `MTDSS_TEST_*` 测试族——接收资源面的
/// 运维旋钮)。缺失 → 钉死默认;非法(非数字/空串)或 0 → warn 保持默认
/// (0 张许可证 = 接收全堵死,按误配处理不放大为故障)。
fn recv_round_concurrency() -> usize {
    static CACHE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| recv_round_concurrency_from(|k| std::env::var(k).ok()))
}

/// 并发上限映射纯函数(`get` 注入缝,单测同款房风):见 [`recv_round_concurrency`]。
fn recv_round_concurrency_from(get: impl Fn(&str) -> Option<String>) -> usize {
    match get("MTDSS_RECV_CONCURRENCY") {
        None => RECV_ROUND_CONCURRENCY,
        Some(raw) => match raw.parse::<usize>() {
            Ok(n) if n >= 1 => n,
            _ => {
                tracing::warn!(
                    "ignored invalid MTDSS_RECV_CONCURRENCY={raw:?} (keep default {RECV_ROUND_CONCURRENCY})"
                );
                RECV_ROUND_CONCURRENCY
            }
        },
    }
}

/// 接收单轮上下文(常驻接收;一次性 CLI 接收面已随单连接收敛移除——
/// 枢纽订阅是唯一信令来源,常驻循环是唯一接收编排)。
struct RecvRound<'a> {
    out_dir: &'a Path,
    me: &'a DeviceIdentity,
    punch: punch::PunchConfig,
    /// 目的地覆盖(P4a):Some = 收件箱轮(InboxDestIo,哨兵路由处构造)
    /// ——引擎的全部磁盘面经它;None = 桌面轮,recv_on_conn 处就地构造
    /// FsDestIo(桌面行为逐字节不变)。
    dest: Option<std::sync::Arc<dyn DestIo>>,
    /// 注错钩子(第 n 个新 finalize 落盘后主动断连),生产恒 None。
    fault: Option<usize>,
    /// 中继强制注错(v2-P1c 测试面:跳过直连段直接走响应方兜底),生产恒
    /// false。
    force_relay: bool,
    /// 信令携带的冲突策略(接收转换时已归一;空表与空 ctl 行为等价)。
    policy: mtdss_core::transport::intake::TransferPolicy,
    /// 来件轮暂停门(Task 7):进 RecvCtl——接收主循环挂起,发送端被
    /// QUIC 流控背压;下载轮经 transfer.pause 直达,匿名卡同通道。
    round_pause: Option<std::sync::Arc<transfer::PauseGate>>,
    /// 来件轮进度回调(Task 7):进 RecvCtl,RecvProgress → 注册表聚合。
    /// 复杂度豁免同 SendCtl.progress(HRTB 回调的接口契约形态,brief 口径)。
    #[allow(clippy::type_complexity)]
    round_progress: Option<std::sync::Arc<dyn Fn(&transfer::RecvProgress<'_>) + Send + Sync>>,
}

/// 一轮接收的结果:错误时也带回本轮已落盘路径(磁盘事实不随 Err 丢弃)。
struct RoundLanded {
    paths: Vec<PathBuf>,
    error: Option<anyhow::Error>,
}

/// 已握手连接上的接收落盘(传输进行中不可打断,活性由 QUIC 空闲超时治理)。
/// 错误也带回已落盘路径(磁盘事实不随 Err 丢弃)。
///
/// 单一装配点(M3c Task 6,闭合 Task 5 评审遗留):策略/进度/暂停统一装配
/// 进 RecvCtl,注错钩子(fault,测试面)只作为 close_after_files 参数叠加
/// 在**同一** ctl 上经 `recv_files_ctl_fault` 进引擎——注错轮与生产轮同一
/// 策略面,不再分流到空 ctl 的旧入口。进度/暂停(Task 7)来自来件轮控制
/// 三件套(resident loop 装配,下载轮与匿名卡同通道)。
/// RecvRound → 引擎装配(V3-5 Stage B T4 提为单份):策略/进度/暂停
/// 三件套(RecvCtl)与目的地解析(桌面 FsDestIo / 收件箱哨兵轮
/// InboxDestIo)——打洞臂([`recv_on_conn`])与暖臂([`recv_warm_on_ctl`])
/// 共用,两臂的引擎面逐字节同源。
fn round_engine_parts(ctx: &RecvRound<'_>) -> (transfer::RecvCtl, std::sync::Arc<dyn DestIo>) {
    let ctl = transfer::RecvCtl {
        policy: ctx.policy.clone(),
        // Arc 回调不能直接变 Box(搬移即丢共享):克隆 Arc 进 Box 闭包转接,
        // 两侧句柄同源同账。
        progress: ctx.round_progress.as_ref().map(|p| {
            let p = p.clone();
            Box::new(move |rp: &transfer::RecvProgress<'_>| p(rp))
                as Box<dyn Fn(&transfer::RecvProgress<'_>) + Send + Sync>
        }),
        pause: ctx.round_pause.clone(),
    };
    // 目的地接线(P4a):桌面一律 FsDestIo(接收引擎的全部磁盘面——
    // 对账/续写/终件/预检——经 DestIo 注入);收件箱哨兵轮
    // (RecvRound::dest,unix 门)覆盖为 InboxDestIo(私有暂存 FsDestIo
    // 薄包装 + final_state 记录门)。桌面路径构造点与形态逐字节不变。
    let dest: std::sync::Arc<dyn DestIo> = ctx
        .dest
        .clone()
        .unwrap_or_else(|| std::sync::Arc::new(FsDestIo::new(ctx.out_dir)));
    (ctl, dest)
}

async fn recv_on_conn(ctx: &RecvRound<'_>, conn: quinn::Connection) -> RoundLanded {
    let (ctl, dest) = round_engine_parts(ctx);
    let out = transfer::recv_files_ctl_fault(&conn, dest, &ctl, ctx.fault).await;
    RoundLanded {
        paths: out.paths,
        error: out.error.map(|e| e.context("transfer")),
    }
}

/// 暖连接 + 带 TAG_TRANSFER 标签控制流上的接收落盘(V3-5 Stage B T4 暖臂
/// 的传输调用,镜像 [`recv_on_conn`]):连接本体做 accept_uni 块流与对端
/// 证书读取,控制流两半已由 mux serve 经槽登记簿移交——引擎从 manifest
/// 读起照常推进(装配与打洞臂同源 [`round_engine_parts`])。暖轮无注错
/// 面(常驻循环恒 None,recv_files_on_ctl 亦不开注错臂)。
async fn recv_warm_on_ctl(ctx: &RecvRound<'_>, handoff: XferHandoff) -> RoundLanded {
    let (ctl, dest) = round_engine_parts(ctx);
    let out = transfer::recv_files_on_ctl(&handoff.conn, handoff.ctl, dest, &ctl).await;
    RoundLanded {
        paths: out.paths,
        error: out.error.map(|e| e.context("transfer")),
    }
}

/// 已收到 ConnectRequest 后的传输前握手:双角色端点(hub.stun 候选收集 →
/// socket 移交 quinn)→ 经枢纽回 Accept + 本端 Candidates → 等发送方
/// Candidates(wait_signal,信令往返各有 SIGNAL_TIMEOUT 内界)→
/// connect-with-fallback(punch 段:直连穷尽且资格在手时在轮首订阅的中继
/// 事件流上等本对端分配推送,响应方角色;armed 记忆在场时跳互拨直等推,
/// 等推窗 armed 态 5s→45s——`punch_mem` 由轮任务随 state 下传),返回打通
/// 的 QUIC 连接与中继路径(None = 直连)。发送方 TOFU 已由枢纽开箱时固
/// 定,这里回信(seal)之前密钥必然已通过服务器目录 + TOFU 校验。
#[allow(clippy::too_many_arguments)] // 轮装配的自然参数面(信令/中继两条订阅流随轮下传)
async fn recv_handshake(
    ctx: &RecvRound<'_>,
    hub: &SignalHub,
    from_device: &str,
    session_id: Vec<u8>,
    peer_pk: &VerifyingKey,
    rendezvous: &str,
    rx: &mut tokio::sync::broadcast::Receiver<crate::hub::SignalEvt>,
    relay_rx: &mut tokio::sync::broadcast::Receiver<crate::hub::RelayEvt>,
    punch_mem: Option<&crate::relaymem::PunchMemory>,
) -> Result<(quinn::Connection, Option<fallback::RelayPath>)> {
    let me = ctx.me;
    let (epn, mine, nat_symmetric, _stun_ok) =
        setup_punch_endpoint(me, from_device, peer_pk, &hub.stun(), ctx.punch.tuning).await?;
    // 双角色端点建好后回 Accept + 本端 Candidates,再等发送方 Candidates
    hub.relay(
        from_device,
        &seal(
            me,
            peer_pk,
            &SignalBody::ConnectAccept {
                session_id: session_id.clone(),
                // V3-5 Stage B:暖复用应答位恒 false——本函数即既有打洞
                // 握手(暖臂应答在 warm_xfer_round)
                warm_ok: false,
            },
        ),
    )
    .await?;
    hub.relay(
        from_device,
        &seal(
            me,
            peer_pk,
            &SignalBody::Candidates {
                session_id: session_id.clone(),
                addrs: mine.iter().map(|a| a.to_string()).collect(),
            },
        ),
    )
    .await?;
    let theirs = match wait_signal(
        rx,
        from_device,
        |b| matches!(b, SignalBody::Candidates { session_id: s, .. } if *s == session_id),
    )
    .await
    .context("waiting for sender Candidates")?
    {
        SignalBody::Candidates { addrs, .. } => parse_candidates(&addrs),
        other => anyhow::bail!("unexpected signal body {other:?}"),
    };

    let mut allowed: HashMap<String, VerifyingKey> = HashMap::new();
    allowed.insert(from_device.to_string(), *peer_pk);
    // punch 段换 connect_with_fallback(响应方角色:直连穷尽且资格在手时等
    // 本对端分配推送,超窗 RelayFailed 按轮失败重试);armed 记忆消费
    // (V3-6 Task 6,spec §4.3):armed 轮跳互拨直等推(窗 45s),中继
    // RelayFailed 反转补拨互拨;两侧端点/白名单/候选交换流程不动
    match fallback::connect_with_fallback(
        hub,
        relay_rx,
        me,
        from_device,
        peer_pk,
        &epn,
        &theirs,
        ctx.punch,
        FallbackRole::Responder,
        RelayPurpose::Transport,
        // 会话定界 nonce(V3-7 票②):来件 ConnectRequest 携来的本握手
        // 标签——等推凭它锁定本握手推送(空 = 旧发送端,不过滤)
        rendezvous,
        ctx.force_relay,
        punch_mem,
    )
    .await
    {
        Ok(outcome) => Ok((outcome.conn, outcome.relay)),
        Err(FallbackErr::Direct(e)) => Err(punch_err(e, nat_symmetric, mine.len())),
        // 响应方不分配,此分支不可达;防御映射与发起方同文案
        Err(FallbackErr::RelayDenied { code }) => Err(anyhow!(fallback::denied_message(code))),
        Err(FallbackErr::RelayFailed(m)) => Err(anyhow!(m)),
    }
}

// ---------- 常驻接收(守护进程) ----------

/// 关停等待:watch 边沿安全——先 `borrow_and_update` 查现值,再等边沿,
/// 防多个 select 站点先后消费同一次关停边沿后漏判。发送端消失(状态已弃)
/// 同样按关停处理。
async fn wait_shutdown(rx: &mut tokio::sync::watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// 来件轮控制三件套(Task 7):句柄进注册表槽位(cancel/pause 由
/// transfer.cancel/pause 直达),套件随 ctx 进 RecvCtl(pause 挂接收主循环,
/// progress 路由 RecvProgress)。
struct RoundCtl {
    cancel_rx: tokio::sync::watch::Receiver<bool>,
    pause: std::sync::Arc<transfer::PauseGate>,
}

/// 装配一轮的控制三件套(每个 ConnectRequest 一份):取消 watch 新建,暂停
/// 门新建(作业级暂停态在 `bind_incoming` 处种子进轮门,终审修复),进度
/// 回调闭包持 state Arc + job_id 调注册表聚合通道。
fn build_round_handle(
    state: &std::sync::Arc<crate::state::DaemonState>,
    job_id: &str,
) -> (crate::jobs::RoundHandle, RoundCtl) {
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    let gate = transfer::PauseGate::new();
    let st = state.clone();
    let jid = job_id.to_string();
    let progress: std::sync::Arc<dyn Fn(&transfer::RecvProgress<'_>) + Send + Sync> =
        std::sync::Arc::new(move |p: &transfer::RecvProgress<'_>| st.jobs().track_recv(&jid, p));
    let handle = crate::jobs::RoundHandle {
        cancel: cancel_tx,
        pause: gate.clone(),
        progress: progress.clone(),
    };
    (
        handle,
        RoundCtl {
            cancel_rx,
            pause: gate,
        },
    )
}

/// 来件轮取消观察:置 true 即返回;发送端消失(watch 发送端弃置)等价
/// 永不取消(防御,不误杀在途轮)。复用遗留 send 的取消等待原语。
async fn wait_round_cancel(rx: &mut tokio::sync::watch::Receiver<bool>) {
    let mut opt = Some(rx.clone());
    ctl_wait_cancelled(&mut opt).await;
}

/// 暖传输轮臂(V3-5 Stage B T4):资格三闸——请求位 warm_reuse ∧ 本端
/// 池内该对端活 mux 直连(`CtrlPool::warm_xfer_conn`,旧端/中继/死条目
/// None)∧ 槽登记成功(同设备并发第二暖来件 register None)——任一不
/// 成立返回 Ok(None),调用方落既有 recv_handshake 全套(其自回
/// warm_ok:false,现状路径)。三闸全过:回 `ConnectAccept{warm_ok:true}`,
/// 在槽上等 mux serve 移交的 TAG_TRANSFER 连接+控制流(handoff),到手即
/// [`recv_warm_on_ctl`] 在暖连接上收口,返回 Ok(Some(landed)) 汇入共用
/// landed 段。**Err = warm_ok:true 已回后的等待失败**(超时/取消沿/登录
/// 翻转/回信失败)——按等待阶段失败收口(与握手等待失败同走「匿名卡
/// failed / 下载绑定保持 running」;已应 warm_ok:true 再回 false 对端已在
/// 暖路上,落打洞握手只会对同一 sid 二次 Accept,不重试自愈留给发送端
/// 新会话,Review Focus 3)。槽生命周期:handoff 成功即被 serve 侧取走
/// (清位);等待失败一律 take 清位——迟到的移交流在 serve 侧撞空槽
/// warn+drop,不误伤后来的暖轮。
#[allow(clippy::too_many_arguments)] // 轮装配的自然参数面(recv_handshake 同款)
async fn warm_xfer_round(
    state: &std::sync::Arc<crate::state::DaemonState>,
    ctx: &RecvRound<'_>,
    warm_reuse: bool,
    from_device: &str,
    session_id: &[u8],
    peer_pk: &VerifyingKey,
    round_ctl: &mut RoundCtl,
    login_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<Option<RoundLanded>, anyhow::Error> {
    // 闸 1:请求位(发送端暖臂才置位;旧端/打洞轮恒 false)
    if !warm_reuse {
        return Ok(None);
    }
    // 闸 2:本端池内该对端活 mux 直连(接收端资格面;None → 打洞)
    if state.ctrl().warm_xfer_conn(from_device).is_none() {
        return Ok(None);
    }
    // 闸 3:槽登记(单设备单活跃暖轮;占用 → 本轮回 warm_ok:false 走打洞)
    let Some(handoff_rx) = state.xfer_slots().register(from_device) else {
        return Ok(None);
    };
    // 回 warm_ok:true:发送端见位即跳过打洞段,在暖连接上开带 TAG_TRANSFER
    // 的控制流。回信失败按等待阶段失败收口(recv_handshake 的 Accept 回信
    // 失败同款 `?` 口径),槽先清位再出栈。
    let accept = state
        .hub()
        .relay(
            from_device,
            &seal(
                ctx.me,
                peer_pk,
                &SignalBody::ConnectAccept {
                    session_id: session_id.to_vec(),
                    warm_ok: true,
                },
            ),
        )
        .await;
    if let Err(e) = accept {
        state.xfer_slots().take(from_device);
        return Err(e.context("回 ConnectAccept(warm_ok=true) 失败"));
    }
    // 有界等待 handoff(Review Focus 3):超时/取消沿/登录翻转任一先到即
    // 收口,常驻循环绝不挂死。失败一律 take 清位(见函数头槽生命周期)。
    let handoff = tokio::select! {
        r = handoff_rx => match r {
            Ok(h) => h,
            Err(_) => {
                state.xfer_slots().take(from_device);
                return Err(anyhow!("暖 handoff 通道关闭(移交方弃置)"));
            }
        },
        _ = tokio::time::sleep(WARM_XFER_HANDOFF_TIMEOUT) => {
            state.xfer_slots().take(from_device);
            return Err(anyhow!(
                "暖传输 handoff 等待超时({}s)",
                WARM_XFER_HANDOFF_TIMEOUT.as_secs()
            ));
        }
        _ = wait_round_cancel(&mut round_ctl.cancel_rx) => {
            state.xfer_slots().take(from_device);
            return Err(anyhow!("来件已取消(暖 handoff 等待)"));
        }
        r = login_rx.changed() => {
            let _ = r; // Err(发送端弃置,防御)同按翻转收口
            state.xfer_slots().take(from_device);
            return Err(anyhow!("登录态翻转,弃暖传输轮"));
        }
    };
    // handoff 到手(槽已被 serve 取走,清位完成):传输段取消沿同样在途;
    // 暖轮 relay 恒 None——无死亡通告臂(直连语义)。
    let landed = tokio::select! {
        r = recv_warm_on_ctl(ctx, handoff) => r,
        _ = wait_round_cancel(&mut round_ctl.cancel_rx) => RoundLanded {
            paths: Vec::new(),
            error: Some(anyhow::anyhow!("来件已取消")),
        },
    };
    Ok(Some(landed))
}

/// 常驻接收循环(守护进程;V3-6 spec §3 并发化重构):单连接收敛后的唯一
/// 接收编排 = **纯取件派发器**——等 ConnectRequest(无期限)→ 取全局信号量
/// 许可证([`RECV_ROUND_CONCURRENCY`],env 旋钮 `MTDSS_RECV_CONCURRENCY`)
/// → 把整轮 spawn 成独立任务([`recv_round_task`]),随即回环取下一件;
/// 第二台设备的传输不再排在在途轮之后串行 drain(§E9 五路并发实测瓶颈)。
/// 在线后对枢纽取**来件请求通道**、跨代际持有(每代际单枚,不可克隆——
/// 派发器独占);广播订阅与中继事件订阅改为**每轮任务自订**。连接代际
/// 更替(通道收 None)回外层对下一代重取。许可证满载时派发器停在
/// acquire 上,后来的来件在请求通道缓冲排队(REQUEST_CAP 有界,try_send
/// 满即弃由发送端重试自愈)。永不因 Ok/Err 返回,仅在 shutdown 触发或
/// 登出(登录态消失)时收尾;收尾即中止在途轮任务——对齐旧串行循环
/// 「整个循环被 abort」的关停语义(轮内各等待段本就有界,abort 只是收敛
/// 时刻的兜底)。登录翻转**不**中止在途轮(旧语义:轮内登录沿只杀等待
/// 段,传输段照跑完;换代后新来件走新代)。
///
/// **失败 pacing 裁撤注记**:旧串行轮每轮失败后 RECV_ROUND_PACE 小歇,
/// 防的是「同一循环立刻取下一件」的快败热旋;并发化后每轮任务恰处理
/// 一件、结束即释放许可证,接收侧不存在自发的「下一轮」——重试节奏由
/// 发送端退避梯子约束(失败 → 对端 backoff → 再来件),派发器只按来件
/// 到达行动,不可能空转。故轮任务尾不再 pacing(也避免失败轮占住许可
/// 证拖慢他轮);RECV_ROUND_PACE 仍用于派发器自身的小歇(代际等待轮询/
/// 身份加载失败)。
///
/// 运行参数读取口径:接收目录每轮现读(set_recv_dir 对下一来件自然生效,
/// 不再有重启通知机制);身份与编排选项按连接代际现读(启动注入,代内
/// 不变;身份提升为 `Arc<DeviceIdentity>` 每代际一份,轮任务克隆句柄)。
///
/// 来件作业面(Task 7):每个 ConnectRequest(轮任务内)装配轮控制三件套
/// (取消 watch、暂停门、进度回调)并落注册表——非空 job_id 且命中
/// download 作业 = 下载绑定(操作端预注册,进度/取消路由进作业);其余
/// (空 id 的 legacy 来件、未命中的异常 id)注册匿名 incoming 卡。轮终局:
/// 成功一律 done;失败仅匿名卡落 failed(源端旧式重试会起新卡),下载绑定
/// 轮保持 running——源端驱动自行重试,重来的请求重绑续流,终局失败由
/// download 驱动的 job_query 探测收口。
pub(crate) async fn resident_recv_loop(
    state: std::sync::Arc<crate::state::DaemonState>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let mut login_rx = state.login_watch();
    let rounds = std::sync::Arc::new(tokio::sync::Semaphore::new(recv_round_concurrency()));
    // 在途轮任务登记:派发器收尾(关停/防御退出)时逐一中止,对齐旧串行
    // 循环整体被 abort 的兜底语义;已完成句柄 abort 无操作。每次派发前
    // 清扫已完成项(不随轮数无界增长)。
    let mut live: Vec<tokio::task::JoinHandle<()>> = Vec::new();
    'recv: loop {
        // 未登录:通知驱动挂起(不轮询);关停即退
        while !state.logged_in() {
            tokio::select! {
                r = login_rx.changed() => {
                    if r.is_err() {
                        break 'recv; // 防御:发送端随 state 常驻,正常不可达
                    }
                }
                _ = wait_shutdown(&mut shutdown) => break 'recv,
            }
        }
        // 等连接代际并取来件请求通道:枢纽连接建立即可取(通道随代际安装
        // 即存在,先到的 ConnectRequest 在通道排队等取件);离线/登出期间
        // 小步轮询等待。取件后恰逢代际更替的窄窗由轮任务的自订订阅与
        // 有界等待自愈(源端重试的来件走新代)。
        let mut req_rx = loop {
            if let Some(req_rx) = state.hub().take_request_rx() {
                break req_rx;
            }
            tokio::select! {
                _ = tokio::time::sleep(RECV_ROUND_PACE) => {}
                _ = wait_shutdown(&mut shutdown) => break 'recv,
                r = login_rx.changed() => {
                    if r.is_err() {
                        break 'recv;
                    }
                }
            }
        };
        // 按代际现读:身份(种子损坏属持久故障,小歇重试不热旋)与编排选项
        let home = state.home();
        let Ok(me) = load_identity(&home) else {
            tracing::warn!("常驻接收:加载本机身份失败");
            // 活通道必须归还再重试:直接 continue 会 drop 本代 rx,
            // take_request_rx 此后永远 None,定向来件面楔死到下次重连
            state.hub().restore_request_rx(req_rx);
            tokio::time::sleep(RECV_ROUND_PACE).await;
            continue;
        };
        let me = std::sync::Arc::new(me);
        let opts = state.recv_opts();

        // 派发循环:等来件 → 取许可证 → spawn 轮任务 → 立即回环等下一件
        loop {
            // 等第一条 ConnectRequest(无期限;关停/登出翻转可打断)
            let req = tokio::select! {
                r = wait_incoming_request(&mut req_rx) => match r {
                    Ok(v) => v,
                    Err(e) => {
                        // 代际更替(断连/重连)或防御性中断:回外层重取新代
                        tracing::warn!(error = format!("{e:#}"), "常驻接收:来件请求通道中断,重取");
                        break;
                    }
                },
                _ = wait_shutdown(&mut shutdown) => break 'recv,
                r = login_rx.changed() => {
                    if r.is_err() {
                        break 'recv;
                    }
                    // 复查真登出才弃代(T5 竞速修复 2026-11-15):login
                    // watch 是恒通知(重复 true 亦唤醒,state.rs 注释明载
                    // 「伪唤醒无害」——前提是消费方复查);此处旧实现不
                    // 复查即 break,会把**已取的活 rx** drop 掉——同代际
                    // take_request_rx 永远 None,定向来件面楔死到下次
                    // 信令重连(run 43713106475 windows:重启后「定向通道
                    // 已弃」连环 2 分钟,send 120s 悬挂即此形态)。
                    if state.logged_in() {
                        continue; // 伪唤醒:守着本代通道继续等来件
                    }
                    break; // 真登出:弃当前代,外层按登录态重进
                }
            };
            // 取轮许可证:满载时派发器在此等待(后续来件继续在请求通道
            // 缓冲排队,FIFO);关停/登录翻转仍可打断——已取出的来件弃置,
            // 与旧语义一致(登录翻转同样弃置在途轮,发送端重试自愈)。
            // 许可证随任务搬入,任务结束即释放(失败轮同,见 pacing 裁撤
            // 注记——不占许可证小歇)。
            let permit = tokio::select! {
                r = rounds.clone().acquire_owned() => match r {
                    Ok(p) => p,
                    Err(_) => break 'recv, // 防御:信号量随本循环常驻,正常不可达
                },
                _ = wait_shutdown(&mut shutdown) => break 'recv,
                r = login_rx.changed() => {
                    if r.is_err() {
                        break 'recv;
                    }
                    break;
                }
            };
            live.retain(|h| !h.is_finished());
            live.push(tokio::spawn(recv_round_task(
                state.clone(),
                permit,
                req,
                me.clone(),
                opts,
                login_rx.clone(),
            )));
        }
    }
    // 收尾:中止在途轮任务(abort 在下一 await 点生效,对齐旧 abort 兜底;
    // 已完成句柄无操作)
    for h in live {
        h.abort();
    }
}

/// 单轮接收任务(V3-6 spec §3 并发化):原串行轮循环的一整轮**原样搬移**
/// ——自订广播/中继订阅、定向路由/inbox_dest 构造、作业面装配与 Task 4
/// 幂等重绑、暖臂/打洞臂传输、轮终局收口、完成通知与「接收完成」终局行。
/// 恰处理一件来件;`_permit` 持有至任务尾(全局信号量限在途轮数)。红线
/// 不变:XferSlots 单设备单槽语义(同设备并发第二暖来件 register 失败 →
/// 落打洞臂,镜像发送端 try_xfer_lock)、两臂编排与 Stage B 收口段、
/// inbox 路由序(vpath 族——根与子路径——先于 absolute_form)、终局收口
/// 分支、通知面
/// ——与旧循环逐行等价;差异仅在轮失败/弃置的收尾(旧:小歇后取下一件;
/// 新:任务结束释放许可证,见派发器的 pacing 裁撤注记)。自订订阅纪律:
/// 本任务在回任何信令(Accept/Candidates)之前先订阅广播——「先订阅后
/// 回信」与旧代际级订阅同时机(ConnectRequest 本就走请求通道,不因晚订
/// 阅丢帧;发送端 Candidates 在收到本端 Accept 之后才会发出)。
///
/// **并发新面注记(记档不改)**:轮间不再全序——同 (job_id, from) 的轮经
/// [`Jobs::recv_round_lock`] 串行(重试轮不与在途轮抢 intake),但**跨作业/
/// 跨设备**同时向同一落盘目录发**同名文件**仍可并发:intake 的 .part/记录
/// 按 rel 共键(不含会话/来源),并发写同一 .part 会交错 → finalize 哈希门
/// 拦下(轮 failed,发送端重试即恢复,不产静默坏件);spec §3 并发化为有意
/// 接受,跨轮文件级互斥属 intake 层票池,不在此加锁。
async fn recv_round_task(
    state: std::sync::Arc<crate::state::DaemonState>,
    _permit: tokio::sync::OwnedSemaphorePermit,
    req: IncomingRequest,
    me: std::sync::Arc<DeviceIdentity>,
    opts: RecvOpts,
    mut login_rx: tokio::sync::watch::Receiver<bool>,
) {
    // 轮首自订广播订阅(等对端 Candidates 用;派发器不再持代际广播订阅)。
    // 离线 None = 代际更替的窄窗,弃轮等重试(发送端重试的来件走新代)。
    let Some(mut rx) = state.hub().subscribe() else {
        tracing::warn!("常驻接收:信令代际更替(轮首订阅),弃轮等重试");
        return;
    };
    let IncomingRequest {
        from: from_device,
        session_id,
        target_dir,
        job_id,
        display_name,
        policy,
        warm_reuse,
        rendezvous,
        total_bytes,
    } = req;
    // 发送方公钥:枢纽缓存(开箱时已经服务器目录解析 + TOFU 固定,
    // 常态必命中;未命中属防御分支,弃轮等重试)
    let Some(peer_pk) = state.hub().peer_pk(&from_device) else {
        tracing::warn!("常驻接收:来件方 {from_device} 不在公钥缓存,弃轮");
        return; // 弃轮即任务收尾(pacing 裁撤,见派发器注记)
    };
    // 中继事件订阅(T5 轮首纪律:先订阅后回信——发起方的分配推送
    // 不早于本侧 Accept,订阅在其前即无丢帧面;兜底响应路径消费)。
    // 代际恰在来件后更替的窄窗(请求通道属旧代而新代未装)→ 弃轮:
    // 源端重试的来件走新代自愈。
    let Some(mut relay_rx) = state.hub().relay_events() else {
        tracing::warn!("常驻接收:信令代际更替,弃轮等重试");
        return; // 任务收尾(pacing 裁撤,见派发器注记)
    };
    // 定向落盘(M3c Task 5):target_dir 非空且为绝对形态(fs
    // normalize 口径)→ 本轮 out_dir = 它;非空但非法 → warn + 回退
    // 默认收件目录(互通:坏 dir 不拒收来件,只回退,不半途放大为
    // 传输失败);空 = legacy 默认目录。默认目录每轮现读,set_recv_dir
    // 的「下一来件生效」语义在回退路径上保持一致。
    //
    // 收件箱哨兵(P4a):target_dir == INBOX_SENTINEL(发送端
    // download/upload 直指收件箱)**或 == INBOX_VPATH**(`/收件箱`——
    // 对端把本机收件箱当**浏览树节点**直发的 vpath 形态;V3-5 Stage B
    // 实机场发现:桌面 UI 拖入手机收件箱节点时 dir 走的是浏览路径而非
    // 哨兵,`/收件箱` 在 unix 过 absolute_form 后被当字面路径落盘 →
    // `/收件箱/.mtdss: Read-only file system`,每轮秒败 + 发送端暖臂
    // 驱逐风暴。根 vpath 与哨兵同义路由)→ 本轮目的地走 InboxDestIo。
    //
    // **子目录 vpath**(V3-6 Task 20,spec §6-3):`/收件箱/子…` 同臂
    // 路由——严格归一子路径(inbox_subpath_route:无空段/无 `..`/`.`、
    // 无首尾斜杠/NUL)成为本轮 **rel 前缀**,暂存/发布树落点
    // `前缀/rel`(见 InboxDestIo::staged_rel 单缝);非法子路径与桌面
    // 无发布面见 inbox_vpath_unrouted 回退臂(下方 effective_dir 链)。
    //
    // 路由资格(v2-P5 T5b,Ruling J「引擎侧哨兵统一」):仅在
    // **收件箱发布面在场**(inbox_publish:android/iOS 形态或测试
    // 注入)时成立——unix 桌面(Linux/macOS)无 App 应答,走暂存/
    // 发布只会查询超时「保存失败」;vpath 族(根/子路径)未路由时按
    // 非法回退默认收件目录(与 Windows 桌面既有口径同语义),数据
    // 直达 recv_dir。fdpass
    // 通道仍是 unix 门(fdpass 查询/发布通道的存在性),Windows
    // 桌面保持既有回退口径(桌面代码路径逐字节不变)。out_dir 此
    // 时仅为展示/通知面占位(「向 inbox 写入 N 个文件」),真实落盘
    // 在私有暂存区,发布后进 MediaStore(iOS=Documents,App move)。
    #[cfg(unix)]
    let inbox_sub = crate::inbox_dest::inbox_subpath_route(&target_dir);
    #[cfg(unix)]
    let inbox_prefix: Option<String> =
        if target_dir == INBOX_SENTINEL || target_dir == crate::roots::INBOX_VPATH {
            Some(String::new())
        } else {
            match &inbox_sub {
                crate::inbox_dest::InboxSubpath::Prefix(p) => Some(p.clone()),
                crate::inbox_dest::InboxSubpath::NotSubpath
                | crate::inbox_dest::InboxSubpath::Invalid => None,
            }
        };
    #[cfg(unix)]
    let inbox_dest: Option<std::sync::Arc<dyn DestIo>> = inbox_prefix
        .filter(|_| state.inbox_publish())
        .map(|p| {
            std::sync::Arc::new(crate::inbox_dest::InboxDestIo::new(
                // FsDestIo(state.inbox_staging()) 薄包装:私有暂存区真实
                // 路径——默认 {home}/inbox-staging,iOS 注入 {home}/.mtdss
                // (T8,spec §5.2),写/续传/终件/对账全部复用桌面同款
                // 语义;final_state 覆写为「记录门 done+published →
                // 0x04」+ 前缀作用域守卫,绝不 stat 暂存路径。
                state.inbox_staging(),
                state.jobs().dest_queries().clone(),
                p,
            )) as std::sync::Arc<dyn DestIo>
        });
    #[cfg(not(unix))]
    let inbox_dest: Option<std::sync::Arc<dyn DestIo>> = None;
    // 收件箱 vpath 族未路由(Task 20):vpath 形态(根/子路径)但不进
    // 收件箱轮——桌面无发布面,或子路径非法。一律「非法回退」默认收件
    // 目录(effective_dir 链回退臂),**绝不作字面路径落盘**:vpath 带
    // 前导 '/',unix 恒过 absolute_form,字面臂正是实机场 EROFS 秒败的
    // 形状。cfg(unix):Windows 无该路由,vpath 走既有字面/非法臂(平台
    // 形态关拒 `/…`),桌面行为逐字节不变。
    #[cfg(unix)]
    let inbox_vpath_unrouted = inbox_dest.is_none()
        && (target_dir == crate::roots::INBOX_VPATH
            || !matches!(inbox_sub, crate::inbox_dest::InboxSubpath::NotSubpath));
    // 回退臂词面(平台中立携带:Windows 无 inbox_sub 绑定;unix 按非法
    // 子路径/无发布面分词,均「非法回退」同语义)。
    #[cfg(unix)]
    let inbox_unrouted_reason: Option<&'static str> = if inbox_vpath_unrouted {
        Some(match inbox_sub {
            crate::inbox_dest::InboxSubpath::Invalid => {
                "收件箱子路径 vpath 非法,回退默认收件目录"
            }
            _ => "收件箱 vpath 到达无发布面收端(桌面形态),回退默认收件目录",
        })
    } else {
        None
    };
    #[cfg(not(unix))]
    let inbox_unrouted_reason: Option<&'static str> = None;
    let default_dir = state.recv_dir();
    let effective_dir = if target_dir.is_empty() {
        default_dir
    } else if inbox_dest.is_some() {
        // 收件箱路由判定先于 absolute_form(INBOX_VPATH 带前导 `/`,
        // 在 unix 恒过 absolute_form——若不前置,字面路径臂会把它
        // 截走,正是实机场 EROFS 秒败的形状)。
        PathBuf::from(INBOX_SENTINEL)
    } else if let Some(reason) = inbox_unrouted_reason {
        // 收件箱 vpath 族回退(Task 20):坏 dir 不拒收,只回退,不放大
        // 为传输失败——与非法 dir 同语义。
        tracing::warn!(target_dir = %target_dir, from = %from_device, "{}", reason);
        default_dir
    } else if absolute_form(&target_dir) {
        // 照片图库虚拟路径(R7 Ruling P):只读来源,来件不得写入
        // ——回退默认收件目录(与非法 dir 同语义:坏 dir 不拒收,
        // 只回退;不放大为传输失败)。photo_serve 关(桌面/Android)
        // 不进此臂,既有行为逐字节不变。
        if state.photo().is_some() && crate::photo::photo_vpath(&target_dir).is_some() {
            tracing::warn!(
                target_dir = %target_dir,
                from = %from_device,
                "定向 target_dir 指向照片图库(只读来源),回退默认收件目录"
            );
            default_dir
        } else {
            PathBuf::from(&target_dir)
        }
    } else {
        tracing::warn!(
            target_dir = %target_dir,
            from = %from_device,
            "定向 target_dir 非法,回退默认收件目录"
        );
        default_dir
    };
    // 同作业轮串行(V3-6):以 (job_id, from) 双键跨整轮持锁——重试轮与
    // 在途轮对同一张卡排队(旧串行循环天然具备的互斥;同卡两轮并发会互
    // 抢 intake 的 .part/记录,reinitiate e2e 实测 rename 竞速三轮全败)。
    // 绑定/重绑段一并入锁:建卡与重绑对同一张卡的收敛不竞速。等锁不设
    // 登录/关停沿:孪生轮必有界(QUIC 传输/空闲超时),关停由派发器
    // abort 收口;等锁期间持有许可证(全局并发位让位于同卡互斥,与旧
    // 串行的阻塞面同向且更窄——仅同键来件受影响,跨作业轮照常派发)。
    let _same_job = state
        .jobs()
        .recv_round_lock(&job_id, &from_device)
        .lock_owned()
        .await;
    // 来件作业面(Task 7;首绑口径 v2-P3 T6 拆分):非空 job_id 且
    // 命中 download 作业 → 绑定路由(操作端预注册的下载卡);未
    // 命中(incoming 卡撞号/对端 id 撞本地普通作业等异常)先按
    // (job_id, from) 双键查在途匿名卡幂等重绑(spec §7-3,V3-5 §E
    // 「重试轮重复来件卡」——重试轮复用原卡不叠卡),查空才降级
    // 匿名卡并 warn;空 job_id(legacy 来件/无任务对端)建匿名
    // incoming 卡——每笔传输都有可见卡片。首绑只认 download
    // (bind_connect):upload 传输的 job_id 是发送端自身裸数字 id,
    // 与匿名卡撞号时按 Miss 走重绑/新卡,重试轮不再被旧匿名卡拒收。
    // 绑定尝试消耗先造的句柄(未命中即弃);下载路径的二次绑定
    // 后写者胜(同轮重绑等价)。终态命中(取消后仍在途的来件,
    // 终审修复)→ 弃轮:不握手不落盘也**不降级匿名卡**——降级会
    // 让已取消下载的数据照常落地;该轮取消 watch 已在 bind 内驱动,
    // 源端等不到 Accept 自行失败(取消哨已 best-effort 通知其止步)。
    let mut bound_download = false;
    let mut eff_job_id = job_id.clone();
    if !job_id.is_empty() {
        let (handle, _) = build_round_handle(&state, &job_id);
        match state.jobs().bind_connect(&job_id, handle) {
            crate::jobs::BindOutcome::Bound => bound_download = true,
            crate::jobs::BindOutcome::RefusedTerminal => {
                tracing::warn!(
                    job_id = %job_id,
                    from = %from_device,
                    "来件命中已终态作业(取消后在途),弃轮不落地"
                );
                return; // 任务收尾(pacing 裁撤,见派发器注记)
            }
            crate::jobs::BindOutcome::Miss => {}
        }
    }
    if !bound_download {
        // 重试轮幂等重绑(spec §7-3):先查 (job_id, from) 双键的
        // 在途匿名卡——命中即复用该卡(eff_job_id = 原卡,轮经下方
        // bind_incoming 重绑回原卡,不再每轮叠新卡;首笔卡名与已累
        // 计进度保持);未命中/终态/legacy(空 job_id)才建新卡,
        // 非空 job_id 记入 src_job 供后续重试轮查。
        let rebind = if job_id.is_empty() {
            None
        } else {
            state.jobs().find_live_incoming(&job_id, &from_device)
        };
        eff_job_id = match rebind {
            Some(id) => {
                tracing::debug!(
                    job = %id,
                    src_job = %job_id,
                    from = %from_device,
                    "来件重试轮命中在途匿名卡,幂等重绑"
                );
                id
            }
            None => {
                if !job_id.is_empty() {
                    tracing::warn!(
                        job_id = %job_id,
                        from = %from_device,
                        "来件 job_id 未命中下载作业,按匿名来件处理"
                    );
                }
                state.jobs().register_incoming(
                    &state,
                    &from_device,
                    &effective_dir,
                    &display_name,
                    &job_id,
                )
            }
        };
    }
    // 收件箱轮旗标(inbox_dest 随 ctx 搬移,轮终局的发布接管判定
    // 用副本):真值 = 哨兵轮(私有暂存 + 发布层,P4a)。
    let inbox_round = inbox_dest.is_some();
    let (handle, mut round_ctl) = build_round_handle(&state, &eff_job_id);
    let round_progress = handle.progress.clone();
    // 绑定即种子暂停态(终审修复):eff 卡刚注册/刚命中,常态 Bound;
    // 微窗竞速(两次绑定之间被取消)下 RefusedTerminal 的取消 watch
    // 已驱动本轮 round_ctl——轮在传输 select 处死,数据不落地。
    state.jobs().bind_incoming(&eff_job_id, handle);
    // R6g:源端 ConnectRequest 携的清单合计 → 接收卡进度分母托底(清单
    // 到达前 bar 即有真实比例;0 = 旧发送端,不托——清单后自然填)。
    if total_bytes > 0 {
        state.jobs().seed_total_floor(&eff_job_id, total_bytes);
    }
    let ctx = RecvRound {
        out_dir: &effective_dir,
        // Arc 身份按代际共享(V3-6):借 Arc 内值(auto-deref),轮内用法
        // 与旧按值一致
        me: &me,
        punch: opts.punch,
        dest: inbox_dest,
        fault: None, // 常驻循环无注错面(生产恒为干净路径)
        force_relay: opts.fault_force_relay,
        // 信令策略 → 引擎策略(信令层已归一;空表与空 ctl 零行为差)
        policy: policy.map(|p| p.to_engine()).unwrap_or_default(),
        round_pause: Some(round_ctl.pause.clone()),
        round_progress: Some(round_progress),
    };
    // 中继轮登记守卫槽(T9,spec §4.4 语义③):中继路径落地即登记,守
    // 卫活到任务尾——轮终局(成功/失败/取消收口/登录翻转 return)Drop 按
    // 连接认领清账,panic 展开同样先 drop。登记判据面(探洞豁免/回切轮
    // 换)在 warm.rs 消费。
    let mut _relay_guard: Option<RelayRoundGuard> = None;
    // 传输轮(V3-5 Stage B T4 重构:暖臂优先,两臂统一产出
    // Result<RoundLanded>,收口段单份共用——重构红线,打洞臂现状
    // 路径逐行不动)。暖臂:资格三闸过 → 回 warm_ok:true,在槽上等
    // mux serve 移交的 TAG_TRANSFER 控制流(recv_warm_on_ctl 在暖
    // 连接收口);暖前置不成立(未请求/池无活 mux 直连/槽占用)→
    // 落既有握手全套(Accept/候选交换/互拨,recv_handshake 自回
    // warm_ok:false)。暖臂等待失败(warm_ok:true 已回后的超时/
    // 取消/登录翻转)与握手等待失败同走 Err 收口(匿名卡 failed /
    // 下载绑定保持 running,Review Focus 3)。轮内 select 取消边沿
    // 两臂同在:transfer.cancel → 轮取消 watch → 弃连接,发送端
    // 断链失败。
    let round: Result<RoundLanded, anyhow::Error> = {
        let warm = warm_xfer_round(
            &state,
            &ctx,
            warm_reuse,
            &from_device,
            &session_id,
            &peer_pk,
            &mut round_ctl,
            &mut login_rx,
        )
        .await;
        match warm {
            Ok(Some(landed)) => Ok(landed),
            Ok(None) => {
                // 打洞握手入口计数(V3-5 Stage B T5,同 send_round
                // 打洞尾段入口口径):暖臂命中不经此
                state.note_xfer_dial();
                match recv_handshake(
                    &ctx,
                    state.hub(),
                    &from_device,
                    session_id,
                    &peer_pk,
                    // 会话定界 nonce(V3-7 票②):来件 ConnectRequest 携
                    // 来的本握手标签,兜底等推据此过滤(空 = 旧发送端)
                    &rendezvous,
                    &mut rx,
                    &mut relay_rx,
                    // armed 记忆消费(V3-6 Task 6):记忆面随 state 下传
                    // (轮任务持 state Arc,响应方 armed 跳互拨直等推)
                    Some(state.punch_memory()),
                )
                .await
                {
                Ok((conn, relay_path)) => {
                    // 中继路径 → 作业标记恰一次(卡片/事件面 relay=true)
                    if let Some(rp) = &relay_path {
                        tracing::debug!(job = %eff_job_id, sid = rp.sid, "来件轮走中继兜底");
                        state.jobs().mark_relay(&eff_job_id);
                        // 中继轮登记(T9,spec §4.4 语义③):来件轮落在中继
                        // 路径 → 守卫登记活跃中继轮(与发送轮同面;conn 移
                        // 交在即,守卫持克隆;会话号随登记——回切轮换除
                        // close 半连外还要显式释放会话);Drop = 按连接认领
                        // 清账
                        _relay_guard = Some(RelayRoundGuard::new(
                            state.punch_memory(),
                            &from_device,
                            conn.clone(),
                            rp.sid,
                        ));
                    }
                    // 死亡通告臂:中继路径等本会话 Dead{sid}(代际更替不误杀
                    // ——挂起等传输侧结算),命中按死因映射(quota/disabled
                    // 终局文案,idle/空 Network 既有失败路径);直连恒挂起
                    let relay_sid = relay_path.as_ref().map(|rp| rp.sid);
                    let dead_watch = async {
                        match relay_sid {
                            Some(sid) => fallback::wait_relay_dead(&mut relay_rx, sid).await,
                            None => std::future::pending::<String>().await,
                        }
                    };
                    Ok(tokio::select! {
                        r = recv_on_conn(&ctx, conn) => r,
                        _ = wait_round_cancel(&mut round_ctl.cancel_rx) => RoundLanded {
                            paths: Vec::new(),
                            error: Some(anyhow::anyhow!("来件已取消")),
                        },
                        reason = dead_watch => RoundLanded {
                            paths: Vec::new(),
                            error: Some(anyhow::anyhow!(
                                "{}",
                                fallback::relay_dead_err(&reason)
                            )),
                        },
                    })
                }
                Err(e) => Err(e),
                }
            },
            Err(e) => Err(e),
        }
    };
    match round {
        Ok(landed) => {
            // 轮终局 → 作业收口(Task 7;Task 8 分流;P4a 发布层):
            // 失败仅匿名卡落 failed——下载绑定轮保持 running,源端
            // 驱动重试间进度经重绑续流;**下载绑定轮的 Ok 也不直接
            // 落 done**——混合后果(重发编排源端 partial 预检
            // missing)的终因只在源端作业态里,先落 done 会被终态
            // 粘滞吞掉 failed 映射,改记轮落定事实、由 download 驱动
            // 按源端态合流收口;匿名卡无驱动,Ok 照旧直接 done。
            // **收件箱轮(P4a,spec §6.1)的 Ok 增发布接管**:轮的
            // 完成语义止于「网络面收妥」(全部落暂存、finalize 过
            // 哈希)——发布协调器作为独立层在轮之后驱动任务
            // publishing→(发布确认)→done / failed「保存失败」,
            // 匿名卡与下载绑定卡同经 begin_publish(内部按卡型分
            // 流终态归属);零落盘轮(全 Skip)退化旧收口。
            let publish_round = inbox_round && !landed.paths.is_empty();
            match &landed.error {
                Some(e) if bound_download => {
                    tracing::warn!(
                        job = %eff_job_id,
                        error = format!("{e:#}"),
                        "下载绑定轮失败:保持 running,等源端重试或 job_query 探测失败"
                    );
                }
                Some(e) => {
                    state.jobs().finish_incoming(&eff_job_id, "failed", Some(format!("{e:#}")));
                }
                None if publish_round => {
                    state.jobs().begin_publish(&state, &eff_job_id, &landed.paths).await;
                }
                None if bound_download => {
                    state.jobs().round_complete(&eff_job_id);
                }
                None => {
                    state.jobs().finish_incoming(&eff_job_id, "done", None);
                }
            }
            // 接收完成通知(M3c Task 5):本轮落盘 ≥1 个文件 → 系统
            // 通知 + event.notify(UI 消费同一文案)。错误轮的已落盘
            // 事实同样通知(paths 是磁盘事实);0 落盘(全 skip/空轮)
            // 不通知——「写入 0 个文件」是噪音。
            // (Minor⑤ 注记,§15.3 起:landed.paths **含目录行路径**
            // ——目录行也进收件报告——故「写入 N 个文件」按落盘条目
            // 计,可大于发端 files_total(只数数据文件);计数口径差
            // 属展示面,记档不改。)
            if !landed.paths.is_empty() {
                let _peer = peer_display_name(&state, &from_device);
                let body = format!(
                    "{} — {} 个文件已保存",
                    ctx.out_dir.display(),
                    landed.paths.len()
                );
                let notify_title = "Synshu 传输成功";
                // 系统通知(android/ios 剔除,设计 §4.1 桌面专属模块
                // cfg 门,P5 iOS 收敛同款:notify-rust 走 DBus,mobile
                // 无总线);下方的 event.notify 帧照发,Kotlin/Swift
                // UI 消费同一文案
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                crate::notify::notify_one(notify_title, &body);
                let _ = state.events().send(mtdss_ipc::EventFrame {
                    method: EV_NOTIFY.into(),
                    params: serde_json::json!({
                        "title": notify_title,
                        "body": body,
                    }),
                });
            }
            if let Some(e) = landed.error {
                tracing::warn!(error = format!("{e:#}"), "常驻接收轮失败(传输阶段)");
                return; // 任务收尾(pacing 裁撤,见派发器注记)
            }
            // 干净轮:逐文件打「接收完成」终局行——nat-matrix/chaos 的
            // 落盘断言与日常排障共用该信号(SKIP 的文件不在 paths,
            // 不产生行);打完即任务收尾
            for p in &landed.paths {
                tracing::info!("接收完成: {}", p.display());
            }
        }
        Err(e) => {
            // 等待阶段失败:本轮弃置——匿名卡就地落 failed(等它的
            // 只有本轮;源端旧式重试会起新卡),下载绑定轮保持
            // running(源端驱动重试 + job_query 探测收口,见轮终局注)。
            if !bound_download {
                state.jobs().finish_incoming(&eff_job_id, "failed", Some(format!("{e:#}")));
            }
            tracing::warn!(error = format!("{e:#}"), "常驻接收轮失败(等待阶段)");
        }
    }
}

/// 通知文案里的对端名:设备目录快照查 name(登录名),缺失/为空回退
/// device_id(best-effort:快照滞后或字段缺失不阻断通知)。解析单源 =
/// [`DaemonState::peer_device_name`](jobs 来件卡空名回退同源,V3-6 §6-6)。
fn peer_display_name(state: &crate::state::DaemonState, device_id: &str) -> String {
    state
        .peer_device_name(device_id)
        .unwrap_or_else(|| device_id.to_string())
}

// ---------- register / devices ----------

/// 登记本设备：请求验证码(dev 门回显码打 stderr,产线 `{}` 无回显=码走
/// 邮件,spec §3.6「有则填」)→ 终端输入 → verify → 写 session.json。身份
/// 种子由 load_identity 首次自动生成(落在 `home`)。`ca` 是服务端 TLS CA
/// 证书（自签 https/wss 场景），None 用默认根；与会话一起持久化到 session.json。
/// verify 响应按 V3-1 status 判别形态解析(旧服务器缺字段按 ok 容错):
/// 直入落盘;审批/踢选/拒绝/过期非本交互面的中间态,报错指引用户改走
/// 桌面端/新版 CLI 登录面(其轮询收口走 IPC op,Task 11)。
pub async fn register(
    home: &Path,
    server: &str,
    email: &str,
    name: String,
    ca: Option<&Path>,
) -> Result<()> {
    let id = load_identity(home)?;
    let client = http_client(ca)?;

    let code: serde_json::Value = client
        .post(format!("{server}/auth/request-code"))
        .json(&serde_json::json!({ "email": email }))
        .send()
        .await?
        .error_for_status()
        .context("request-code")?
        .json()
        .await?;
    match code["code"].as_str() {
        Some(dev_code) => eprintln!("dev-mode code for {email}: {dev_code}"),
        None => eprintln!("验证码已发送至 {email},请查收邮件(10 分钟内有效)"),
    }

    print!("enter code: ");
    use std::io::Write as _;
    std::io::stdout().flush().ok();
    let mut input = String::new();
    std::io::stdin()
        .read_line(&mut input)
        .context("read code from stdin")?;

    let v: serde_json::Value = client
        .post(format!("{server}/auth/verify"))
        .json(&serde_json::json!({
            "email": email,
            "code": input.trim(),
            "pubkey": hex::encode(id.public_key().as_bytes()),
            "name": name,
            "platform": std::env::consts::OS,
        }))
        .send()
        .await?
        .error_for_status()
        .context("verify (bad code?)")?
        .json()
        .await?;
    let ok = match crate::account::parse_login_step(&v, "") {
        Ok(crate::account::LoginStep::Ok(ok)) => ok,
        Ok(crate::account::LoginStep::Approval { expires_at, .. }) => anyhow::bail!(
            "需受信终端审批({expires_at} 前有效);请改用桌面端或新版 CLI 登录面完成审批"
        ),
        Ok(crate::account::LoginStep::Limit { .. }) => {
            anyhow::bail!("终端数已达上限;请在已登录设备移除一台后重试")
        }
        Ok(other) => anyhow::bail!("登录未完成({other:?});请重新登录"),
        Err(e) => return Err(e.context("verify (bad code?)")),
    };
    let s = Session {
        server: server.to_string(),
        jwt: ok.jwt,
        refresh: ok.refresh,
        device_id: ok.device_id,
        ca: ca.map(|p| p.to_path_buf()),
    };
    s.save(home)?;
    println!("registered device {} ({})", s.device_id, name);
    Ok(())
}

/// 列出账号设备（device_id / name / platform / online）。会话由调用方加载
/// （CLI 入口负责 `--ca` 覆盖后再传入）。401 自愈同 daemon 内部各调用面:
/// 轮换后落盘 `home`(CLI 无 state,直接 save session.json,语义与
/// `state.update_session` 的落盘段一致)。
pub async fn devices_cmd(s: &Session, home: &Path) -> Result<()> {
    for d in crate::account::fetch_devices_with_refresh(s, |rotated| rotated.save(home)).await? {
        println!(
            "{}\t{}\t{}\tonline={}",
            d["device_id"].as_str().unwrap_or("?"),
            d["name"].as_str().unwrap_or("?"),
            d["platform"].as_str().unwrap_or("?"),
            d["online"].as_bool().unwrap_or(false)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 平台无关绝对形态(公网跨平台冒烟发现的校验面修复:远端目录的
    /// 预检必须同时接受两种平台形态——Windows↔Linux 互通)。断言在
    /// 双平台完全一致(纯字符串判定,不碰本机 FS)。
    #[test]
    fn remote_absolute_form_accepts_both_platforms() {
        // Windows 形
        assert!(remote_absolute_form(r"G:\cc-work\test\"));
        assert!(remote_absolute_form("C:"));
        assert!(remote_absolute_form("C:/forward/slash"));
        // Unix 形
        assert!(remote_absolute_form("/home/kk/Downloads"));
        assert!(remote_absolute_form("/"));
        // 拒:盘符相对形态 / 纯相对 / 空 / NUL
        assert!(!remote_absolute_form("C:foo"));
        assert!(!remote_absolute_form("foo/bar"));
        assert!(!remote_absolute_form("foo\\bar"));
        assert!(!remote_absolute_form(""));
        assert!(!remote_absolute_form("G:\\x\u{0}y"));
        // 反向确认:本机严格口径与本机平台绑定(download 落盘/local_copy 用)
        #[cfg(windows)]
        {
            assert!(absolute_form("D:\\dir"));
            assert!(!absolute_form("/home/x")); // Windows 本机不认 Unix 形
        }
        #[cfg(unix)]
        {
            assert!(absolute_form("/home/x"));
            assert!(!absolute_form("G:\\dir")); // Unix 本机不认 Windows 形
        }
    }

    #[test]
    fn ws_url_prefix_rewrite() {
        assert_eq!(ws_url("http://127.0.0.1:8787"), "ws://127.0.0.1:8787/ws");
        assert_eq!(
            ws_url("https://signal.example.com"),
            "wss://signal.example.com/ws"
        );
        assert_eq!(ws_url("http://h/api/"), "ws://h/api/ws"); // 尾部斜杠收敛
        assert_eq!(ws_url("ws://127.0.0.1:1"), "ws://127.0.0.1:1/ws");
        assert_eq!(ws_url("wss://s"), "wss://s/ws");
        assert_eq!(ws_url("127.0.0.1:8787"), "ws://127.0.0.1:8787/ws");
        // 子串不改写：只有前缀位置才发生替换
        assert_eq!(
            ws_url("http://http-trap.example"),
            "ws://http-trap.example/ws"
        );
    }

    #[test]
    fn absolute_form_mirrors_fs_normalize() {
        // 与 core fs::normalize 的绝对形态口径逐条同镜像(Task 1:盘符相对
        // `C:foo` 拒收);信令 target_dir 的接收侧判定按它回退默认目录
        #[cfg(windows)]
        {
            assert!(absolute_form(r"C:\foo"));
            assert!(absolute_form("C:/foo")); // 第三字符接受正斜杠
            assert!(absolute_form(r"C:\")); // 裸盘符(2 字符)合法
            assert!(!absolute_form("C:foo"), "盘符相对形态必须拒收");
            assert!(!absolute_form(r"\foo")); // 无盘符
            assert!(!absolute_form("foo"));
            assert!(!absolute_form(""));
        }
        #[cfg(unix)]
        {
            assert!(absolute_form("/foo"));
            assert!(!absolute_form("C:foo"));
            assert!(!absolute_form("foo"));
            assert!(!absolute_form(""));
        }
    }

    // multi_thread:binding_query 用 std 阻塞 recv 占死当前线程,
    // current_thread 运行时下 spawn 的监听任务永远得不到轮询(与
    // core/tests/stun_client.rs 同款约束)。
    #[tokio::test(flavor = "multi_thread")]
    async fn single_stun_addr_uses_alt_primary() {
        // 回环真 STUN 单端口;单条通告下 gather 必须成功(stun 路径不降级为 local-only)
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let pa = s.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = stun::run_listener(s, 100, 100).await;
        });
        let me = mtdss_core::identity::DeviceIdentity::generate();
        let (ep, addrs, _, stun_ok) = setup_punch_endpoint(
            &me,
            "peer",
            &me.public_key(),
            &[pa.to_string()],
            ep::TransportTuning::default(),
        )
        .await
        .unwrap();
        assert!(!addrs.is_empty());
        // 降级路径 local-only 也非空,无法区分;stun_ok 才钉死"真实 gather 成功"
        assert!(stun_ok);
        drop(ep);
    }

    #[test]
    fn only_network_errors_are_retryable() {
        // 终局错误不空耗重试轮次:仅 Network 值得重连
        assert!(retryable(&transfer::SendError::Network("x".into())));
        assert!(!retryable(&transfer::SendError::Rejected {
            reason: "disk".into()
        }));
        assert!(!retryable(&transfer::SendError::Protocol {
            reason: "rounds".into()
        }));
    }

    #[test]
    fn punch_err_always_names_nat_type() {
        // spec §7:文案恒含本侧 NAT 类型(矩阵与人工排障依赖该稳定标签)
        let sym = punch_err(anyhow::anyhow!("boom"), true, 2);
        assert!(format!("{sym:#}").contains("local NAT appears symmetric"));
        let nonsym = punch_err(anyhow::anyhow!("boom"), false, 2);
        assert!(format!("{nonsym:#}").contains("non-symmetric"));
    }

    /// 并发接收轮旋钮(V3-6 spec §3):缺省钉死默认;合法值透传;非法
    /// (非数字/空串)与 0(零许可证 = 接收全堵死)warn 保持默认。
    /// 与 relaymem::punch_mem_ttl_from 同款 `_from` 注入缝房风。
    #[test]
    fn recv_round_concurrency_knob_guards() {
        let env = |v: &'static str| move |k: &str| (k == "MTDSS_RECV_CONCURRENCY").then(|| v.to_string());
        assert_eq!(recv_round_concurrency_from(|_| None), RECV_ROUND_CONCURRENCY, "缺省 = 钉死默认");
        assert_eq!(recv_round_concurrency_from(env("7")), 7, "合法值透传");
        assert_eq!(
            recv_round_concurrency_from(env("1")),
            1,
            "1 合法(串行语义的可调复现)"
        );
        assert_eq!(recv_round_concurrency_from(env("0")), RECV_ROUND_CONCURRENCY, "0 会死锁,按非法保持默认");
        assert_eq!(recv_round_concurrency_from(env("abc")), RECV_ROUND_CONCURRENCY, "非数字保持默认");
        assert_eq!(recv_round_concurrency_from(env("")), RECV_ROUND_CONCURRENCY, "空串保持默认");
    }

    #[test]
    fn apply_test_env_sets_all_five_knobs() {
        let mut m: HashMap<&str, String> = HashMap::new();
        m.insert("MTDSS_TEST_IDLE_TIMEOUT_MS", "1234".into());
        m.insert("MTDSS_TEST_KEEPALIVE_MS", "0".into());
        m.insert("MTDSS_TEST_MAX_RECONNECTS", "2".into());
        m.insert("MTDSS_TEST_BACKOFF_MS", "50".into());
        m.insert("MTDSS_TEST_RECV_WINDOW_MS", "77".into());
        m.insert("MTDSS_TEST_DISABLE_WARM_XFER", "1".into());
        let get = |k: &str| m.get(k).cloned();
        let mut so = SendOpts::default();
        let mut ro = RecvOpts::default();
        apply_test_env(&mut so, &mut ro, get);
        // 五旋钮逐一断言;KEEPALIVE_MS=0 → keep-alive 关闭(静默超时测试)
        for t in [&so.punch.tuning, &ro.punch.tuning] {
            assert_eq!(t.max_idle_timeout, Duration::from_millis(1234));
            assert_eq!(t.keep_alive_interval, None);
        }
        assert_eq!(so.retry.max_reconnects, 2);
        // MAX_RECONNECTS 只写发送侧:接收侧重连窗口驱动,不读该字段
        assert_eq!(ro.retry.max_reconnects, RecvOpts::default().retry.max_reconnects);
        assert_eq!(so.retry.backoff_base, Duration::from_millis(50));
        assert_eq!(ro.retry.recv_window, Duration::from_millis(77));
        // DISABLE_WARM_XFER 只写发送侧(接收端暖资格由对端请求位决定)
        assert!(so.fault_disable_warm_xfer, "「1」= 暖复用禁用(发送端暖臂回退)");
        assert!(!ro.fault_force_relay);
    }

    #[test]
    fn apply_test_env_ignores_garbage() {
        // 非法值(非数字/空串/超界)逐项 warn 后保持默认,绝不 panic
        let mut m: HashMap<&str, String> = HashMap::new();
        m.insert("MTDSS_TEST_IDLE_TIMEOUT_MS", "abc".into());
        m.insert("MTDSS_TEST_KEEPALIVE_MS", "".into());
        m.insert("MTDSS_TEST_MAX_RECONNECTS", "4294967296".into()); // 超 u32
        m.insert("MTDSS_TEST_BACKOFF_MS", "1.5".into());
        m.insert("MTDSS_TEST_RECV_WINDOW_MS", "0x10".into());
        m.insert("MTDSS_TEST_DISABLE_WARM_XFER", "yes".into()); // 非「1」
        let get = |k: &str| m.get(k).cloned();
        let mut so = SendOpts::default();
        let mut ro = RecvOpts::default();
        apply_test_env(&mut so, &mut ro, get);
        let (dso, dro) = (SendOpts::default(), RecvOpts::default());
        assert_eq!(
            so.punch.tuning.max_idle_timeout,
            dso.punch.tuning.max_idle_timeout
        );
        assert_eq!(
            so.punch.tuning.keep_alive_interval,
            dso.punch.tuning.keep_alive_interval
        );
        assert_eq!(
            ro.punch.tuning.max_idle_timeout,
            dro.punch.tuning.max_idle_timeout
        );
        assert_eq!(
            ro.punch.tuning.keep_alive_interval,
            dro.punch.tuning.keep_alive_interval
        );
        assert_eq!(so.retry.max_reconnects, dso.retry.max_reconnects);
        assert_eq!(so.retry.backoff_base, dso.retry.backoff_base);
        assert_eq!(ro.retry.max_reconnects, dro.retry.max_reconnects);
        assert_eq!(ro.retry.recv_window, dro.retry.recv_window);
        assert!(
            !so.fault_disable_warm_xfer,
            "非法值保持默认(暖复用开),绝不 panic"
        );
    }

    #[test]
    fn apply_test_env_idle_zero_keeps_default() {
        // IDLE=0 会被 quinn 当作"不限空闲"且触发 transport_config 的
        // debug_assert(Task 4):按非法值处理,保持默认——注入面永不触碰该断言
        let get = |k: &str| (k == "MTDSS_TEST_IDLE_TIMEOUT_MS").then(|| "0".to_string());
        let mut so = SendOpts::default();
        let mut ro = RecvOpts::default();
        apply_test_env(&mut so, &mut ro, get);
        assert_eq!(
            so.punch.tuning.max_idle_timeout,
            SendOpts::default().punch.tuning.max_idle_timeout
        );
        assert_eq!(
            ro.punch.tuning.max_idle_timeout,
            RecvOpts::default().punch.tuning.max_idle_timeout
        );
    }

    #[test]
    fn ctrl_tuning_from_env_maps_and_guards() {
        // 全缺 → None(DaemonOpts.ctrl_tuning 缺省语义 = 默认直连调优)
        assert!(ctrl_tuning_from_env(|_| None).is_none());
        // 双旋钮合法 → 覆写两字段,余字段保持直连默认
        let m: HashMap<&str, String> = [
            ("MTDSS_TEST_CTRL_KEEPALIVE_MS", "500"),
            ("MTDSS_TEST_CTRL_IDLE_MS", "9000"),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.to_string()))
        .collect();
        let t = ctrl_tuning_from_env(|k| m.get(k).cloned()).unwrap();
        assert_eq!(t.keep_alive_interval, Some(Duration::from_millis(500)));
        assert_eq!(t.max_idle_timeout, Duration::from_millis(9000));
        assert_eq!(t.max_mtu, 1452, "MTU 不在旋钮面,恒直连默认");
        // 0 与非法值:warn 后按未生效处理(仅此旋钮在场 → None = 保持默认)
        let m: HashMap<&str, String> = [("MTDSS_TEST_CTRL_KEEPALIVE_MS", "0")]
            .into_iter()
            .map(|(k, v)| (k, v.to_string()))
            .collect();
        assert!(ctrl_tuning_from_env(|k| m.get(k).cloned()).is_none());
        let m: HashMap<&str, String> = [("MTDSS_TEST_CTRL_IDLE_MS", "abc")]
            .into_iter()
            .map(|(k, v)| (k, v.to_string()))
            .collect();
        assert!(ctrl_tuning_from_env(|k| m.get(k).cloned()).is_none());
    }

    #[test]
    fn collect_items_paths_and_errors() {
        let base = tempfile::tempdir().unwrap();
        // dir/{a.txt, sub/b.bin}:目录递归展开,read_dir 按名排序("a.txt" < "sub")
        let dir = base.path().join("dir");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"a").unwrap();
        std::fs::write(dir.join("sub").join("b.bin"), b"b").unwrap();
        // 目录内保留段 .mtdss:嵌套 .mtdss 目录(dir/.mtdss/x.bin)与
        // .mtdss 文件(sub/.mtdss)都不进清单,其余条目保持不变
        std::fs::create_dir_all(dir.join(".mtdss")).unwrap();
        std::fs::write(dir.join(".mtdss").join("x.bin"), b"x").unwrap();
        std::fs::write(dir.join("sub").join(".mtdss"), b"f").unwrap();
        // 单文件 c.txt
        let c = base.path().join("c.txt");
        std::fs::write(&c, b"c").unwrap();

        let items = collect_items(&[dir.clone(), c.clone()]).unwrap();
        let rels: Vec<&str> = items.iter().map(|(_, r)| r.as_str()).collect();
        assert_eq!(
            rels,
            vec!["dir/a.txt", "dir/sub/b.bin", "c.txt"],
            "保输入序"
        );
        // 目录内绝对路径必须指向真实文件
        assert!(items.iter().all(|(p, _)| p.is_file()));
        // .mtdss 保留段(文件或目录)整段不入清单(顶层输入名 .mtdss 另由
        // collect_items 入口检查报 Err,见本测试末尾)
        assert!(
            !items
                .iter()
                .any(|(_, r)| r.split('/').any(|seg| seg == ".mtdss")),
            "no rel may carry a .mtdss segment: {items:?}"
        );

        // 不存在路径 → Err
        assert!(collect_items(&[base.path().join("nope")]).is_err());
        // 空目录是合法传输项(§15.3):单独成行(尾 '/'),不再 Err——
        // 正例断言见 collect_items_empty_dir_is_valid_item

        // 符号链接跳过:目录内 symlink 条目不进清单(Windows 无特权建链,仅 Unix 验证)
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&c, dir.join("link.txt")).unwrap();
            let items = collect_items(std::slice::from_ref(&dir)).unwrap();
            assert!(
                !items.iter().any(|(_, r)| r.contains("link.txt")),
                "symlink entries must be skipped: {items:?}"
            );
            // symlink 作为顶层输入:跳过(唯一输入被跳过 → 全空 Err)
            let link = base.path().join("top-link.txt");
            std::os::unix::fs::symlink(&c, &link).unwrap();
            assert!(collect_items(&[link]).is_err());
        }

        // 两输入产生相同 rel → Err:不同父目录下同名目录,内部各有 f.txt
        let p1 = base.path().join("p1");
        let p2 = base.path().join("p2");
        std::fs::create_dir_all(p1.join("same")).unwrap();
        std::fs::create_dir_all(p2.join("same")).unwrap();
        std::fs::write(p1.join("same").join("f.txt"), b"1").unwrap();
        std::fs::write(p2.join("same").join("f.txt"), b"2").unwrap();
        assert!(collect_items(&[p1.join("same"), p2.join("same")]).is_err());

        // 输入名 ".mtdss"(目录或文件)→ Err:接收方 intake 保留段
        let reserved = base.path().join(".mtdss");
        std::fs::create_dir_all(&reserved).unwrap();
        assert!(collect_items(std::slice::from_ref(&reserved)).is_err());
        std::fs::remove_dir(&reserved).unwrap();
        std::fs::write(&reserved, b"x").unwrap();
        assert!(collect_items(std::slice::from_ref(&reserved)).is_err());
    }

    /// 空目录是合法传输项(§15.3,返工波 4 X6):顶层空目录单独成行
    /// (尾 '/');嵌套在非空父下的空子目录同样成行;深层全空树按最深的
    /// 空目录成行(祖先由接收端 mkdir -p 免费补齐,不为祖先重复发行)。
    /// 只含被滤条目(symlink/.mtdss)的目录视同空目录——「空」按可传文件
    /// 数计。目录行的路径段指向真实目录(接收端 mkdir 的原料)。
    #[test]
    fn collect_items_empty_dir_is_valid_item() {
        let base = tempfile::tempdir().unwrap();
        // 顶层空目录
        let empty = base.path().join("空目录");
        std::fs::create_dir_all(&empty).unwrap();
        // 非空父(带文件)+ 嵌套空子目录
        let tree = base.path().join("树");
        std::fs::create_dir_all(tree.join("空巢")).unwrap();
        std::fs::write(tree.join("a.txt"), b"a").unwrap();
        // 深层全空树:深/b/c 全空 → 只发行最深空目录(rel = "c/",顶层
        // 输入粒度取 basename;祖先由接收端 mkdir -p 免费补齐)
        let deep = base.path().join("深").join("b").join("c");
        std::fs::create_dir_all(&deep).unwrap();
        // 只含被滤条目的目录(仅 symlink,Unix 验证):视同空目录
        #[cfg(unix)]
        let linky = {
            let d = base.path().join("仅链接");
            std::fs::create_dir_all(&d).unwrap();
            std::os::unix::fs::symlink(tree.join("a.txt"), d.join("l.txt")).unwrap();
            d
        };

        #[cfg(unix)]
        let inputs: Vec<std::path::PathBuf> = vec![empty, tree, deep, linky];
        #[cfg(not(unix))]
        let inputs: Vec<std::path::PathBuf> = vec![empty, tree, deep];
        let items = collect_items(&inputs).unwrap();
        let rels: Vec<&str> = items.iter().map(|(_, r)| r.as_str()).collect();
        let want: Vec<&str> = if cfg!(unix) {
            vec!["空目录/", "树/a.txt", "树/空巢/", "c/", "仅链接/"]
        } else {
            vec!["空目录/", "树/a.txt", "树/空巢/", "c/"]
        };
        assert_eq!(rels, want, "目录行按 walk 序原位发行: {items:?}");
        // 目录行的路径段 = 真实目录(接收端 mkdir 原料);文件行 = 真实文件
        for (p, rel) in &items {
            let is_dir_row = rel.ends_with('/');
            assert_eq!(
                p.is_dir(),
                is_dir_row,
                "路径形态与目录行标记必须一致: {rel}"
            );
        }

        // 全部输入都只是空目录(零文件)→ Ok(不再「无可传内容」)——
        // 上面的断言已覆盖;此处补「不存在的输入仍然 Err」防误放宽
        assert!(collect_items(&[base.path().join("nope")]).is_err());
    }

    /// 回环真握手取一对连接句柄(mux/relaymem 同款:B 服务端白名单 A,
    /// A pin B 公钥)→(客户端侧, 服务端侧)。
    async fn loopback_pair() -> (quinn::Connection, quinn::Connection) {
        use mtdss_core::transport::endpoint::{
            accept_pinned, connect_pinned, make_endpoint, make_server_endpoint,
        };
        let a = mtdss_core::identity::DeviceIdentity::generate();
        let b = mtdss_core::identity::DeviceIdentity::generate();
        let allowed: HashMap<String, ed25519_dalek::VerifyingKey> =
            [(a.device_id.clone(), a.public_key())].into_iter().collect();
        let ep_b =
            make_server_endpoint(SocketAddr::from(([127, 0, 0, 1], 0)), &b, &allowed).unwrap();
        let addr = ep_b.local_addr().unwrap();
        let ep_a = make_endpoint(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let server = tokio::spawn(async move { accept_pinned(&ep_b, &allowed).await.unwrap().0 });
        let client = connect_pinned(&ep_a, addr, &b.public_key(), &a).await.unwrap();
        (client, server.await.unwrap())
    }

    /// 暖臂失败收口驱逐闸两臂(V3-6 Task 3,spec §7-2;真回环 QUIC 对):
    /// 活连接上的失败(流级读超时/取消/登录翻转、本地源文件 io——Network
    /// 是异质桶)→ 不驱逐(QUIC 流隔离,池内连接照常可用);连接级死亡
    /// (quinn 连接态终结)→ 驱逐。send_round ③ 暖臂 Network 臂消费本缝
    /// 决定 `evict_entry`(布线见该臂);引擎级暖臂失败编舞进程内不可直测
    /// (信令枢纽/打洞栈不可达),以缝级双臂 + e2e 行为面代钉——ctrl.rs
    /// `classify_failure`/`request_timeout_keeps_warm_conn` 同款房风。
    #[tokio::test]
    async fn warm_evict_wanted_pins_connection_level_only() {
        let (conn, _server) = loopback_pair().await;
        assert!(
            !warm_evict_wanted(&conn),
            "活连接上的失败 = 非连接级 → 不驱逐(驱逐健康条目是放大器)"
        );
        // 连接级:显式 close —— quinn 连接态即时终结,closed() 首轮询即就绪
        conn.close(0u32.into(), b"");
        assert!(
            warm_evict_wanted(&conn),
            "连接已死(关闭/重置/传输错误)= 连接级 → 驱逐照旧"
        );
    }
}
