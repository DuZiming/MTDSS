//! 剪切板 Wayland 尽力档与手动导入降级(V4-3 T9,仅 Linux):Linux 桌面
//! 三层策略择一装配(装配序 = **X11 会话优先判断**——无 WAYLAND_DISPLAY
//! 即 X11 会话,clipx11 T8 既有面直起,不进本模块决策;Wayland 会话才
//! 走 [`decide_strategy`] 决策表):
//!
//! 1. **DataControl**([`Strategy::DataControl`]):compositor 支持
//!    ext-data-control/wlr-data-control(KDE / GNOME 47+)→ wl-clipboard-rs
//!    做捕获/写回/直读(watcher 子线程 Changed 事件 + 主泵线程命令缝,
//!    捕获+写回同 T8 clipx11 语义:三序/copy-only/PNG 归一/回声
//!    echo_local/文件双源 FUSE);
//! 2. **XwaylandBridge**([`Strategy::XwaylandBridge`]):无 data-control
//!    但 X 可连(XWayland 桥)→ **整体复用 T8 clipx11**(mutter/KWin 桥
//!    对 X11 客户端双向转译,热键 XGrabKey 同样经桥可达);
//! 3. **Manual**([`Strategy::Manual`]):都不行 → 自动捕获降级为手动导入
//!    (api `clipboard.capture_now` 明示 UI 面;剪切板窗「导入当前系统
//!    剪切板」钮仅 Manual 模式显,capture_get 增 `mode` 字段)。
//!
//! ## 决策表(纯面,跨平台单测钉死)
//!
//! [`decide_strategy`] 域 = Wayland 会话(装配已先行判别 [`wayland_session`]
//! ):data-control 支持 → DataControl(即便 X 同样可连也**优先**原生
//! 协议);无协议/无 Wayland 连接 + X 可连 → XwaylandBridge;其余 →
//! Manual。
//!
//! ## 活动层与 capture_now(T11 复用面)
//!
//! 装配把裁定记进活动层表(`LayerKind`,见 linux 节):`clipboard.
//! capture_get` 据此增可选 `mode` 键(auto/manual;未装配 = 整键缺省
//! ——测试 daemon/--no-tray/非 Linux 的一致空面,契约 golden 零漂移),
//! `clipboard.capture_now` 经 `read_snapshot_via_active_layer` 分派:X11
//! 层(含桥)= clipx11 一次性同步读(独立临时连接,不扰泵线程在途槽);
//! DataControl/Manual = `read_snapshot_wl`。快照 `SystemClipboardSnapshot`
//! 是纯数据三臂并集(files copy 门 / image/png / text 族),T11
//! `clipboard.system_files` 复用同一读取函数与结构。捕获纯核入板归
//! `capture_commit_snapshot`(超帽/剔空落空前进,全落空 = Err 明确词面)。
//!
//! ## DataControl 层线程模型与降级(linux 节)
//!
//! `start` 恰一次领取 `state.clip_cmd_take()` 单槽(与 clipx11 同契约),
//! 起**双线程**:watcher 子线程(wl-clipboard-rs `Watcher` 阻塞事件环,
//! Changed → MIME 偏好接收 → 条目经内部通道投主线程)与主泵线程(命令
//! 分派 + 捕获提交,50ms 步进同 clipx11)。回声表 `SelfWrites<String>`
//! 在主线程:自家写回后 remember 条目 id,watcher 回读同内容产得同 id
//! 命中即吞(自写回声)。**首事件 = 启动基线**(data-control 设备建立即
//! 报当前选择,T8「启动不倒捕旧内容」同款,吞)。热键缺席诚实留痕
//! (Wayland 无全局热键协议;桥模式走 clipx11 的 XGrabKey)。capture
//! 开关关 = 提交面拦截(watcher 读照常,零 store 触碰)。
//!
//! ## 已知边界(留痕不装死)
//!
//! - 捕获面 wlr/ext-data-control **不支持 PRIMARY selection 订阅**(T8
//!   同口径:Windows 单剪切板对等,中键粘贴域不入);
//! - watcher 线程事件环致命错误(compositor 中途撤协议面)= 自动捕获
//!   收口留痕,写回/手动导入不受影响;compositor 重启后的恢复归重启
//!   daemon(尽力档口径);
//! - Manual 模式读不中(探测已判无协议)= Err 明确词面(RPC 业务错)。

// ---------------------------------------------------------------------------
// 纯面(跨平台编译,内联单测全平台跑;无 cfg 无依赖)
// ---------------------------------------------------------------------------

/// data-control 协议探测结论(纯枚举;探测执行面在 Linux 节——
/// wl-clipboard-rs 的错误面即能力面)。非 Linux 构建暂无消费者(装配面
/// 全在 Linux 节),挂豁免门——内联决策表单测仍跨平台跑。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DataControlProbe {
    /// 协议在场(ext-data-control 或 wlr-data-control 任一版本)。
    Supported,
    /// Wayland 连接成立但 compositor 不支持 data-control 协议。
    MissingProtocol,
    /// Wayland socket 缺席/连接/握手中断(能力面不可判)。
    NoWayland,
}

/// 三层策略(brief 钉死枚举面)。非 Linux 构建暂无消费者,挂豁免门
/// (决策表单测跨平台跑)。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Strategy {
    /// wl-clipboard-rs DataControl 层(原生 Wayland 剪贴板协议)。
    DataControl,
    /// XWayland 桥(整体复用 clipx11)。
    XwaylandBridge,
    /// 手动导入降级(自动捕获缺席)。
    Manual,
}

/// 决策入参(env+probe;纯数据)。域 = Wayland 会话——装配序已先行判别
/// [`wayland_session`],X11 会话不进本函数(clipx11 直接)。非 Linux
/// 构建暂无消费者,挂豁免门(决策表单测跨平台跑)。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct StrategyEnv {
    /// data-control 协议探测结论。
    pub data_control: DataControlProbe,
    /// X 连接探测结果(XWayland 桥可达性)。
    pub x_reachable: bool,
}

