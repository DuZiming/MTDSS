//! X11 剪贴板系统层(V4-3 T8,仅 Linux):Windows clipwin 的 X11 对等层
//! ——专属连接线程上 XFixes SelectionNotify 自动捕获(去抖 + 自写回声)
//! + TARGETS 偏好读取(files → image → text,解析归 [`super::clip_parse`]
//! 纯缝)+ SelectionRequest 写回应答服务(set_selection_owner 持有直到
//! 被取代)+ XGrabKey Alt+Shift+V 热键(`uilaunch::open_clipboard_page`,
//! `--clipboard-page` 旗标既有)。
//!
//! ## 线程模型(clipwin 同款形态)
//!
//! `start` 恰一次领取 `state.clip_cmd_take()` 单槽,起专属 std::thread
//! 建 x11rb `RustConnection`——daemon 异步面零阻塞;与运行时的桥接只有
//! 捕获提交的变更通知三连(经 `Handle::spawn` 投回 daemon 运行时,见
//! [`super::capture::capture_commit`])。线程存活期 = daemon 进程存活期:
//! 泵循环 50ms 步进(poll_for_event 非阻塞排干 + 命令缝空档轮询),无
//! quit 触发面,进程退出由 OS 连带回收 X 连接与 grab。
//!
//! ## 捕获语义(XFixes SelectionNotify + 去抖)
//!
//! XFixes 对 CLIPBOARD 订阅 owner 变更/窗口销毁/客户端断开三类事件:
//! - 新属主 = 本窗 → **自写回声**(自家 set_selection_owner 的回声),
//!   吞;此外捕获提交面查 [`SelfWrites`] 内容键表(他方剪贴板管理器
//!   转写同内容时产得同 id 条目,命中即吞——clipwin seq 表的内容键
//!   对等物);
//! - 新属主 = None / 属主窗口销毁断开 → 所有权消失,无可捕获,基线推
//!   进(在途读一并作废);
//! - 其余(他属主 ∧ 开关开)→ 启动读取;**去抖**:在途读遇新属主事件
//!   即重启读序(latest-wins,迟到的旧应答以在途期守卫丢弃);在途读
//!   3s 超时收口(属主中途死亡,SelectionNotify 不再来)。
//!
//! 读取序:ConvertSelection(TARGETS) → 偏好序逐个 ConvertSelection(数
//! 据)([`super::clip_parse::target_preference`]:files 内
//! gnome-copied-files 先于 text/uri-list——携 copy/cut 门,再 image/png,
//! 再 UTF8_STRING 族),产得条目(文件剔本挂载回声、文字空串/超帽落空)
//! 经 `capture::capture_commit`(远端回声抑制 → upsert → 记账 → 变更
//! 通知四连,clipwin 同管线)。原调用链尾 `capture_and_notify` 的
//! 「启动不倒捕旧内容」基线在此天然成立:XFixes 只通知启动后的变更。
//!
//! ## 写回语义(SelectionRequest 应答服务)
//!
//! 写回 = `set_selection_owner(本窗)`(**我们成为属主直到被取代**,无
//! Windows 延迟渲染对等物——数据常驻本进程内存):文字 = UTF8_STRING/
//! STRING/TEXT 同字节;位图 = image/png(DIB→PNG 归一,`image` 后端既
//! 有);文件 = text/uri-list + gnome-copied-files(恒 `copy` 动作行)。
//! 文件条目双源:本机源(origin = 自己)= 真实本地路径即刻 URIs(存在
//! 性过滤,全缺席 = 不接管现行板);远端源 = [`super::clipfuse::
//! ensure_mounted`] 按需挂载 → 挂载路径 URIs;退路门缺席 / 挂载拒 =
//! **文件拒入板 + toast 事件**(文字照常语义)。SelectionRequest 应答:
//! TARGETS → 声明原子表(format 32);数据 target → 载荷字节;未知 /
//! 超最大请求 → 拒应答(SelectionNotify 回 property=None,粘贴端得空
//! 不悬挂);SelectionClear(所有权被取代)即清载荷。
//!
//! ## 热键与 headless 降级
//!
//! XGrabKey(root,Mod1|Shift,'v')→ KeyPress → `uilaunch::open_clipboard_
//! page()`;抢占失败仅 warn(组合键被他程序占用是常态,热键缺席不拦捕
//! 获)。headless(无 DISPLAY / 连接失败)= warn + disabled,daemon 主
//! 链不阻不断。**启动门与托盘同门**(lib.rs `if opts.tray`):测试
//! daemon(opts 恒 tray:false)不得起 X 连接/抢热键/真写系统剪贴板
//! (clipwin 同款测试零机器副作用纪律;门内 e2e `tests/clipx11_xvfb.rs`
//! 自带 env 门经 doc(hidden) 缝显式起)。
//!
//! ## 已知边界(留痕不装死)
//!
//! - INCR 大数据传输与 MULTIPLE 批请求不支持:前者数据应答落空(目标
//!   尺寸面——文字 ≤1MiB / 位图 ≤24MiB / URIs 小表均在直传域),后者按
//!   单 target 拒应答,应用自退常规请求路径;
//! - PRIMARY selection 不订阅(Windows 单剪切板对等;中键粘贴域不入)。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::runtime::Handle;
use tokio::sync::mpsc::Receiver;
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{self, ConnectionExt as XFixesConnectionExt};
use x11rb::protocol::xproto::{
    self, Atom, AtomEnum, ConnectionExt as XProtoConnectionExt, CreateWindowAux, GrabMode, Keycode,
    ModMask, PropMode, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;
use x11rb::x11_utils::Serialize as _;

use crate::clipboard::capture::{self, build_files_entry, build_text_entry};
use crate::clipboard::clip_parse as cp;
use crate::clipboard::clip_parse::ClipPayload;
use crate::clipboard::cmd::ClipCmd;
use crate::clipboard::echo_local::SelfWrites;
use crate::clipboard::{ClipEntry, ClipFile};
use crate::state::DaemonState;

/// 泵步进(SelectionRequest 应答时延上界的一半;粘贴端等待面无感)。
const PUMP_INTERVAL: Duration = Duration::from_millis(50);
/// 在途捕获读超时(属主中途死亡 SelectionNotify 不再来;去抖面兜底)。
const PENDING_TIMEOUT: Duration = Duration::from_secs(3);
/// 一次性同步读的事件等待窗(V4-3 T9 `read_snapshot_sync`;capture_now
/// 是人手速动作,1.5s 收口足够——属主沉默/中途死亡面)。
const ONESHOT_TIMEOUT: Duration = Duration::from_millis(1500);
/// GetProperty 单块请求长(32-bit 单位;64MiB 字节面,本域载荷一块足读)。
const PROP_CHUNK: u32 = 0x0100_0000;
/// 热键 keysym:ASCII 'v'(小写;Shift 修饰由 grab 面表达)。
const V_KEYSYM: u32 = 0x0076;

// ---------------------------------------------------------------------------
// headless 探测(纯缝,测试钉面)
// ---------------------------------------------------------------------------

/// DISPLAY 探测(纯函数,单测直驱):缺席/空 = 无 X 桌面,clipx11 降级
/// disabled(warn,daemon 主链不阻不断)。
fn display_available(display_env: Option<&str>) -> bool {
    display_env.map(|d| !d.is_empty()).unwrap_or(false)
}

// ---------------------------------------------------------------------------
// 图片形态归一(纯缝,T10 起住 [`super::clip_parse`]:png_to_dib /
// dib_to_png 三平台共用,本层经 cp:: 消费)
// ---------------------------------------------------------------------------

/// 自挂载回声过滤(纯函数,单测直驱):路径全落 clipfuse 根下 = 自家写
/// 回被剪贴板管理器转写/回读,整批不捕(条目本体在 store,转写物只指
/// 回挂载);混合形态剔挂载路径继续(剔空 = None = 无可捕)。T9 起
/// pub(crate):DataControl 层捕获/手动导入面同缝复用。
pub(crate) fn filter_fuse_echo(paths: Vec<PathBuf>, fuse_root: &Path) -> Option<Vec<PathBuf>> {
    if paths.is_empty() {
        return None;
    }
    let under = paths.iter().filter(|p| p.starts_with(fuse_root)).count();
    if under == paths.len() {
        return None;
    }
    Some(
        paths
            .into_iter()
            .filter(|p| !p.starts_with(fuse_root))
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// start:恰一次领取命令接收端并起专属 X11 连接线程
// ---------------------------------------------------------------------------

/// 启动 X11 剪贴板层(`Daemon::start_inner` 托盘同门处调用):恰一次领取
/// 命令缝接收端(单槽,二次调用即 false——已领走 = 已有线程在场,幂等
/// 让路),起专属连接线程。false = 接收端已被领走/线程起不来(前者意味
/// 已有层在场)。headless 在线程内降级(warn + disabled),启动面不探测
/// X——不阻 daemon 主链。
pub(crate) fn start(state: Arc<DaemonState>) -> bool {
    // 活动层记账(V4-3 T9):X11 层在场(裸 X11 会话与 XwaylandBridge 桥
    // 模式同层)——capture_now 的读取分派与 capture_get mode 字段原料。
    // OnceLock 竞态失败 = 保首判(幂等面)。
    crate::clipboard::clipwayland::set_active_layer(crate::clipboard::clipwayland::LayerKind::X11);
    // 单槽领取(T7 注):被领走 = 已有层在场,幂等让路
    let Some(rx) = state.clip_cmd_take() else {
        return false;
    };
    // daemon 运行时句柄:捕获提交的变更通知三连(broadcast_mutation 内部
    // tokio::spawn)需运行时上下文,本线程是纯 std 线程——Handle::spawn
    // 投回 daemon 运行时(clipwin 同款;缺席属装配异常,留痕后放弃)。
    let Ok(rt) = Handle::try_current() else {
        tracing::error!("clipx11 启动失败:无 tokio 运行时上下文(装配异常)");
        return true;
    };
    let joined = std::thread::Builder::new()
        .name("mtdss-clipx11".into())
        .spawn(move || {
            if let Err(err) = clipx11_thread(state, rt, rx) {
                tracing::error!(error = format!("{err:#}"), "X11 剪贴板线程异常退出");
            }
        });
    match joined {
        Ok(_) => true,
        Err(err) => {
            tracing::error!(error = %err, "X11 剪贴板线程启动失败");
            false
        }
    }
}

// ---------------------------------------------------------------------------
// X 连接装配
// ---------------------------------------------------------------------------

/// 内省原子表(连接期一次;TARGETS 应答/请求与 SelectionRequest 服务
/// 全按此表译名)。
struct Atoms {
    clipboard: Atom,
    targets: Atom,
    utf8: Atom,
    string: Atom,
    text: Atom,
    /// 写回 serve 兼容别名(评审 minor#3;捕获偏好序不用)。
    text_plain: Atom,
    png: Atom,
    uri_list: Atom,
    copied_files: Atom,
    /// 读取面的落件属性(自窗上;ConvertSelection 应答承载)。
    prop: Atom,
    /// WM_CLASS 属性原子(R2 实机修:请求方类别判定——文件管理器拒位图)。
    wm_class: Atom,
}

impl Atoms {
    fn intern(conn: &RustConnection) -> anyhow::Result<Self> {
        let one = |n: &[u8]| -> anyhow::Result<Atom> {
            Ok(conn.intern_atom(false, n)?.reply()?.atom)
        };
        Ok(Self {
            clipboard: one(b"CLIPBOARD")?,
            targets: one(b"TARGETS")?,
            utf8: one(b"UTF8_STRING")?,
            string: one(b"STRING")?,
            text: one(b"TEXT")?,
            text_plain: one(b"text/plain")?,
            png: one(b"image/png")?,
            uri_list: one(b"text/uri-list")?,
            copied_files: one(b"x-special/gnome-copied-files")?,
            prop: one(b"MTDSS_CLIP_DATA")?,
            wm_class: one(b"WM_CLASS")?,
        })
    }

    /// 原子名 → id(clip_parse 的 `&'static str` 原子名域;未知 = None)。
    /// text/plain 为写回 serve 兼容别名(评审 minor#3;捕获偏好序不含,
    /// 此处仅供 serve 面 TARGETS 表/直讨译名)。
    fn atom_for(&self, name: &str) -> Option<Atom> {
        match name {
            cp::T_COPIED_FILES => Some(self.copied_files),
            cp::T_URI_LIST => Some(self.uri_list),
            cp::T_PNG => Some(self.png),
            cp::T_UTF8 => Some(self.utf8),
            cp::T_STRING => Some(self.string),
            cp::T_TEXT => Some(self.text),
            cp::T_TEXT_PLAIN => Some(self.text_plain),
            _ => None,
        }
    }

    /// id → 原子名(get_atom_name 服务面;失败 = None = 拒应答)。
    fn atom_name_of(&self, conn: &RustConnection, atom: Atom) -> Option<String> {
        let reply = conn.get_atom_name(atom).ok()?.reply().ok()?;
        Some(String::from_utf8_lossy(&reply.name).into_owned())
    }
}

/// 'v' 键的 keycode 表(get_keyboard_mapping 直驱;单键多布局命中可多
/// 个,逐个 grab)。keysym 0x0076 = ASCII 'v'。
fn find_v_keycodes(conn: &RustConnection) -> anyhow::Result<Vec<Keycode>> {
    let setup = conn.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    if max < min {
        return Ok(Vec::new());
    }
    let count = max - min + 1;
    let reply = conn.get_keyboard_mapping(min, count)?.reply()?;
    let per = reply.keysyms_per_keycode.max(1) as usize;
    let mut out = Vec::new();
    for i in 0..count as usize {
        let Some(sy) = reply.keysyms.get(i * per..(i * per) + per) else {
            break;
        };
        if sy.contains(&V_KEYSYM) {
            out.push(min + i as Keycode);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 泵线程状态与主循环
// ---------------------------------------------------------------------------

/// 在途捕获读(去抖单槽):TARGETS → 数据两相;遇新属主事件整槽置换
/// (latest-wins),迟到旧应答以 target 归属守卫耗散丢弃(见
/// `expected_reply_target`)。
struct PendingRead {
    /// 读序目标属主(诊断域;应答归属守卫走 target 相位校验,T8 评审
    /// Important——SelectionNotify 无 owner 字段可校)。
    #[allow(dead_code)]
    owner: Window,
    phase: Phase,
    /// 偏好序(TARGETS 应答后装配;[idx] = 在途请求)。
    queue: Vec<(cp::TargetKind, &'static str)>,
    idx: usize,
    started: Instant,
}

enum Phase {
    /// 已 ConvertSelection(TARGETS),等原子名表应答。
    WaitTargets,
    /// 已 ConvertSelection(数据),等载荷应答。
    WaitData,
}

/// 泵线程上下文(单线程亲和物:conn/rx/回声表/在途槽全在本线程)。
struct ClipCtx {
    conn: RustConnection,
    rx: Receiver<ClipCmd>,
    state: Arc<DaemonState>,
    rt: Handle,
    win: Window,
    atoms: Atoms,
    v_keycodes: Vec<Keycode>,
    /// 自动捕获开关(settings 权威初值;Listen 命令沿)。
    capture_enabled: bool,
    /// 自写回声表(内容键 = 条目 id;clipwin 16 深语义,echo_local 纯缝)。
    echo: SelfWrites<String>,
    /// 我们持有的 selection 载荷(own_with_payload 装填;SelectionClear
    /// 清空)。Some = 属主身份的应答原料。
    content: Option<ClipPayload>,
    pending: Option<PendingRead>,
}

/// 泵线程主体:装配 → 泵循环。任何装配失败按 Err 退(线程日志留痕,
/// daemon 照常跑:headless/无 X 桌面 = 本层 disabled,api 命令面通道已
/// 领走但泵亡,try_send 缓冲/满弃无害空转——T7 cmd 注同口径)。
fn clipx11_thread(
    state: Arc<DaemonState>,
    rt: Handle,
    rx: Receiver<ClipCmd>,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    // headless 降级(先于连接:无 DISPLAY 的服务机/CI 不发起 X 握手)
    let display = std::env::var("DISPLAY").ok();
    if !display_available(display.as_deref()) {
        tracing::warn!("无 DISPLAY,X11 剪贴板层降级停用(headless;捕获/写回/热键缺席)");
        return Ok(());
    }
    let (conn, screen) = x11rb::connect(None).context("X11 连接失败")?;
    let atoms = Atoms::intern(&conn).context("X 原子内省失败")?;
    let root = conn.setup().roots[screen].root;
    // 专属窗口(InputOnly 1x1,不进屏幕布局;selection 属主身份载体)
    let win = conn.generate_id()?;
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        win,
        root,
        -1,
        -1,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )?
    .check()
    .context("剪切板窗口创建失败")?;
    // XFixes 握手(4.0 含 SelectionNotify 全量)+ 三类事件订阅
    conn.xfixes_query_version(4, 0)?
        .reply()
        .context("XFixes 版本握手失败")?;
    let masks = xfixes::SelectionEventMask::from(u32::from(
        xfixes::SelectionEventMask::SET_SELECTION_OWNER,
    ) | u32::from(xfixes::SelectionEventMask::SELECTION_WINDOW_DESTROY)
        | u32::from(xfixes::SelectionEventMask::SELECTION_CLIENT_CLOSE));
    conn.xfixes_select_selection_input(win, atoms.clipboard, masks)?
        .check()
        .context("XFixes SelectionNotify 订阅失败")?;
    // Alt+Shift+V 热键(root grab;失败仅 warn,组合键被占是常态)。
    // 修饰变体四枚(评审 minor#4):精确基组 + NumLock(M2)/CapsLock
    // (LOCK)各组合——锁位开态下照常命中;不用 AnyModifier(劫持无辜
    // 组合)。变体逐个尽力 grab,部分被占不影响其余。
    let v_keycodes = find_v_keycodes(&conn)?;
    let grab_masks = [
        ModMask::M1 | ModMask::SHIFT,
        ModMask::M1 | ModMask::SHIFT | ModMask::M2,
        ModMask::M1 | ModMask::SHIFT | ModMask::LOCK,
        ModMask::M1 | ModMask::SHIFT | ModMask::M2 | ModMask::LOCK,
    ];
    let mut grab_ok = 0usize;
    for kc in &v_keycodes {
        for mask in grab_masks {
            if conn
                .grab_key(false, root, mask, *kc, GrabMode::ASYNC, GrabMode::ASYNC)?
                .check()
                .is_ok()
            {
                grab_ok += 1;
            }
        }
    }
    if grab_ok == 0 {
        tracing::warn!("Alt+Shift+V 热键抢占失败(组合键可能被其他程序占用;热键缺席不拦捕获)");
    } else {
        tracing::info!(keycodes = v_keycodes.len(), grabbed = grab_ok, "Alt+Shift+V 热键已挂");
    }
    conn.flush()?;
    tracing::info!(
        capture = state.clipboard_capture(),
        fuse = crate::clipboard::clipfuse::file_paste_available(),
        "X11 剪贴板层就绪"
    );

    let mut ctx = ClipCtx {
        conn,
        rx,
        state,
        rt,
        win,
        atoms,
        v_keycodes,
        capture_enabled: true, // 下面按 settings 权威翻正
        echo: SelfWrites::new(),
        content: None,
        pending: None,
    };
    ctx.capture_enabled = ctx.state.clipboard_capture();

    // 泵循环(clipwin 150ms 步进同款纪律,50ms 收紧——SelectionRequest
    // 应答时延面):命令缝空档轮询 → 事件排干 → 在途超时收口 → 冲刷。
    loop {
        // 命令缝(T7 七臂;通道断 = daemon 收尾,线程随进程退场)
        while let Ok(cmd) = ctx.rx.try_recv() {
            dispatch_cmd(&mut ctx, cmd);
        }
        while let Some(ev) = ctx.conn.poll_for_event()? {
            handle_event(&mut ctx, ev);
        }
        if let Some(p) = &ctx.pending {
            if p.started.elapsed() > PENDING_TIMEOUT {
                tracing::debug!("在途捕获读超时收口(属主可能已亡)");
                ctx.pending = None;
            }
        }
        ctx.conn.flush()?;
        std::thread::sleep(PUMP_INTERVAL);
    }
}

// ---------------------------------------------------------------------------
// 事件面(捕获读序 / 写回应答 / 热键)
// ---------------------------------------------------------------------------

/// 事件分派(XFixes 属主事件 / 应答 / 请求 / 清场 / 热键;余者丢弃——
/// 无默认窗过程对等物,X 连接上无关事件本就零订阅)。
fn handle_event(ctx: &mut ClipCtx, ev: Event) {
    match ev {
        Event::XfixesSelectionNotify(n) if n.selection == ctx.atoms.clipboard => {
            if n.subtype == xfixes::SelectionEvent::SET_SELECTION_OWNER {
                on_owner_changed(ctx, n.owner);
            } else {
                // 窗口销毁/客户端断开:属主消失面
                on_owner_gone(ctx);
            }
        }
        Event::SelectionNotify(n)
            if n.selection == ctx.atoms.clipboard && n.requestor == ctx.win =>
        {
            on_selection_reply(ctx, n.target, n.property);
        }
        Event::SelectionRequest(r)
            if r.selection == ctx.atoms.clipboard && r.owner == ctx.win =>
        {
            serve_selection_request(ctx, r);
        }
        Event::SelectionClear(c) if c.selection == ctx.atoms.clipboard && c.owner == ctx.win => {
            // 所有权被取代:载荷即时清空(内存面;后续读取归新属主)
            ctx.content = None;
        }
        Event::KeyPress(k) if ctx.v_keycodes.contains(&k.detail) => {
            // Alt+Shift+V(grab 精确修饰,事件即命中)→ 剪切板页
            // (fire-and-forget:后台 spawn ui,失败仅 warn——uilaunch 注)
            crate::uilaunch::open_clipboard_page();
        }
        _ => {}
    }
}

/// CLIPBOARD 属主变更(XFixes):自窗 = 自写回声吞;消失 = 清在途;他
/// 属主 ∧ 开关开 = 启动读取(去抖:在途槽整槽置换)。
fn on_owner_changed(ctx: &mut ClipCtx, owner: Window) {
    if owner == ctx.win {
        return; // 自写回声(自家 set_selection_owner 的回声事件)
    }
    if owner == x11rb::NONE {
        ctx.pending = None; // 所有权消失:无可捕获
        return;
    }
    if !ctx.capture_enabled {
        return; // 开关关:不启动读取(X11 无 seq 基线面,零动作即 clipwin
                // 「只推进基线」的对等)
    }
    start_capture(ctx, owner);
}

/// 属主消失(WINDOW_DESTROY/CLIENT_CLOSE):在途读作废(应答不再来)。
fn on_owner_gone(ctx: &mut ClipCtx) {
    if ctx.pending.is_some() {
        ctx.pending = None;
    }
}

/// 启动捕获读序第一步:ConvertSelection(TARGETS),槽 = WaitTargets。
fn start_capture(ctx: &mut ClipCtx, owner: Window) {
    let res = ctx.conn.convert_selection(
        ctx.win,
        ctx.atoms.clipboard,
        ctx.atoms.targets,
        ctx.atoms.prop,
        x11rb::CURRENT_TIME,
    );
    if let Err(err) = res {
        tracing::warn!(error = %err, "TARGETS 请求发送失败");
        return;
    }
    ctx.pending = Some(PendingRead {
        owner,
        phase: Phase::WaitTargets,
        queue: Vec::new(),
        idx: 0,
        started: Instant::now(),
    });
}

/// 迟到应答归属守卫核(纯;Connection 无关,单测钉死决策表):在途槽
/// 按相位期望的应答 target——WaitTargets 只认 targets 原子,WaitData 只
/// 认队首数据原子(X 协议:SelectionNotify 恒回显请求 target)。槽空
/// (去抖收口/读序完成后的残余)= None;WaitData 队首越界 = 不变量破
/// (防御 None,调用方按丢弃面处理)。
fn expected_reply_target(atoms: &Atoms, pending: Option<&PendingRead>) -> Option<Atom> {
    let pending = pending?;
    match pending.phase {
        Phase::WaitTargets => Some(atoms.targets),
        Phase::WaitData => pending
            .queue
            .get(pending.idx)
            .and_then(|(_, name)| atoms.atom_for(name)),
    }
}

/// ConvertSelection 应答落件(自窗属性):WaitTargets = 装配偏好序发数
/// 据请求;WaitData = 产条目提交(落空前进偏好序)。property=None =
/// 属主拒答/目标缺席,前进偏好序。
///
/// **迟到应答归属守卫**(T8 评审 Important):槽被新属主读序置换后,旧
/// 代应答仍会到达(requestor 恒自窗,selection/requestor 双守卫分不出
/// 代际)——按相位校验 `n.target`(X 协议:应答恒回显请求 target;
/// WaitTargets 只认 targets 原子,WaitData 只认队首数据原子)不匹配即
/// 整封耗散丢弃(槽原位不动)。否则旧属主的数据应答会落进新读序的
/// WaitData 相位 = 捕获**旧属主内容**(违反 latest-wins;Klipper 类高
/// 频抢属主时窗口真实)。残窗(同 target 跨代重叠,如两代队首同为
/// UTF8_STRING)窄于相位错配窗且自愈(新代应答随后照常落件入板),
/// 面台账。
fn on_selection_reply(ctx: &mut ClipCtx, target: Atom, property: Atom) {
    // 归属守卫先行(槽空/不匹配 = 旧代残余,耗散丢弃,槽不消费)
    let Some(expected) = expected_reply_target(&ctx.atoms, ctx.pending.as_ref()) else {
        return; // 槽空:去抖收口/读序完成后的残余迟到应答,耗散丢弃
    };
    if target != expected {
        tracing::debug!(target, expected, "迟到旧代应答(target 不匹配),耗散丢弃");
        return; // 槽原位不动:新读序不被旧代应答扰动(latest-wins)
    }
    let Some(mut pending) = ctx.pending.take() else {
        return; // 守卫已保证有槽(防御臂)
    };
    if property == x11rb::NONE {
        advance_preference(ctx, pending);
        return;
    }
    let data = match read_property(&ctx.conn, ctx.win, property) {
        Ok(d) => d,
        Err(err) => {
            tracing::warn!(error = %err, "属性读取失败,前进偏好序");
            advance_preference(ctx, pending);
            return;
        }
    };
    match &pending.phase {
        Phase::WaitTargets => {
            let names = parse_atom_names(&ctx.conn, &ctx.atoms, &data);
            let queue = cp::target_preference(&names);
            if queue.is_empty() {
                tracing::debug!("TARGETS 无可捕偏好(无文件/位图/文字原子)");
                return; // 槽已清,读序收口
            }
            pending.queue = queue;
            pending.phase = Phase::WaitData;
            issue_data_request(ctx, pending);
        }
        Phase::WaitData => {
            let (kind, target) = pending.queue[pending.idx];
            match build_entry_from_data(ctx, kind, target, &data) {
                Some(entry) => commit_capture(ctx, entry),
                None => advance_preference(ctx, pending),
            }
        }
    }
}

/// 前进偏好序(idx+1 → 数据请求;耗尽 = 读序收口,无可捕获)。
fn advance_preference(ctx: &mut ClipCtx, mut pending: PendingRead) {
    pending.idx += 1;
    if pending.idx >= pending.queue.len() {
        tracing::debug!("偏好序耗尽:无可捕获内容");
        return; // 槽已清
    }
    issue_data_request(ctx, pending);
}

/// 发数据请求(queue[idx];槽回装 WaitData)。
fn issue_data_request(ctx: &mut ClipCtx, mut pending: PendingRead) {
    let (_, target) = pending.queue[pending.idx];
    let Some(atom) = ctx.atoms.atom_for(target) else {
        return; // 偏好序原子恒在 intern 表(构造面保证);防御臂
    };
    if let Err(err) = ctx.conn.convert_selection(
        ctx.win,
        ctx.atoms.clipboard,
        atom,
        ctx.atoms.prop,
        x11rb::CURRENT_TIME,
    ) {
        tracing::warn!(target, error = %err, "数据请求发送失败");
        return; // 槽已清,读序收口
    }
    pending.started = Instant::now();
    ctx.pending = Some(pending);
}

/// 属性全量读取(GetProperty 循环;32-bit 单位寻址,首块 PROP_CHUNK 足
/// 承本域载荷)。读失败/中断面 = Err。T9 起签名 Connection 化(conn/win
/// 直传)——泵线程与一次性同步读(`read_snapshot_sync`)共用。
fn read_property(
    conn: &RustConnection,
    win: Window,
    property: Atom,
) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut offset = 0u32; // 32-bit 单位
    loop {
        let reply = conn
            .get_property(false, win, property, AtomEnum::ANY, offset, PROP_CHUNK)?
            .reply()?;
        if reply.value.is_empty() {
            break;
        }
        out.extend_from_slice(&reply.value);
        if reply.bytes_after == 0 {
            break;
        }
        let done = out.len() as u32;
        if !done.is_multiple_of(4) {
            // 32-bit 单位寻址下的不成整单位中断(现实服务器不产生):
            // 保守截断不误拼
            break;
        }
        offset = done / 4;
    }
    Ok(out)
}

/// TARGETS 应答原子名表(format 32 值 = 原子 id 序,按连接字节序译;
/// 译名失败/id=0 跳过)。T9 起签名 Connection 化,两调用面共用。
fn parse_atom_names(conn: &RustConnection, atoms: &Atoms, data: &[u8]) -> Vec<String> {
    let le = conn.setup().image_byte_order == xproto::ImageOrder::LSB_FIRST;
    let (chunks, _rest) = data.as_chunks::<4>();
    chunks
        .iter()
        .map(|c| {
            if le {
                u32::from_le_bytes(*c)
            } else {
                u32::from_be_bytes(*c)
            }
        })
        .filter(|&a| a != 0)
        .filter_map(|a| atoms.atom_name_of(conn, a))
        .collect()
}

/// 应答字节 → 条目(files:copy 门 + 本挂载回声过滤 → build_files_entry;
/// image:PNG→DIB → build_image_entry;text:UTF-8 → build_text_entry)。
/// None = 无可捕获(cut 门/剔空/超帽/解不开——前进偏好序)。
fn build_entry_from_data(
    ctx: &ClipCtx,
    kind: cp::TargetKind,
    target: &'static str,
    data: &[u8],
) -> Option<ClipEntry> {
    let device = ctx.state.self_device_id().unwrap_or_default();
    let store = ctx.state.clipboard();
    let now = capture::now_ms();
    match kind {
        cp::TargetKind::Text => {
            let text = String::from_utf8_lossy(data);
            if text.is_empty() {
                return None; // 空串无捕获语义(clipwin read_text_wide 同口径)
            }
            build_text_entry(&device, &text, now)
        }
        cp::TargetKind::Image => {
            let dib = cp::png_to_dib(data)?;
            crate::clipboard::capture::build_image_entry(&store, &device, dib, now)
        }
        cp::TargetKind::Files => {
            let body = String::from_utf8_lossy(data);
            let paths: Vec<PathBuf> = if target == cp::T_COPIED_FILES {
                let uris = cp::parse_copied_files(&body)?;
                uris.iter().filter_map(|u| cp::file_uri_to_path(u)).collect()
            } else {
                cp::uri_list_paths(&body)
            };
            let fuse_root = ctx.state.home().join("clipfuse");
            let paths = filter_fuse_echo(paths, &fuse_root)?;
            build_files_entry(&store, &device, &paths, now)
        }
    }
}

/// 捕获提交(回声表先吞,再走共享管线):echo 命中 = 他方管理器转写同
/// 内容,吞掉不翻时刻;未命中 = `capture::capture_commit`(远端回声抑制
/// → upsert → 记账 → 变更通知四连)。
fn commit_capture(ctx: &mut ClipCtx, entry: ClipEntry) {
    if ctx.echo.contains(&entry.id) {
        tracing::debug!(id = %entry.id, "捕获命中自写回声表,吞(不翻时刻)");
        return;
    }
    capture::capture_commit(&ctx.state, &ctx.rt, entry);
}

// ---------------------------------------------------------------------------
// 写回面(SelectionRequest 应答服务 + 命令臂)
// ---------------------------------------------------------------------------

/// WM_CLASS 双串(res_name\0class\0 合读)是否命中文件管理器名册
/// (纯函数,单测钉面;GNOME/主流 FM 覆盖;大小写内归一)。
fn wm_class_indicates_file_manager(class: &str) -> bool {
    const FILE_MANAGER_CLASSES: &[&str] = &[
        "nautilus", "nemo", "dolphin", "thunar", "pcmanfm", "dde-file-manager",
    ];
    let lowered = class.to_ascii_lowercase();
    FILE_MANAGER_CLASSES.iter().any(|c| lowered.contains(c))
}

/// 请求方是否文件管理器(R2 实机修,L7 用户裁定「位图不需要在资源管理
/// 粘贴/不自动保存成文件」):GNOME/主流 FM 的 Nautilus 原生支持把
/// image/png 粘贴落成「Pasted image N.png」文件——位图条目对 FM 拒答
/// 位图靶(TARGETS 表亦滤),粘贴动作随之禁用;图片/文本编辑器等其余
/// 请求方不受影响。判定 = 请求方窗口 WM_CLASS(res_name\0class\0,双串
/// 任一命中;读不到 = 非文件管理器,放行)。
fn requestor_is_file_manager(ctx: &ClipCtx, requestor: xproto::Window) -> bool {
    let Ok(r) = ctx
        .conn
        .get_property(false, requestor, ctx.atoms.wm_class, AtomEnum::ANY, 0, 256)
    else {
        return false;
    };
    let Ok(reply) = r.reply() else {
        return false;
    };
    let class = String::from_utf8_lossy(&reply.value).to_ascii_lowercase();
    wm_class_indicates_file_manager(&class)
}

/// SelectionRequest 应答(TARGETS = 声明原子表;数据 target = 载荷字节;
/// 未知/超最大请求 = 拒应答 property=None——粘贴端得空不悬挂)。载荷槽
/// 空(清场后迟到请求)= 拒应答。
fn serve_selection_request(ctx: &mut ClipCtx, r: xproto::SelectionRequestEvent) {
    let Some(payload) = ctx.content.clone() else {
        refuse_selection(ctx, &r);
        return;
    };
    // L7 用户裁定:文件管理器请求方对位图条目不可见位图靶(TARGETS 滤
    // 除 + 直讨拒答)——FM 粘贴位图 = 自动落「Pasted image.png」文件,
    // 用户钦定不要该能力;文件/文字条目不受影响(FM 粘贴=真语义)。
    let fm_blocks_image = matches!(payload, ClipPayload::Png(_)) && requestor_is_file_manager(ctx, r.requestor);
    if r.target == ctx.atoms.targets {
        // TARGETS:载荷可服务原子的 id 表(format 32,ATOM 类型)
        let ids: Vec<u32> = payload
            .serveable_targets()
            .iter()
            .filter(|n| !fm_blocks_image || **n != cp::T_PNG)
            .filter_map(|n| ctx.atoms.atom_for(n))
            .collect();
        let ok = ctx
            .conn
            .change_property32(PropMode::REPLACE, r.requestor, r.property, AtomEnum::ATOM, &ids)
            .is_ok();
        finish_selection(ctx, &r, ok);
        return;
    }
    let Some(name) = ctx.atoms.atom_name_of(&ctx.conn, r.target) else {
        refuse_selection(ctx, &r);
        return;
    };
    if fm_blocks_image && name == cp::T_PNG {
        tracing::debug!(requestor = r.requestor, "文件管理器请求位图靶,拒答(L7 裁定:位图不在 FM 粘贴)");
        refuse_selection(ctx, &r);
        return;
    }
    let Some(bytes) = payload.data_for_target(&name) else {
        refuse_selection(ctx, &r);
        return;
    };
    // 超最大请求(X 大请求上限;16MiB 级以上):拒应答
    if bytes.len() > ctx.conn.maximum_request_bytes() {
        tracing::warn!(target = %name, len = bytes.len(), "载荷超最大请求,拒应答");
        refuse_selection(ctx, &r);
        return;
    }
    let ok = ctx
        .conn
        .change_property8(PropMode::REPLACE, r.requestor, r.property, r.target, &bytes)
        .is_ok();
    finish_selection(ctx, &r, ok);
}

/// 应答收口:属性就位(或拒答置 None)+ SelectionNotify 回请求方。
/// 核心 SelectionNotify 事件序列化面 24 字节(X 协议尾部 8 字节未用),
/// 补零到 32 字节事件帧后 SendEvent。
fn finish_selection(ctx: &ClipCtx, r: &xproto::SelectionRequestEvent, ok: bool) {
    let notify = xproto::SelectionNotifyEvent {
        response_type: xproto::SELECTION_NOTIFY_EVENT,
        sequence: 0,
        time: r.time,
        requestor: r.requestor,
        selection: r.selection,
        target: r.target,
        property: if ok { r.property } else { x11rb::NONE },
    };
    let payload = notify.serialize();
    let mut wire = [0u8; 32];
    wire[..payload.as_ref().len()].copy_from_slice(payload.as_ref());
    if let Err(err) = ctx
        .conn
        .send_event(false, r.requestor, xproto::EventMask::NO_EVENT, wire)
    {
        tracing::warn!(error = %err, "SelectionNotify 发送失败");
    }
}

/// 拒应答(未知 target / 载荷槽空 / 超窗)。
fn refuse_selection(ctx: &mut ClipCtx, r: &xproto::SelectionRequestEvent) {
    finish_selection(ctx, r, false);
}

/// 命令缝分派(泵循环空档逐条;T7 七臂中 Windows 专属壳面外的全量消费
/// ——Listen/SetText/SetImage/SetDeferredFiles/ArmShellDirect/PasteBack)。
fn dispatch_cmd(ctx: &mut ClipCtx, cmd: ClipCmd) {
    match cmd {
        ClipCmd::Listen { on } => {
            if ctx.capture_enabled != on {
                ctx.capture_enabled = on;
                tracing::info!(on, "X11 剪贴板自动捕获开关沿");
            }
        }
        ClipCmd::SetText(text) => {
            let echo_id = crate::clipboard::text_entry_id(&text);
            if own_with_payload(ctx, ClipPayload::Text(text)) {
                ctx.echo.remember(echo_id);
                tracing::debug!("剪切板确认:文字已写 X11 剪贴板(成为属主)");
            }
        }
        ClipCmd::SetImage(dib) => match cp::dib_to_png(&dib) {
            Some(png) => {
                let echo_id = crate::clipboard::image_entry_id(&dib);
                if own_with_payload(ctx, ClipPayload::Png(png)) {
                    ctx.echo.remember(echo_id);
                    tracing::info!(n = dib.len(), "位图条目已写回 X11 剪贴板(image/png)");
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
        // T11 单次读板(Linux 无此缝面):system_files 读面走活动层同步
        // 读(clipwayland 直驱),命令缝无此需求——弃置应答端 = api 臂
        // 立即按「读不可用」空表收口(穷尽臂,不出现在 Linux 实际发送面)。
        ClipCmd::ReadBoardFiles(_) => {}
    }
}

/// 载荷写回(set_selection_owner 持有;我们成属主直到被取代):成功 =
/// true(回声表记账面)。失败仅 warn(命令面 best-effort,同 clipwin)。
fn own_with_payload(ctx: &mut ClipCtx, payload: ClipPayload) -> bool {
    let res = ctx
        .conn
        .set_selection_owner(ctx.win, ctx.atoms.clipboard, x11rb::CURRENT_TIME);
    match res {
        Ok(cookie) => match cookie.check() {
            Ok(()) => {
                ctx.content = Some(payload);
                true
            }
            Err(err) => {
                tracing::warn!(error = %err, "set_selection_owner 被拒,写回失败");
                false
            }
        },
        Err(err) => {
            tracing::warn!(error = %err, "set_selection_owner 发送失败,写回失败");
            false
        }
    }
}

/// 文件条目写回(SetDeferredFiles;spec 写入语义):本机源 = 真实本地
/// 路径即刻 URIs(存在性过滤,全缺席 = 不接管现行板);远端源 = FUSE
/// 按需挂载 → 挂载路径 URIs;退路门缺席 / 挂载拒 = **文件拒入板 +
/// toast**(文字照常语义——本命令恒文件臂,文字不在此通道)。
fn write_files_entry(ctx: &mut ClipCtx, entry_id: &str) {
    let Some(entry) = ctx.state.clipboard().get(entry_id) else {
        tracing::warn!(id = %entry_id, "文件条目已不在,写回跳过");
        return;
    };
    let self_dev = ctx.state.self_device_id().unwrap_or_default();
    let is_local =
        entry.origin_device == "local" || entry.origin_device == self_dev;
    let uris: Vec<String> = if is_local {
        let existing: Vec<&ClipFile> = entry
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
            .map(|f| cp::path_to_file_uri(Path::new(&f.path)))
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
    if own_with_payload(ctx, ClipPayload::Files(uris)) {
        ctx.echo.remember(echo_id);
        tracing::info!(id = %entry_id, "文件条目已写回 X11 剪贴板(file:// URIs)");
    }
}

/// 直接壳写回(ArmShellDirect;R4d Synshu Ctrl=C 零条目形态):本机源 =
/// 存在性过滤写真 URIs(clipwin 本机旁路同语义;回声键 = 现读元数据铸
/// 的条目 id——捕获面产得同 id 命中即吞);远端源 = Linux 无传输窗流程
/// (R3 是 Windows 形态)且 direct 壳不经 store 无挂载底座,拒绝 + toast。
fn write_local_files(
    ctx: &mut ClipCtx,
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
    let mut metas: Vec<ClipFile> = Vec::with_capacity(files.len());
    for f in files {
        let p = PathBuf::from(&f.path);
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        uris.push(cp::path_to_file_uri(&p));
        metas.push(ClipFile {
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
    if own_with_payload(ctx, ClipPayload::Files(uris)) {
        ctx.echo.remember(echo_id);
        tracing::info!(n = metas.len(), "本机直接壳已写真 URIs(Synshu 复制,零条目)");
    }
}

/// 粘贴回写(PasteBack;Linux ui 无传输窗流程,到达面 = 既有本机落盘
/// 回写):属主仍是我(剪切板未翻动)才写——回写意图绑定在场内容,被
/// 翻动 = 用户现行内容优先整笔跳过(Windows 恰配 pending 壳守卫的对等
/// 面);文件存在性过滤写真 URIs,回写后 = 原生本地粘贴(多次粘贴面)。
fn write_paste_back(
    ctx: &mut ClipCtx,
    expected_id: &str,
    files: &[crate::clipboard::cmd::ClipShellFile],
) {
    let owner_ok = ctx
        .conn
        .get_selection_owner(ctx.atoms.clipboard)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.owner == ctx.win)
        .unwrap_or(false);
    if !owner_ok {
        tracing::info!(id = %expected_id, "粘贴回写跳过:剪切板已翻动(非我属主),不覆写现行内容");
        return;
    }
    let self_dev = ctx.state.self_device_id().unwrap_or_default();
    write_local_files(ctx, &self_dev, files);
}

/// 文件修改时刻 → Unix 毫秒(缺省 0;capture::build_files_entry 同口径)。
fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 一次性同步读(V4-3 T9 capture_now 的 X11/桥模式读取面)
// ---------------------------------------------------------------------------

/// 当前系统剪切板一次性同步读(V4-3 T9;api `clipboard.capture_now` 经
/// clipwayland 活动层分派消费):**独立临时连接 + 自窗**做 TARGETS →
/// 偏好序数据两相,产 [`super::clipwayland::SystemClipboardSnapshot`]
/// 三臂并集(files copy 门/uri-list → image/png → text 族)——不扰动泵
/// 线程的在途读槽/去抖状态。臂读取失败尽力跳过;无属主/拒答 TARGETS =
/// 空快照 Ok(调用方「无可导入」);连接/超时 = Err(明确词面)。
/// XWayland 桥模式同走本面(DISPLAY 即 XWayland)。
pub(crate) fn read_snapshot_sync(
) -> anyhow::Result<super::clipwayland::SystemClipboardSnapshot> {
    use anyhow::Context as _;
    let empty = || super::clipwayland::SystemClipboardSnapshot {
        files: Vec::new(),
        png: None,
        text: None,
        mimes: Vec::new(),
    };
    let (conn, screen) = x11rb::connect(None).context("X11 连接失败(桥/X11 模式读取)")?;
    let atoms = Atoms::intern(&conn)?;
    let root = conn.setup().roots[screen].root;
    // 一次性读窗(InputOnly 1x1;与泵窗互不相干)
    let win = conn.generate_id()?;
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        win,
        root,
        -1,
        -1,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )?
    .check()
    .context("剪切板窗口创建失败")?;
    // 无属主 = 板为空,空快照 Ok(连 TARGETS 都不必问)
    let owner = conn
        .get_selection_owner(atoms.clipboard)?
        .reply()
        .map(|r| r.owner)
        .unwrap_or(x11rb::NONE);
    if owner == x11rb::NONE {
        return Ok(empty());
    }
    let deadline = std::time::Instant::now() + ONESHOT_TIMEOUT;
    // TARGETS 两相:原子名表 → 偏好装配三臂读取计划
    let names = match oneshot_read_target(&conn, &atoms, win, atoms.targets, deadline)? {
        Some(bytes) => parse_atom_names(&conn, &atoms, &bytes),
        None => return Ok(empty()), // 属主拒答 TARGETS = 无可声明
    };
    let has = |n: &str| names.iter().any(|x| x == n);
    let mut snap = super::clipwayland::SystemClipboardSnapshot {
        files: Vec::new(),
        png: None,
        text: None,
        mimes: names.clone(),
    };
    // files 臂:gnome-copied-files(copy 门)先,uri-list 兜底
    if has(cp::T_COPIED_FILES) {
        if let Some(atom) = atoms.atom_for(cp::T_COPIED_FILES) {
            if let Some(bytes) = oneshot_read_target(&conn, &atoms, win, atom, deadline)? {
                let body = String::from_utf8_lossy(&bytes);
                if let Some(uris) = cp::parse_copied_files(&body) {
                    snap.files = uris
                        .iter()
                        .filter_map(|u| cp::file_uri_to_path(u))
                        .collect();
                }
            }
        }
    }
    if snap.files.is_empty() && has(cp::T_URI_LIST) {
        if let Some(atom) = atoms.atom_for(cp::T_URI_LIST) {
            if let Some(bytes) = oneshot_read_target(&conn, &atoms, win, atom, deadline)? {
                snap.files = cp::uri_list_paths(&String::from_utf8_lossy(&bytes));
            }
        }
    }
    // 位图臂
    if has(cp::T_PNG) {
        if let Some(atom) = atoms.atom_for(cp::T_PNG) {
            snap.png = oneshot_read_target(&conn, &atoms, win, atom, deadline)?;
        }
    }
    // 文字臂(族内取首个在场;空串不落)
    for target in [cp::T_UTF8, cp::T_STRING, cp::T_TEXT] {
        if !has(target) {
            continue;
        }
        let Some(atom) = atoms.atom_for(target) else {
            continue;
        };
        if let Some(bytes) = oneshot_read_target(&conn, &atoms, win, atom, deadline)? {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if !text.is_empty() {
                snap.text = Some(text);
            }
            break;
        }
    }
    Ok(snap)
}

/// 一次性单 target 读(ConvertSelection → 轮询 SelectionNotify → 属性
/// 读尽):`Ok(None)` = 属主拒答(property=None,目标缺席);`Ok(Some)`
/// = 载荷字节;超时 = Err(属主沉默面)。事件守卫同泵线程(selection/
/// requestor/target 三元;本连接零无关订阅,守卫属防御面)。
fn oneshot_read_target(
    conn: &RustConnection,
    atoms: &Atoms,
    win: Window,
    target: Atom,
    deadline: std::time::Instant,
) -> anyhow::Result<Option<Vec<u8>>> {
    conn.convert_selection(
        win,
        atoms.clipboard,
        target,
        atoms.prop,
        x11rb::CURRENT_TIME,
    )?;
    while std::time::Instant::now() < deadline {
        while let Some(ev) = conn.poll_for_event()? {
            if let Event::SelectionNotify(n) = ev {
                if n.selection != atoms.clipboard
                    || n.requestor != win
                    || n.target != target
                {
                    continue; // 防御守卫(本连接应只有本读序的应答)
                }
                if n.property == x11rb::NONE {
                    return Ok(None);
                }
                return read_property(conn, win, n.property).map(Some);
            }
        }
        conn.flush()?;
        std::thread::sleep(Duration::from_millis(10));
    }
    anyhow::bail!("X11 读取超时(属主沉默;{}s 窗)", ONESHOT_TIMEOUT.as_secs_f32())
}

// ---------------------------------------------------------------------------
// 内联单测(纯缝;WSL/CI ubuntu 直跑)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::{
        cp, display_available, expected_reply_target, filter_fuse_echo,
        wm_class_indicates_file_manager, Atoms, PendingRead, Phase,
    };
    use std::path::{Path, PathBuf};

    /// R2 实机修(L7 用户裁定「位图不在文件管理器粘贴」)钉面:WM_CLASS
    /// 名册命中矩阵——GNOME Nautilus 双串(res/class)命中;主流 FM 命
    /// 中;编辑器/浏览器/终端不命中;大小写归一。
    #[test]
    fn file_manager_class_matrix() {
        assert!(wm_class_indicates_file_manager("nautilus\0org.gnome.nautilus\0"), "GNOME Files");
        assert!(wm_class_indicates_file_manager("Nemo\0nemo\0"));
        assert!(wm_class_indicates_file_manager("dolphin\0dolphin\0"), "KDE");
        assert!(wm_class_indicates_file_manager("Thunar\0Thunar\0"), "XFCE");
        assert!(wm_class_indicates_file_manager("dde-file-manager\0dde-file-manager\0"), "深度");
        assert!(!wm_class_indicates_file_manager("org.gnome.TextEditor\0org.gnome.TextEditor\0"), "编辑器放行");
        assert!(!wm_class_indicates_file_manager("firefox\0Navigator\0"), "浏览器放行");
        assert!(!wm_class_indicates_file_manager("gnome-terminal-server\0gnome-terminal-server\0"), "终端放行");
        assert!(!wm_class_indicates_file_manager(""), "空类放行");
    }

    /// 迟到应答归属守卫决策表(T8 评审 Important 对抗性单测):槽被新
    /// 属主读序置换后,旧代应答按 target 相位校验——相位错配整封耗散丢
    /// 弃、槽不消费(latest-wins);匹配面照常通过。Connection 无关纯核
    /// (x11rb Atom = u32,测试内直造 Atoms/PendingRead)。
    #[test]
    fn late_reply_target_guard_matrix() {
        let atoms = Atoms {
            clipboard: 9,
            targets: 1,
            utf8: 2,
            string: 3,
            text: 4,
            text_plain: 10,
            png: 5,
            uri_list: 6,
            copied_files: 7,
            prop: 8,
            wm_class: 11,
        };
        let slot = |phase, queue, idx| PendingRead {
            owner: 0,
            phase,
            queue,
            idx,
            started: std::time::Instant::now(),
        };
        // 槽空(去抖收口/读序完成后残余)→ None = 耗散丢弃
        assert_eq!(expected_reply_target(&atoms, None), None);
        // WaitTargets 相位:只认 targets 原子(1)
        let wait_targets = slot(Phase::WaitTargets, Vec::new(), 0);
        assert_eq!(
            expected_reply_target(&atoms, Some(&wait_targets)),
            Some(1),
            "TARGETS 相位只认 targets 原子"
        );
        // WaitData idx0:只认队首数据原子(utf8=2)
        let wait_data0 = slot(
            Phase::WaitData,
            vec![
                (cp::TargetKind::Text, "UTF8_STRING"),
                (cp::TargetKind::Image, "image/png"),
            ],
            0,
        );
        assert_eq!(
            expected_reply_target(&atoms, Some(&wait_data0)),
            Some(2),
            "WaitData 只认队首数据原子"
        );
        // **对抗面(置换后迟到旧应答不消费)**:新属主读序已进 WaitData,
        // 旧代 TARGETS 应答(target=1)与旧代异 target 数据应答(target=
        // png=5)皆不匹配期望 → 调用方整封丢弃,槽不被 take(否则旧属主
        // 数据落进新读序 = 捕获陈旧内容,违反 latest-wins)
        assert_ne!(
            expected_reply_target(&atoms, Some(&wait_data0)),
            Some(1),
            "旧代 TARGETS 应答不得落进新读序 WaitData 相位"
        );
        assert_ne!(
            expected_reply_target(&atoms, Some(&wait_data0)),
            Some(5),
            "旧代异 target 数据应答不得被新读序消费"
        );
        // 前进 idx1 后期望随队首推进(png=5)
        let mut wait_data1 = wait_data0;
        wait_data1.idx = 1;
        assert_eq!(
            expected_reply_target(&atoms, Some(&wait_data1)),
            Some(5),
            "偏好序前进后期望随队首推进"
        );
        // 防御臂:idx 越界(不变量破)→ None = 丢弃面
        wait_data1.idx = 9;
        assert_eq!(expected_reply_target(&atoms, Some(&wait_data1)), None);
    }

    /// headless 探测(brief Step 3 钉面):DISPLAY 缺席/空 = 降级,在值
    /// = 可用。
    #[test]
    fn display_probe_matrix() {
        assert!(!display_available(None), "缺席 = 降级");
        assert!(!display_available(Some("")), "空串 = 降级");
        assert!(display_available(Some(":0")));
        assert!(display_available(Some(":99")));
    }

    // PNG↔DIB 归一往返单测随 T8→T10 上移住 clip_parse(三平台共用域)。

    /// 自挂载回声过滤:全挂载路径 = 不捕(自写回声);混合 = 剔挂载继续
    /// ;剔空 = None;空表 = None。
    #[test]
    fn fuse_echo_filter_matrix() {
        let root = Path::new("/home/u/.mtdss/clipfuse");
        let m1 = root.join("abc/file1.bin");
        let m2 = root.join("abc/sub/file2.txt");
        let real = PathBuf::from("/home/u/文档/real.txt");
        // 全挂载:None(整批吞)
        assert_eq!(filter_fuse_echo(vec![m1.clone(), m2.clone()], root), None);
        // 混合:剔挂载留真实
        assert_eq!(
            filter_fuse_echo(vec![m1.clone(), real.clone()], root),
            Some(vec![real.clone()])
        );
        // 挂载根前缀相似但越界(clipfusezz)不误吞
        let near = PathBuf::from("/home/u/.mtdss/clipfusezz/x.txt");
        assert_eq!(
            filter_fuse_echo(vec![near.clone()], root),
            Some(vec![near]),
            "starts_with 面不吞相似前缀目录"
        );
        // 空表 = None
        assert_eq!(filter_fuse_echo(Vec::new(), root), None);
    }
}