/// 决策表(纯函数,单测直驱):支持 data-control → DataControl(原生
/// 协议优先,即便 X 同样在场);无协议/不可判 + X 可连 → XwaylandBridge
/// (桥双向转译,复用 T8 全量语义含热键);其余 → Manual(手动导入)。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn decide_strategy(env: StrategyEnv) -> Strategy {
    match env.data_control {
        DataControlProbe::Supported => Strategy::DataControl,
        DataControlProbe::MissingProtocol | DataControlProbe::NoWayland => {
            if env.x_reachable {
                Strategy::XwaylandBridge
            } else {
                Strategy::Manual
            }
        }
    }
}

/// 会话面判别(纯函数,装配序=X11 优先判断的缝):WAYLAND_DISPLAY 在值
/// 非空 = Wayland 会话(进三层决策);缺席/空 = X11 会话或 headless
/// (clipx11 直起,线程内 display_probe 降级,不归本模块)。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn wayland_session(wayland_display: Option<&str>) -> bool {
    wayland_display.map(|d| !d.is_empty()).unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Linux 节(策略执行面;cfg(target_os = "linux"))
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod linux {
    //! 策略执行面(装配/探测/DataControl 层/读取分派/活动层记账)。纯面
    //! 在模块顶层(跨平台单测);本节经 `super::` 与 clipx11/clip_parse
    //! 复用归一、过滤与解析纯缝。

    use std::io::Read as _;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::runtime::Handle;
    use tokio::sync::mpsc::Receiver;

    use crate::clipboard::capture;
    use crate::clipboard::clip_parse as cp;
    use crate::clipboard::clipx11 as x11;
    use crate::clipboard::cmd::ClipCmd;
    use crate::clipboard::echo_local::SelfWrites;
    use crate::clipboard::ClipEntry;
    use crate::state::DaemonState;

    use super::{decide_strategy, wayland_session, DataControlProbe, Strategy, StrategyEnv};

    /// 泵步进(clipx11 同款;命令缝/捕获通道的人手速轮询上界)。
    const PUMP_INTERVAL: Duration = Duration::from_millis(50);
    /// 单臂接收读上界(64 MiB;文字 ≤1 MiB / PNG ≤24 MiB 帽域远小于此,
    /// 超界截断后按帽面落空前进,防恶意/病态大载荷全量进内存)。
    const WL_READ_CAP: u64 = 64 * 1024 * 1024;
    /// 文字臂 MIME 偏好序(Wayland 域惯例 utf-8 charset 首位;X11 原子名
    /// 兜底——个别桥/管理器直报 X11 原子)。
    const WL_TEXT_MIMES: [&str; 5] = [
        "text/plain;charset=utf-8",
        "text/plain",
        cp::T_UTF8,
        cp::T_STRING,
        cp::T_TEXT,
    ];

    // -----------------------------------------------------------------------
    // 活动层记账(装配裁定结果;capture_now/capture_get mode 消费)
    // -----------------------------------------------------------------------

    /// 活动剪切板层:X11 = clipx11 泵(裸 X11 会话与 XwaylandBridge 桥
    /// 模式同层——读面走 clipx11 一次性同步读);DataControl = wl 层;
    /// Manual = 无层(读面仍尝试 wl 直读)。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum LayerKind {
        X11,
        DataControl,
        Manual,
    }

    /// 活动层表(进程级单写多读;装配期恰一次裁定,`OnceLock.set` 竞态
    /// 失败 = 静默保首判——幂等面)。
    static ACTIVE_LAYER: std::sync::OnceLock<LayerKind> = std::sync::OnceLock::new();

    /// 记活动层(装配面;clipx11 线程自起面——e2e 缝 `clipx11_start_for_test`
    /// ——亦经此记账,capture_now 分派才落 X11 臂)。
    pub(crate) fn set_active_layer(kind: LayerKind) {
        let _ = ACTIVE_LAYER.set(kind);
    }

    /// 活动层读取(未装配 = None——测试 daemon / --no-tray)。
    fn active_layer() -> Option<LayerKind> {
        ACTIVE_LAYER.get().copied()
    }

    /// capture_get 的 `mode` 字面(未装配 = None——键整缺省,契约 golden
    /// 零漂移):X11/DataControl = "auto"(自动捕获层在场),Manual =
    /// "manual"(降级形态,UI 据此显「导入当前系统剪切板」钮)。
    pub(crate) fn mode_word() -> Option<&'static str> {
        match active_layer() {
            Some(LayerKind::Manual) => Some("manual"),
            Some(LayerKind::X11 | LayerKind::DataControl) => Some("auto"),
            None => None,
        }
    }

    /// 系统剪切板快照(纯数据结构;活动层单板读取的**三臂并集**——每臂
    /// 独立在场独立读,与 X11 TARGETS 偏好序 files → image → text 同构
    /// 但不裁单:T9 capture_now 按偏好序取首项入板,T11
    /// `clipboard.system_files` 取 files 臂,共用同一读取函数与结构)。
    #[derive(Debug, Clone, Default)]
    pub(crate) struct SystemClipboardSnapshot {
        /// 文件臂路径表(text/uri-list 与 gnome-copied-files copy 门过后
        /// 的本机路径;cut 门拒 = 空)。FUSE 回声过滤归消费方
        /// (`entry_from_snapshot`)。
        pub files: Vec<PathBuf>,
        /// 位图臂(image/png 原始字节;DIB 归一归消费方)。
        pub png: Option<Vec<u8>>,
        /// 文字臂(UTF-8;空串不落)。
        pub text: Option<String>,
        /// 在场 MIME 全表(属主自报;诊断域)。T9 构建面已填;**T11
        /// system_files 只消费 files 臂,不读本表**(files 非空即答,无需
        /// 判别域)——豁免留置(豁免全配置,test 构建同样无读点)。
        #[allow(dead_code)]
        pub mimes: Vec<String>,
    }

    impl SystemClipboardSnapshot {
        /// 三臂全空(板为空/无可捕形态)。当前消费面 = 内联单测(生产面
        /// 的「无可导入」走 entry_from_snapshot 全落空 None),cfg(test)
        /// 门免死码。
        #[cfg(test)]
        fn is_empty(&self) -> bool {
            self.files.is_empty() && self.png.is_none() && self.text.is_none()
        }
    }

    // -----------------------------------------------------------------------
    // 探测面(装配期一次性;有界——僵死 compositor/socket 不阻启动链)
    // -----------------------------------------------------------------------

    /// 单探测死线(评审 Important#2):正常探测毫秒级;僵死 compositor
    /// (socket 受理不应答)面收口在此——T8「headless 在线程内降级、不
    /// 阻 daemon 主链」不变量的装配期对等面。两探测最坏 2×死线 = 4s 有
    /// 界,只落在病态环境。
    const PROBE_DEADLINE: Duration = Duration::from_secs(2);

    /// 有界探测包裹(独立线程 + `recv_timeout` 死线):超时 = 返回保守
    /// 降级值(data-control → NoWayland / X → 不可连,沿既有决策链自然
    /// 落桥/Manual),探测线程**遗弃不 join**——泄漏有界且无害(连接随
    /// 线程完成自灭,进程生命周期面);spawn 失败 = 直接保守降级值。
    fn bounded<T: Send + 'static>(
        probe: &str,
        fallback: T,
        body: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        match std::thread::Builder::new()
            .name(format!("mtdss-clip-probe-{probe}"))
            .spawn(move || {
                let _ = tx.send(body());
            }) {
            Ok(_) => match rx.recv_timeout(PROBE_DEADLINE) {
                Ok(v) => v,
                Err(_) => {
                    tracing::warn!(probe, secs = PROBE_DEADLINE.as_secs(), "探测超时,保守降级(不阻启动链)");
                    fallback
                }
            },
            Err(err) => {
                tracing::warn!(probe, error = %err, "探测线程启动失败,保守降级");
                fallback
            }
        }
    }

    /// data-control 协议探测(wl-clipboard-rs 直驱:`get_mime_types_ordered`
    /// 的错误面即能力面;探测本身是一次真连接 + offer 往返,装配期一次性
    /// 成本)。NoSeats = 协议绑定已成立(缺 seat 是会话态,非能力面)。
    fn probe_data_control() -> DataControlProbe {
        use wl_clipboard_rs::paste::{get_mime_types_ordered, ClipboardType, Error, Seat};
        match get_mime_types_ordered(ClipboardType::Regular, Seat::Unspecified) {
            Ok(_) | Err(Error::NoSeats) => DataControlProbe::Supported,
            Err(Error::MissingProtocol { .. }) => DataControlProbe::MissingProtocol,
            Err(_) => {
                // socket open / connection / 握手中断:能力面不可判
                DataControlProbe::NoWayland
            }
        }
    }

    /// X 可连性探测(桥模式裁定原料;真连接尝试即断,连接随探测丢弃——
    /// 一次性装配成本)。
    fn x_reachable() -> bool {
        match x11rb::connect(None) {
            Ok(_) => true,
            Err(err) => {
                tracing::debug!(error = %err, "X 连接探测失败(桥模式不可用)");
                false
            }
        }
    }

    // -----------------------------------------------------------------------
    // 装配(三层择一;lib.rs 托盘同门消费)
    // -----------------------------------------------------------------------

    /// Linux 桌面启动装配(V4-3 T9;替代 T8 的 clipx11 直起):装配序 =
    /// X11 会话优先判断(无 WAYLAND_DISPLAY → clipx11 直接,T8 既有面)→
    /// Wayland 会话探测 data-control(支持面就绪时**懒探 X**,不白建 X
    /// 连接)→ [`decide_strategy`] 三层择一。
    ///
    /// 返回语义同 clipx11::start:`false` = 单槽已被领走(已有层在场,幂
    /// 等让路)。Manual 模式**不领槽**(无层在场,api 命令面缓冲/满弃无
    /// 害空转,cmd.rs 纪律)恒 `true`。
    pub(crate) fn assemble_and_start(state: Arc<DaemonState>) -> bool {
        let wayland_display = std::env::var("WAYLAND_DISPLAY").ok();
        if !wayland_session(wayland_display.as_deref()) {
            tracing::debug!("无 WAYLAND_DISPLAY:X11 会话,剪切板层直走 clipx11(T8)");
            set_active_layer(LayerKind::X11);
            return crate::clipboard::clipx11::start(state);
        }
        // 探测有界(评审 Important#2):僵死 compositor/X server 不无限
        // 期阻塞启动链——超时保守降级沿决策链自然落桥/Manual。
        let probe = bounded("data-control", DataControlProbe::NoWayland, probe_data_control);
        let x_ok = probe != DataControlProbe::Supported
            && bounded("x-reachable", false, x_reachable);
        match decide_strategy(StrategyEnv { data_control: probe, x_reachable: x_ok }) {
            Strategy::DataControl => {
                tracing::info!("Wayland 剪切板:data-control 协议在场,起 DataControl 层");
                set_active_layer(LayerKind::DataControl);
                start(state)
            }
            Strategy::XwaylandBridge => {
                tracing::info!(
                    "Wayland 会话无 data-control 且 X 可连:XWayland 桥模式(clipx11,compositor 桥双向转译)"
                );
                set_active_layer(LayerKind::X11);
                crate::clipboard::clipx11::start(state)
            }
            Strategy::Manual => {
                tracing::warn!(
                    "Wayland 会话无 data-control 且 X 不可连:自动捕获降级为手动导入(剪切板窗「导入当前系统剪切板」)"
                );
                set_active_layer(LayerKind::Manual);
                true
            }
        }
    }

    // -----------------------------------------------------------------------
    // DataControl 层(单槽契约 + 双线程)
    // -----------------------------------------------------------------------

    /// 启动 DataControl 层(恰一次领取命令缝接收端,同 clipx11 契约):
    /// watcher 子线程(阻塞事件环,条目经内部通道投主线程)+ 主泵线程
    /// (命令分派 + 捕获提交)。watcher 起不来 = 自动捕获缺席留痕,写回
    /// 线程照起(命令面不受影响)。
    pub(super) fn start(state: Arc<DaemonState>) -> bool {
        // 单槽领取:被领走 = 已有层在场,幂等让路
        let Some(rx) = state.clip_cmd_take() else {
            return false;
        };
        // daemon 运行时句柄(捕获提交通知面经 Handle::spawn 投回,clipx11 同款)
        let Ok(rt) = Handle::try_current() else {
            tracing::error!("clipwayland 启动失败:无 tokio 运行时上下文(装配异常)");
            return true;
        };
        let (snap_tx, snap_rx) = mpsc::channel::<ClipEntry>();
        let wstate = Arc::clone(&state);
        if let Err(err) = std::thread::Builder::new()
            .name("mtdss-clipwayland-watch".into())
            .spawn(move || watch_loop(wstate, snap_tx))
        {
            tracing::error!(error = %err, "watcher 线程启动失败(自动捕获缺席;写回不受影响)");
        }
        match std::thread::Builder::new()
            .name("mtdss-clipwayland".into())
            .spawn(move || {
                if let Err(err) = pump_loop(state, rt, rx, snap_rx) {
                    tracing::error!(error = format!("{err:#}"), "DataControl 泵线程异常退出");
                }
            }) {
            Ok(_) => true,
            Err(err) => {
                tracing::error!(error = %err, "DataControl 泵线程启动失败");
                false
            }
        }
    }

    /// watcher 事件环(专属连接):Changed → MIME 偏好接收 → 条目投主线程;
    /// Cleared = 所有权消失(无捕获)。**首事件 = 启动基线**(data-control
    /// 设备建立即报当前选择,T8「启动不倒捕旧内容」同款,吞)。事件环致
    /// 命错误 = 自动捕获收口留痕(写回/手动导入不受影响,见模块注边界)。
    fn watch_loop(state: Arc<DaemonState>, tx: mpsc::Sender<ClipEntry>) {
        use wl_clipboard_rs::paste::Seat as PasteSeat;
        use wl_clipboard_rs::watch::{ClipboardEvent, ClipboardType, Watcher};
        let mut watcher = match Watcher::new(ClipboardType::Regular, PasteSeat::Unspecified) {
            Ok(w) => w,
            Err(err) => {
                tracing::warn!(error = %err, "data-control watcher 启动失败,自动捕获缺席");
                return;
            }
        };
        let mut baseline = true;
        loop {
            match watcher.next_event() {
                Ok(Some(ClipboardEvent::Changed { mime_types, mut offer, .. })) => {
                    if baseline {
                        baseline = false;
                        tracing::debug!(mimes = ?mime_types, "watcher 启动基线(当前选择不倒捕)");
                        continue;
                    }
                    if let Some(entry) = build_entry_from_wl(&state, &mime_types, &mut offer) {
                        // 泵亡(进程收尾)= 通道断,线程退场
                        if tx.send(entry).is_err() {
                            return;
                        }
                    }
                }
                Ok(Some(ClipboardEvent::Cleared { .. })) => {
                    baseline = false;
                }
                Ok(None) => return, // cancel 面(进程生命周期内不可达,防御臂)
                Err(err) => {
                    tracing::warn!(error = %err, "watcher 事件环异常,自动捕获收口");
                    return;
                }
            }
        }
    }

    /// watcher offer 单 MIME 接收(pipe 读尽,带读上界;失败 = None 臂前进)。
    fn receive_offer_mime(
        offer: &mut wl_clipboard_rs::watch::Offer<'_>,
        mime: &str,
    ) -> Option<Vec<u8>> {
        let reader = offer.receive(mime).ok()?;
        let mut buf = Vec::new();
        reader.take(WL_READ_CAP).read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    /// watcher MIME 表 → 条目(偏好序 files → image → text,与 clipx11
    /// TARGETS 三序同构;解析归 clip_parse 纯缝):files = copied-files
    /// copy 门先、uri-list 兜底(门拒/读败同臂内前进,X11 偏好序前进同构
    /// )+ FUSE 回声过滤;image = PNG→DIB 归一;text = 族内取首个在场,
    /// 空串/超帽落空。offer 在本线程接收(watch Offer 借用 watcher,不可
    /// 跨线程),条目投主线程统一提交(回声/开关判定在提交面)。
    fn build_entry_from_wl(
        state: &Arc<DaemonState>,
        mime_types: &[String],
        offer: &mut wl_clipboard_rs::watch::Offer<'_>,
    ) -> Option<ClipEntry> {
        let device = state.self_device_id().unwrap_or_default();
        let store = state.clipboard();
        let now = capture::now_ms();
        let has = |m: &str| mime_types.iter().any(|x| x == m);
        // files 臂:copied-files(copy 门)先,uri-list 兜底
        let mut files: Option<Vec<PathBuf>> = None;
        if has(cp::T_COPIED_FILES) {
            files = receive_offer_mime(offer, cp::T_COPIED_FILES).and_then(|bytes| {
                let body = String::from_utf8_lossy(&bytes);
                let uris = cp::parse_copied_files(&body)?; // cut/未知动作 = None(臂内前进)
                Some(
                    uris.iter()
                        .filter_map(|u| cp::file_uri_to_path(u))
                        .collect(),
                )
            });
        }
        if files.is_none() && has(cp::T_URI_LIST) {
            files = receive_offer_mime(offer, cp::T_URI_LIST)
                .map(|bytes| cp::uri_list_paths(&String::from_utf8_lossy(&bytes)));
        }
        if let Some(paths) = files {
            let fuse_root = state.home().join("clipfuse");
            if let Some(paths) = x11::filter_fuse_echo(paths, &fuse_root) {
                if let Some(entry) = capture::build_files_entry(&store, &device, &paths, now) {
                    return Some(entry);
                }
            }
        }
        if has(cp::T_PNG) {
            if let Some(bytes) = receive_offer_mime(offer, cp::T_PNG) {
                if let Some(dib) = cp::png_to_dib(&bytes) {
                    if let Some(entry) = capture::build_image_entry(&store, &device, dib, now) {
                        return Some(entry);
                    }
                }
            }
        }
        for mime in WL_TEXT_MIMES {
            if has(mime) {
                if let Some(bytes) = receive_offer_mime(offer, mime) {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    if !text.is_empty() {
                        if let Some(entry) = capture::build_text_entry(&device, &text, now) {
                            return Some(entry);
                        }
                    }
                }
                break; // 文字族取首个在场(同携 UTF-8 字节,先优后兜)
            }
        }
        None
    }

    /// 主泵线程上下文(单线程亲和物,clipx11 ClipCtx 对等)。
    struct WlCtx {
        state: Arc<DaemonState>,
        rt: Handle,
        rx: Receiver<ClipCmd>,
        snap_rx: mpsc::Receiver<ClipEntry>,
        /// 自动捕获开关(settings 权威初值;Listen 命令沿)。
        capture_enabled: bool,
        /// 自写回声表(内容键 = 条目 id;自家写回后 watcher 回读同内容
        /// 产得同 id,命中即吞)。
        echo: SelfWrites<String>,
        /// 我们在场报价的 MIME 表(写回成功后现读留底;PasteBack 属主
        /// 守卫的比对原料——X11 `get_selection_owner == 自窗` 的 wl 对等
        /// 面:data-control 无属主 id 可查,以报价集相等近似)。
        last_served: Option<Vec<String>>,
    }

    /// 泵线程主体:命令缝空档轮询 + 捕获通道排干 → 50ms 步进(clipx11 同
    /// 款纪律)。命令通道断 = daemon 收尾,线程随进程退场。
    fn pump_loop(
        state: Arc<DaemonState>,
        rt: Handle,
        rx: Receiver<ClipCmd>,
        snap_rx: mpsc::Receiver<ClipEntry>,
    ) -> anyhow::Result<()> {
        let mut ctx = WlCtx {
            capture_enabled: true, // 下面按 settings 权威翻正
            echo: SelfWrites::new(),
            last_served: None,
            state,
            rt,
            rx,
            snap_rx,
        };
        ctx.capture_enabled = ctx.state.clipboard_capture();
        tracing::info!(
            capture = ctx.capture_enabled,
            fuse = crate::clipboard::clipfuse::file_paste_available(),
            "DataControl 剪切板层就绪(热键缺席:Wayland 无全局热键协议;桥模式归 clipx11)"
        );
        loop {
            while let Ok(cmd) = ctx.rx.try_recv() {
                dispatch_cmd(&mut ctx, cmd);
            }
            while let Ok(entry) = ctx.snap_rx.try_recv() {
                commit_capture(&mut ctx, entry);
            }
            std::thread::sleep(PUMP_INTERVAL);
        }
    }

    /// 捕获提交(echo 先吞,开关拦截,再走共享管线):echo 命中 = 自家
    /// 写回被回读/他方管理器转写同内容,吞;开关关 = 零 store 触碰;未
    /// 命中 = `capture::capture_commit`(远端回声抑制 → upsert → 记账 →
    /// 变更通知四连,clipx11 同管线)。
    fn commit_capture(ctx: &mut WlCtx, entry: ClipEntry) {
        if ctx.echo.contains(&entry.id) {
            tracing::debug!(id = %entry.id, "捕获命中自写回声表,吞(不翻时刻)");
            return;
        }
        if !ctx.capture_enabled {
            tracing::debug!(id = %entry.id, "自动捕获开关关,捕获不入板");
            return;
        }
        capture::capture_commit(&ctx.state, &ctx.rt, entry);
    }

    // -----------------------------------------------------------------------
    // 写回面(ClipCmd 命令臂;wl-clipboard-rs copy,serve 线程持有直至
    // 被取代 = X11 属主持有语义的对等)
    // -----------------------------------------------------------------------

    /// 命令缝分派(T7 七臂的 DataControl 消费面;与 clipx11 同契约同语义)。
    fn dispatch_cmd(ctx: &mut WlCtx, cmd: ClipCmd) {
        match cmd {
            ClipCmd::Listen { on } => {
                if ctx.capture_enabled != on {
                    ctx.capture_enabled = on;
                    tracing::info!(on, "DataControl 自动捕获开关沿");
                }
            }
            ClipCmd::SetText(text) => {
                let echo_id = crate::clipboard::text_entry_id(&text);
                if wl_copy_text(&text).is_ok() {
                    remember_served(ctx);
                    ctx.echo.remember(echo_id);
                    tracing::debug!("剪切板确认:文字已写 Wayland 剪切板(data-control)");
                } else {
                    tracing::warn!("文字写回失败(data-control copy;不覆写现行板)");
                }
            }
            ClipCmd::SetImage(dib) => match cp::dib_to_png(&dib) {
                Some(png) => {
                    let echo_id = crate::clipboard::image_entry_id(&dib);
                    if wl_copy_png(&png).is_ok() {
                        remember_served(ctx);
                        ctx.echo.remember(echo_id);
                        tracing::info!(n = dib.len(), "位图条目已写回 Wayland 剪切板(image/png)");
                    } else {
                        tracing::warn!("位图写回失败(data-control copy)");
                    }
                }
                None => {
                    tracing::warn!(n = dib.len(), "位图 PNG 归一失败,写回跳过(不覆写现行板)")
                }
            },
            ClipCmd::SetDeferredFiles { entry_id } => write_files_entry(ctx, &entry_id),
            ClipCmd::ArmShellDirect { device, files } => write_local_files(ctx, &device, &files),
            ClipCmd::PasteBack { expected_id, files } => {
                write_paste_back(ctx, &expected_id, &files);
            }
            // T11 单次读板(Linux 无此缝面):system_files 读面走活动层
            // 同步读(本模块直驱),命令缝无此需求——弃置应答端 = api 臂
            // 立即按「读不可用」空表收口(穷尽臂,不出现在实际发送面)。
            ClipCmd::ReadBoardFiles(_) => {}
        }
    }

    /// 文字写回(MimeType::Text = 常见文字 MIME 族全报价;serve 线程
    /// Unlimited 持有直至被取代)。
    fn wl_copy_text(text: &str) -> anyhow::Result<()> {
        use wl_clipboard_rs::copy::{MimeType, Options, Source};
        let opts = Options::new();
        opts.copy(
            Source::Bytes(text.as_bytes().to_vec().into()),
            MimeType::Text,
        )?;
        Ok(())
    }

    /// 位图写回(image/png 特定 MIME)。
    fn wl_copy_png(png: &[u8]) -> anyhow::Result<()> {
        use wl_clipboard_rs::copy::{MimeType, Options, Source};
        let opts = Options::new();
        opts.copy(
            Source::Bytes(png.to_vec().into()),
            MimeType::Specific(cp::T_PNG.to_string()),
        )?;
        Ok(())
    }

    /// 文件 URIs 写回(双 MIME 报价:text/uri-list + gnome-copied-files
    /// 恒 copy 行;字节面 = clip_parse `ClipPayload::Files` 同一装配面,
    /// 与 X11 写回逐字节一致)。
    fn wl_copy_files(uris: &[String]) -> anyhow::Result<()> {
        use wl_clipboard_rs::copy::{MimeSource, MimeType, Options, Source};
        let payload = cp::ClipPayload::Files(uris.to_vec());
        let opts = Options::new();
        opts.copy_multi(vec![
            MimeSource {
                source: Source::Bytes(
                    payload
                        .data_for_target(cp::T_URI_LIST)
                        .expect("Files 载荷 uri-list 臂恒可服务")
                        .into(),
                ),
                mime_type: MimeType::Specific(cp::T_URI_LIST.to_string()),
            },
            MimeSource {
                source: Source::Bytes(
                    payload
                        .data_for_target(cp::T_COPIED_FILES)
                        .expect("Files 载荷 copied-files 臂恒可服务")
                        .into(),
                ),
                mime_type: MimeType::Specific(cp::T_COPIED_FILES.to_string()),
            },
        ])?;
        Ok(())
    }

    /// 现读在场 MIME 表(wl 直连;写回留底与属主守卫共用)。
    fn wl_mime_list() -> anyhow::Result<Vec<String>> {
        use wl_clipboard_rs::paste::{get_mime_types_ordered, ClipboardType, Seat};
        Ok(get_mime_types_ordered(ClipboardType::Regular, Seat::Unspecified)?)
    }

    /// 写回成功后留底在场报价(读失败 = 清底,属主守卫按不在场处理——
    /// 诚实面)。
    fn remember_served(ctx: &mut WlCtx) {
        ctx.last_served = wl_mime_list().ok();
    }

    /// 属主守卫(仍在场报价 = last_served 集相等):data-control 无属主
    /// id 可查,X11 `owner == 自窗` 的对等近似;传输期间用户复制了别的
    /// 内容(报价集翻面)= 跳过,不覆写现行剪切板。
    fn served_still_ours(ctx: &WlCtx) -> bool {
        let Some(served) = &ctx.last_served else {
            return false;
        };
        wl_mime_list()
            .ok()
            .map(|now| now.len() == served.len() && now.iter().all(|m| served.contains(m)))
            .unwrap_or(false)
    }

    /// 文件条目写回(SetDeferredFiles;spec 写入语义,clipx11 同款双源):
    /// 本机源 = 真实本地路径即刻 URIs(存在性过滤,全缺席 = 不接管现行
    /// 板);远端源 = FUSE 按需挂载 → 挂载路径 URIs;退路门缺席 / 挂载拒
    /// = **文件拒入板 + toast**(文字照常语义——本命令恒文件臂)。
    fn write_files_entry(ctx: &mut WlCtx, entry_id: &str) {
        let Some(entry) = ctx.state.clipboard().get(entry_id) else {
            tracing::warn!(id = %entry_id, "文件条目已不在,写回跳过");
            return;
        };
        let self_dev = ctx.state.self_device_id().unwrap_or_default();
        let is_local = entry.origin_device == "local" || entry.origin_device == self_dev;
        let uris: Vec<String> = if is_local {
            let existing: Vec<&crate::clipboard::ClipFile> = entry
                .files
                .iter()
                .filter(|f| {
                    std::fs::metadata(&f.path)
                        .map(|m| m.is_file())
                        .unwrap_or(false)
                })
                .collect();
            if existing.is_empty() {
                tracing::warn!(id = %entry_id, "本机文件全部缺席,写回跳过(不覆写现行剪切板)");
                return;
            }
            existing
                .iter()
                .map(|f| cp::path_to_file_uri(std::path::Path::new(&f.path)))
                .collect()
        } else if !crate::clipboard::clipfuse::file_paste_available() {
            tracing::warn!(id = %entry_id, "FUSE 退路门缺席,文件拒入板");
            crate::notify::notify_one("超级剪切板", "粘贴拉取失败:本机不支持文件粘贴(缺 FUSE)");
            return;
        } else {
            match crate::clipboard::clipfuse::ensure_mounted(&ctx.state, &entry) {
                Some(paths) => paths.iter().map(|p| cp::path_to_file_uri(p)).collect(),
                None => {
                    tracing::warn!(id = %entry_id, "FUSE 挂载拒(源不可开),文件拒入板");
                    crate::notify::notify_one("超级剪切板", "粘贴拉取失败:源暂时不可用,请稍后再复制");
                    return;
                }
            }
        };
        let echo_id = entry.id.clone();
        if wl_copy_files(&uris).is_ok() {
            remember_served(ctx);
            ctx.echo.remember(echo_id);
            tracing::info!(id = %entry_id, "文件条目已写回 Wayland 剪切板(file:// URIs)");
        } else {
            tracing::warn!(id = %entry_id, "文件条目写回失败(data-control copy)");
        }
    }

    /// 直接壳写回(ArmShellDirect;clipx11 同语义):本机源 = 存在性过滤
    /// 写真 URIs(回声键 = 现读元数据铸的条目 id);远端源 = Linux 无传输
    /// 窗流程且 direct 壳不经 store 无挂载底座,拒绝 + toast。
    fn write_local_files(
        ctx: &mut WlCtx,
        device: &str,
        files: &[crate::clipboard::cmd::ClipShellFile],
    ) {
        let self_dev = ctx.state.self_device_id().unwrap_or_default();
        if device != self_dev {
            tracing::warn!(device, "远端直接壳 Linux 无传输窗流程,写回拒绝");
            crate::notify::notify_one("超级剪切板", "远端文件请在剪切板页「复制」后再粘贴");
            return;
        }
        let mut uris = Vec::with_capacity(files.len());
        let mut metas: Vec<crate::clipboard::ClipFile> = Vec::with_capacity(files.len());
        for f in files {
            let p = PathBuf::from(&f.path);
            let Ok(meta) = std::fs::metadata(&p) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            uris.push(cp::path_to_file_uri(&p));
            metas.push(crate::clipboard::ClipFile {
                path: f.path.clone(),
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| f.name.clone()),
                size: meta.len(),
                mtime: mtime_ms(&meta),
            });
        }
        if uris.is_empty() {
            tracing::warn!(device, "本机直接壳路径全部缺席,写回跳过");
            return;
        }
        let echo_id = crate::clipboard::files_entry_id(device, &metas);
        if wl_copy_files(&uris).is_ok() {
            remember_served(ctx);
            ctx.echo.remember(echo_id);
            tracing::info!(n = metas.len(), "本机直接壳已写真 URIs(Synshu 复制,零条目)");
        }
    }

    /// 粘贴回写(PasteBack;clipx11 属主守卫的 wl 对等):报价集仍在场
    /// (剪切板未翻动)才写——回写意图绑定在场内容,被翻动 = 用户现行
    /// 内容优先整笔跳过;回写后 = 原生本地粘贴(多次粘贴面)。
    fn write_paste_back(
        ctx: &mut WlCtx,
        expected_id: &str,
        files: &[crate::clipboard::cmd::ClipShellFile],
    ) {
        if !served_still_ours(ctx) {
            tracing::info!(id = %expected_id, "粘贴回写跳过:剪切板已翻动(报价集不在场),不覆写现行内容");
            return;
        }
        let self_dev = ctx.state.self_device_id().unwrap_or_default();
        write_local_files(ctx, &self_dev, files);
    }

    /// 文件修改时刻 → Unix 毫秒(clipx11 mtime_ms 同款;缺省 0)。
    fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
        meta.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or(0)
    }

    // -----------------------------------------------------------------------
    // 读取面(capture_now / T11 system_files 的可复用底座)
    // -----------------------------------------------------------------------

    /// 系统剪切板快照(wl-clipboard-rs 直读;DataControl/Manual 两模式的
    /// 读取面,桥/X11 模式走 clipx11 `read_snapshot_sync`):三臂并集
    /// (files copy 门 → image/png → text 族),臂失败尽力跳过;**协议/
    /// 连接面失败 = Err**(Manual「读不中」的明确词面原料)。每次臂接收
    /// 独立连接(人手速动作面,可接受)。
    fn read_snapshot_wl() -> anyhow::Result<SystemClipboardSnapshot> {
        let mimes = wl_mime_list()
            .map_err(|err| anyhow::anyhow!("Wayland 剪切板读取失败: {err}"))?;
        let mut snap = SystemClipboardSnapshot {
            files: Vec::new(),
            png: None,
            text: None,
            mimes: mimes.clone(),
        };
        let has = |m: &str| mimes.iter().any(|x| x == m);
        // files 臂:copied-files copy 门先,uri-list 兜底
        if has(cp::T_COPIED_FILES) {
            if let Some(bytes) = wl_receive(cp::T_COPIED_FILES) {
                let body = String::from_utf8_lossy(&bytes);
                if let Some(uris) = cp::parse_copied_files(&body) {
                    snap.files = uris
                        .iter()
                        .filter_map(|u| cp::file_uri_to_path(u))
                        .collect();
                }
            }
        }
        if snap.files.is_empty() && has(cp::T_URI_LIST) {
            if let Some(bytes) = wl_receive(cp::T_URI_LIST) {
                snap.files = cp::uri_list_paths(&String::from_utf8_lossy(&bytes));
            }
        }
        if has(cp::T_PNG) {
            snap.png = wl_receive(cp::T_PNG);
        }
        for mime in WL_TEXT_MIMES {
            if has(mime) {
                if let Some(bytes) = wl_receive(mime) {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    if !text.is_empty() {
                        snap.text = Some(text);
                    }
                }
                break; // 文字族取首个在场
            }
        }
        Ok(snap)
    }

    /// 单 MIME 直读(pipe 读尽带读上界;臂失败 debug 留痕 None)。
    fn wl_receive(mime: &str) -> Option<Vec<u8>> {
        use wl_clipboard_rs::paste::{get_contents, ClipboardType, MimeType, Seat};
        let (reader, _) = get_contents(
            ClipboardType::Regular,
            Seat::Unspecified,
            MimeType::Specific(mime),
        )
        .ok()?;
        let mut buf = Vec::new();
        reader.take(WL_READ_CAP).read_to_end(&mut buf).ok()?;
        Some(buf)
    }

    /// capture_now 的活动层读取分派:X11 层(含桥模式)= clipx11 一次性
    /// 同步读(独立临时连接,不扰动泵线程在途槽);DataControl/Manual
    /// (及未装配——测试 daemon/--no-tray 的诚实降级面)= wl 直读。
    /// **阻塞面**(X 往返/wl 连接),调用方在异步上下文须经 spawn_blocking。
    pub(crate) fn read_snapshot_via_active_layer() -> anyhow::Result<SystemClipboardSnapshot> {
        match active_layer() {
            Some(LayerKind::X11) => crate::clipboard::clipx11::read_snapshot_sync(),
            _ => read_snapshot_wl(),
        }
    }

    /// 快照 → 捕获纯核入板 → 本地捕获记账 → 变更四连(capture_now 的
    /// 提交半程):偏好序 files(FUSE 回声过滤剔空落空前进)→ image
    /// (PNG→DIB)→ text,全落空 = Err 明确词面;远端回声命中 = 条目已
    /// 在对端 push 入库,跳过 upsert 不翻归属(事件照发)。**须运行时上
    /// 下文**(通知面 spawn;api 臂在异步面调用,e2e 缝在 tokio 测试面)。
    pub(crate) fn capture_commit_snapshot(
        state: &Arc<DaemonState>,
        snapshot: SystemClipboardSnapshot,
    ) -> anyhow::Result<String> {
        let Some(entry) = entry_from_snapshot(state, &snapshot) else {
            anyhow::bail!("当前系统剪切板为空或无可导入内容");
        };
        let id = entry.id.clone();
        if state.clipboard_echo().is_remote_echo(&id) {
            tracing::debug!(id = %id, "手动导入命中远端回声抑制(条目已在库),不翻归属");
        } else {
            state.clipboard().upsert(&entry);
            state
                .clipboard_echo()
                .note_local_captured(std::slice::from_ref(&id));
        }
        // 变更四连(LocalCapture 来源:autosync 豁免臂)+ 事件无条件发
        // (导入动作每次都发生,capture_text 同口径)
        let ids = [id.clone()];
        crate::clipboard::sync::note_dirty(state, &ids);
        crate::clipboard::sync::broadcast_mutation(state);
        crate::clipboard::cmd::emit_changed(state, &ids);
        crate::clipboard::autosync::note_store_change(
            state,
            crate::clipboard::autosync::ClipChangeOrigin::LocalCapture,
            &ids,
        );
        Ok(id)
    }

    /// 快照 → 条目(捕获纯核;偏好序 files → image → text 与 X11 三序同
    /// 构):files 过 FUSE 回声过滤(剔空落空前进)→ build_files_entry;
    /// png 过 PNG→DIB 归一 → build_image_entry;text 非空 →
    /// build_text_entry。全落空 = None(调用方「无可导入」)。
    fn entry_from_snapshot(
        state: &Arc<DaemonState>,
        snap: &SystemClipboardSnapshot,
    ) -> Option<ClipEntry> {
        let device = state.self_device_id().unwrap_or_default();
        let store = state.clipboard();
        let now = capture::now_ms();
        if !snap.files.is_empty() {
            let fuse_root = state.home().join("clipfuse");
            if let Some(paths) = x11::filter_fuse_echo(snap.files.clone(), &fuse_root) {
                if let Some(entry) = capture::build_files_entry(&store, &device, &paths, now) {
                    return Some(entry);
                }
            }
        }
        if let Some(png) = &snap.png {
            if let Some(dib) = cp::png_to_dib(png) {
                if let Some(entry) = capture::build_image_entry(&store, &device, dib, now) {
                    return Some(entry);
                }
            }
        }
        if let Some(text) = &snap.text {
            if !text.is_empty() {
                if let Some(entry) = capture::build_text_entry(&device, text, now) {
                    return Some(entry);
                }
            }
        }
        None
    }

    // -----------------------------------------------------------------------
    // 内联单测(Linux 面)
    // -----------------------------------------------------------------------

    #[cfg(test)]
    mod tests {
        use super::{read_snapshot_wl, SystemClipboardSnapshot};

        /// 快照空面判定(纯数据结构;三臂全空 = 无可导入原料)。
        #[test]
        fn snapshot_empty_matrix() {
            let snap = SystemClipboardSnapshot::default();
            assert!(snap.is_empty(), "缺省 = 全空");
            let with_text = SystemClipboardSnapshot {
                text: Some("文".into()),
                ..Default::default()
            };
            assert!(!with_text.is_empty());
        }

        /// Manual「读不中」词面:无 Wayland compositor 的环境(WSL 裸
        /// shell/CI)下 wl 直读必 Err 且词面含「Wayland 剪切板读取失败」
        /// (WSLg 等真 compositor 环境跳过——成功面依赖剪贴板现场,非
        /// 确定;真协议成功面归实机轮)。
        #[test]
        fn wl_read_without_compositor_is_err_with_wording() {
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                eprintln!("skip: 本机有 WAYLAND_DISPLAY,跳过无 compositor 断言");
                return;
            }
            let err = read_snapshot_wl().expect_err("无 compositor 必 Err");
            assert!(
                format!("{err:#}").contains("Wayland 剪切板读取失败"),
                "词面钉死: {err}"
            );
        }
    }
}

// Linux 面再导出(lib.rs 装配门 / api.rs RPC 臂 / clipx11 活动层记账与
// 快照结构消费)。
#[cfg(target_os = "linux")]
pub(crate) use linux::{
    assemble_and_start, capture_commit_snapshot, mode_word, read_snapshot_via_active_layer,
    set_active_layer, LayerKind, SystemClipboardSnapshot,
};

// ---------------------------------------------------------------------------
// 内联单测(纯面跨平台跑;Linux 面单测在 Linux 节内)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::{decide_strategy, wayland_session, DataControlProbe, Strategy, StrategyEnv};

    /// 决策表矩阵(brief Step 1 钉面):支持 data-control → DataControl
    /// (原生协议优先——X 同样可连也不走桥);无协议/不可判 + X 可连 →
    /// XwaylandBridge;两者皆无 → Manual。
    #[test]
    fn strategy_decision_matrix() {
        // data-control 支持:X 在场与否都不影响(原生协议优先)
        assert_eq!(
            decide_strategy(StrategyEnv { data_control: DataControlProbe::Supported, x_reachable: true }),
            Strategy::DataControl,
            "data-control 支持 + X 可连 = DataControl(原生优先)"
        );
        assert_eq!(
            decide_strategy(StrategyEnv { data_control: DataControlProbe::Supported, x_reachable: false }),
            Strategy::DataControl,
            "data-control 支持 + X 不可连 = DataControl"
        );
        // 无协议(KDE/GNOME ≤46 域)+ X 可连(XWayland 桥)→ 桥模式
        assert_eq!(
            decide_strategy(StrategyEnv { data_control: DataControlProbe::MissingProtocol, x_reachable: true }),
            Strategy::XwaylandBridge,
            "无 data-control + X 可连 = XwaylandBridge(桥双向)"
        );
        // 无协议 + X 不可连(纯 wlroots 无 XWayland 等)→ Manual
        assert_eq!(
            decide_strategy(StrategyEnv { data_control: DataControlProbe::MissingProtocol, x_reachable: false }),
            Strategy::Manual,
            "无 data-control + X 不可连 = Manual(手动导入)"
        );
        // Wayland socket 在值但连接/握手失败(不可判)+ X 可连 → 桥兜底
        assert_eq!(
            decide_strategy(StrategyEnv { data_control: DataControlProbe::NoWayland, x_reachable: true }),
            Strategy::XwaylandBridge,
            "探测不可判 + X 可连 = XwaylandBridge(桥兜底)"
        );
        assert_eq!(
            decide_strategy(StrategyEnv { data_control: DataControlProbe::NoWayland, x_reachable: false }),
            Strategy::Manual,
            "探测不可判 + X 不可连 = Manual"
        );
    }

    /// 会话面判别矩阵(装配序 = X11 优先判断的缝):WAYLAND_DISPLAY 缺席
    /// /空 = X11 会话(false → clipx11 直起,不进决策);在值 = Wayland。
    #[test]
    fn wayland_session_gate_matrix() {
        assert!(!wayland_session(None), "缺席 = X11 会话(X11 优先装配)");
        assert!(!wayland_session(Some("")), "空串 = X11 会话同面");
        assert!(wayland_session(Some("wayland-0")));
        assert!(wayland_session(Some("wayland-1")));
    }
}
