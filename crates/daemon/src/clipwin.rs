//! Windows 剪切板消息窗(V4-2 T9 消息窗本体 + T10 延迟渲染真体;R3
//! 粘贴传输窗口模型):WM_CLIPBOARDUPDATE 自动捕获 + seq 防回声 +
//! Alt+Shift+V 热键 + CF_HDROP 延迟渲染(WM_RENDERFORMAT 决策:本机
//! 秒答装配 / 远端唤起传输窗口 + 有界 ack 等待)。
//!
//! ## 线程模型(tray.rs 同款形态)
//!
//! 专属 std::thread 上注册窗口类、建 **message-only 窗**(HWND_MESSAGE
//! 父,不进屏幕布局)、挂监听与热键,再进 `MsgWaitForMultipleObjectsEx`
//! 泵循环——有消息立即泵干,无消息 ~150ms 超时让出;空档轮询命令缝
//! (T7 [`ClipCmd`] 接收端,`state.clip_cmd_take` 恰一次领走)。**全部
//! 阻塞 FFI 只在本线程**(OpenClipboard 的递增退避重试 ~1.1s 上界
//! [R3 捕获加固]、GetClipboardData 对他进程延迟渲染的等待、远端渲染臂
//! 的传输窗口 ack 有界等待 ≤5s [R3]),daemon 异步面零阻塞;与运行时
//! 的桥接只有 [`notify_changed`](变更通知三连经 `Handle::spawn` 投回
//! daemon 运行时——`broadcast_mutation` 内部 `tokio::spawn` 需上下文,
//! 泵线程没有,见该函数注)与远端臂的 ack block_on(同一句柄,有界)。
//! 线程存活期 = daemon 进程存活期:泵等待有 150ms 上界,不可能挂死收
//! 尾;无 quit 触发面(Task 9 无退出菜单挂钩),进程退出由 OS 连带回收
//! 消息队列与热键。
//!
//! ## 捕获语义(WM_CLIPBOARDUPDATE)
//!
//! 事件到达先取 `GetClipboardSequenceNumber` 为 event_seq,过纯缝
//! [`should_capture`] 四闸(同 seq 去重 / 自写回声 / capture 开关 /
//! 新 seq),未过闸只推进 `last_seq` 基线(开关关期间的系统变更不致
//! 开关翻开后倒灌);过闸读剪贴板:CF_HDROP 先(文件;DROPFILES 头 +
//! [`parse_hdrop_wide`] 纯缝解宽路径表),落空再 CF_UNICODETEXT(文字;
//! GlobalSize 预检免读超帽巨块),两落空 = 无可捕获只推进基线。产得
//! 条目经 T8 `build_*` → `store.upsert`(hash 去重/max-wins)→ 变更才
//! 走通知四连(note_dirty → broadcast_mutation → emit_changed →
//! autosync 入账,LocalCapture 豁免臂——与 api::clip_notify_changed 同
//! 形)。捕获的 origin/last device 用
//! `state.self_device_id()`(未登录空串,api make_newest 同口径)。
//!
//! 启动基线:监听挂上前取一次 seq 作 `last_seq`——daemon 启动不倒捕
//! 「启动前就在剪贴板里的旧内容」,只捕**此后**的变更。
//!
//! ## 防回声(seq 自写表)
//!
//! SetText / SetDeferredFiles 写系统剪贴板成功后把「写后 seq」记入有界
//! 自写表(最近 16 次,FIFO 逐出,[`SelfWrites`]);系统随后的
//! WM_CLIPBOARDUPDATE 携同 seq,过闸时命中即吞——自家写(copy 臂 /
//! autosync 自动写,同一 SetText/SetDeferred 入口)不回捕成
//! 「新复制」。表有界即可,命中不清除(16 深度远超人手速回声窗口)。
//!
//! ## 热键
//!
//! `RegisterHotKey(hwnd, 1, MOD_ALT|MOD_SHIFT|MOD_NOREPEAT, 'V')` →
//! WM_HOTKEY → `uilaunch::open_clipboard_page()`(镜像 --update-page 流:
//! 更新守卫 + ui 发现序 + `--clipboard-page` 参数)。注册失败仅 warn(
//! 组合键被他程序占用是常态,热键缺席不拦捕获)。Task 11 落 ui 侧参数
//! 接收端;现行 ui 构建对未知参数惰性——冷启动标记与单实例回调都只点名
//! `--update-page`(ui/src-tauri/src/lib.rs:39/54),带参二次启动仅
//! 唤起聚焦既有主窗。
//!
//! ## 剪贴板所有权不变量(写 owner / 读 NULL;延迟渲染的生命线)
//!
//! - **写路径(SetText / SetDeferredFiles)= 以本泵窗 hwnd 打开**:
//!   EmptyClipboard 后剪贴板属主 = 本窗——SetClipboardData 才有效
//!   (MSDN:NULL 属主下 EmptyClipboard 使属主置 NULL,SetClipboardData
//!   直接失败),且延迟渲染的投递面才成立:WM_RENDERFORMAT /
//!   WM_RENDERALLFORMATS / WM_DESTROYCLIPBOARD 全部投递给**剪贴板属主
//!   窗**,NULL 属主下 WM_RENDERFORMAT 无处可达,声明式壳结构性死
//!   (fix round 1,关键修订)。
//! - **读路径(WM_CLIPBOARDUPDATE)= NULL 打开**:读不改
//!   变属主、无所有权语义,只需进入剪贴板拿数据;以本窗打开反而会在
//!   关闭时短暂持有属主面,无收益。
//!
//! **真机验证点(冒烟前置,冒烟清单消费)**:①SetText 后他 App 可粘
//! (记事本 Ctrl+V 见文字);②SetDeferredFiles 后 Explorer Ctrl+V 触发
//! 本窗 WM_RENDERFORMAT(断点/日志证投递面——本不变量成立的直接证据)。
//!
//! ## 延迟渲染壳(R3 粘贴传输窗口模型)
//!
//! SetDeferredFiles:OpenClipboard(本窗 owner,见所有权不变量节)→
//! EmptyClipboard → `SetClipboardData(CF_HDROP, null)` = **延迟渲染声明**
//! (本窗成剪贴板属主,不携任何字节),entry_id 收进 `pending_deferred`
//! 单槽(重复声明整槽置换,陈旧 id 不滞留)。他进程 GetClipboardData(
//! CF_HDROP)时系统对本窗发 WM_RENDERFORMAT → [`render_deferred_files`]:
//! 按 entry_id 读 store 条目走 clipboard::render 决策核心——
//! - **本机条目**(origin_device = 自己):直读路径装配真 HDROP,即时
//!   秒答;槽**保留**(同壳多次渲染幂等,重复粘贴零成本,Explorer 逐
//!   格式查询各得真表);
//! - **远端条目**(R3 用户钦定的粘贴传输窗口模型):**渲染面零下载
//!   零落盘**——先 daemon 侧三层探测粘贴目标目录([`crate::clipboard::
//!   paste_target`],watchdog 线程 800ms 硬预算;失败 = 无退路,`!error`
//!   哨兵交窗口自退)→ 武装 ack 槽 → uilaunch 拉起 ui
//!   `--clipboard-transfer <entry_id>`(目标目录经 `MTDSS_CLIP_TARGET`
//!   环境变量携带)→ **有界 ≤5s 等 `clipboard.transfer_window_ack`** →
//!   恒回**空 HDROP**(Explorer 粘贴零文件、不悬挂)。真件下载由窗口
//!   驱动:`clipboard.transfer_start` 直落目标目录(既有下载引擎,冲突
//!   skip/overwrite 窗口面收口),窗口关 = transfer.cancel。**槽在远端
//!   臂消费**(一窗一「复制」;后续渲染请求/剪切板翻动不重弹——第二次
//!   WM_RENDERFORMAT 槽空静默空表)。超时/唤起失败 = 空表 + toast
//!   「粘贴传输窗口唤起失败」。
//! - 两消息开合纪律不同:WM_RENDERFORMAT 剪贴板已隐式打开直 Set;
//!   WM_RENDERALLFORMATS(窗销毁前补渲染)须自行 Open/Close,纪律面归
//!   [`set_hdrop_on_clipboard`];远端条目遇补渲染不开窗口流程(泵收尾
//!   路径,静默空表)。SET 后的 seq 同样入自写表(声明式写也触发回声
//!   事件)。写入前若是文件壳在场又被 SetText 清场(EmptyClipboard),
//!   pending 槽同步清空——壳没了 id 不滞留(渲染臂对缺席条目的空表 +
//!   toast 口径兜住幽灵 id)。
//!
//! ## 启动门(与托盘同门)
//!
//! `clipwin::start` 在 `Daemon::start_inner` 的 `if opts.tray` 块内调用
//! (托盘同款条件,**非**无条件):e2e 测试 daemon(opts 恒 tray:false)
//! 不得长消息窗/抢热键/**真写系统剪贴板**(SetText 会碰测试机的真实
//! 剪贴板——仓库纪律是测试零机器副作用,lib.rs 的
//! `#[cfg(not(test))]` 注册表清扫同款顾虑);生产 `--no-tray` 即 headless
//! 形态,交互面(托盘/热键/捕获窗)一并缺席——api 臂与 autosync 引擎的
//! 命令在通道缓冲/满弃,无害空转(T7 cmd 注)。
//!
//! ## 纯缝与测试布局(tray 先例的对照裁定)
//!
//! tray.rs 的做法:模块本体 `not(android/ios)` 门(桌面跨平台编译),
//! 纯函数不设门随 Linux CI 可测,FFI 体 `cfg(windows)` 门,窗口专属纯
//! 函数的测试 `#[cfg(all(test, windows))]` 内联;`tests/tray_logic.rs`
//! 是集成测试文件而非拆出的逻辑文件。本模块依控制器钉死形态整体
//! `#[cfg(windows)]`(剪贴板捕获本波仅 Windows),故纯缝
//! ([`should_capture`]/[`parse_hdrop_wide`]/[`SelfWrites`])随模块仅在
//! Windows 编译,测试内联 `#[cfg(all(test, windows))]`(brief 钉死形态)
//! ——Windows 主机跑,Linux CI 不编译本模块(依赖图零增,见任务交叉
//! 检查记录)。无 sibling `clipwin_logic.rs`:tray 无此拆分,镜像即不拆。

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::mpsc::Receiver;

use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::Foundation::{
    GetLastError, GlobalFree, HANDLE, HINSTANCE, HWND, SetLastError, LPARAM, LRESULT,
    WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
    RemoveClipboardFormatListener, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_NOREPEAT, MOD_SHIFT,
};
use windows_sys::Win32::UI::Shell::DROPFILES;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SetWindowsHookExW, WH_KEYBOARD_LL,
    CreateWindowExW, DefWindowProcW, DispatchMessageW, DestroyWindow, HWND_MESSAGE,
    MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx,
    PeekMessageW, PM_REMOVE, QS_ALLINPUT, RegisterClassW, TranslateMessage,
    WM_CLIPBOARDUPDATE, WM_HOTKEY, WM_RENDERALLFORMATS, WM_RENDERFORMAT,
    WNDCLASSW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

use crate::clipboard::capture::{build_files_entry, build_text_entry};
use crate::clipboard::cmd::{emit_changed, ClipCmd};
use crate::clipboard::paste_target;
use crate::clipboard::render::{self, RenderPlan};
use crate::clipboard::{build_hdrop_bytes, render_plan, ClipEntry};
use crate::state::DaemonState;

/// 自写 seq 记录容量:最近 16 次写(人手速确认事件,16 深度远超任何
/// 回声窗口;有界防长跑膨胀)。
const SELF_WRITES_CAP: usize = 16;

/// 热键 id(RegisterHotKey/WM_HOTKEY 的 wparam 配对面)。
const HOTKEY_ID: i32 = 1;

/// OpenClipboard 带重试次数与递增退避(R3 捕获加固:原 5×15ms ≈ 60ms
/// 对远程桌面/多进程剪切板争持不够——升级 10 次尝试 + 递增间隙共约
/// 1.1s 总窗,抗剪贴板被他进程长持(Excel 渲染嗅探/远程会话同步)的
/// 慢占;写路径同一入口,最坏失败耗时 ~1.1s,泵线程有界)。间隙表
/// 线性递增,总和钉在 ~1s 量级(单测钉面)。
const OPEN_ATTEMPTS: usize = 10;
const OPEN_BACKOFF_MS: [u64; OPEN_ATTEMPTS - 1] =
    [25, 50, 75, 100, 125, 150, 175, 200, 225];

/// 传输窗口 ack 有界等待(R3 钉死 ≤5s):暖启 ui 的 ack ~100-300ms,
/// 冷启 1-3s;5s 上界兜住慢盘冷启,超时 = 唤起失败口径(空 HDROP +
/// toast),渲染面永不悬挂。
const RENDER_ACK_WAIT: Duration = Duration::from_secs(8);

// ---------------------------------------------------------------------------
// 纯函数缝(单测直驱;无 FFI)
// ---------------------------------------------------------------------------

/// 自动捕获判定(纯函数,单测直驱;T9 brief 钉死四臂):
/// - `event_seq == last_seq` → false(同 seq 重复事件去重;WM_CLIPBOARDUPDATE
///   可能对同一次系统变更多次到达);
/// - `self_writes.contains(&event_seq)` → false(自写回声:SetText/
///   SetDeferredFiles 写系统剪切板后,系统会给监听窗派发同 seq 的
///   WM_CLIPBOARDUPDATE——命中自写记录即吞掉,不把自家确认捕回条目);
/// - `!enabled` → false(capture 开关关:只推进 last_seen 基线不捕获);
/// - 其余(新 seq ∧ 非自写 ∧ 开关开)→ true。
pub(crate) fn should_capture(
    last_seq: u32,
    event_seq: u32,
    self_writes: &HashSet<u32>,
    enabled: bool,
) -> bool {
    if event_seq == last_seq {
        return false; // 同 seq 重复事件去重
    }
    if self_writes.contains(&event_seq) {
        return false; // 自写回声
    }
    enabled
}

/// CF_HDROP 宽路径表解析(纯函数,单测直驱;DROPFILES.pFiles 偏移后的
/// DOUBLE_NULL_TERMINATED 宽串表):
/// - 段 = 单 NUL 分隔;**空段 = 表终结**(收尾双 NUL 的第二粒)——解析
///   至首个空段即收口,不再向后读(CF_HDROP 句柄经 GlobalSize 取的是整
///   分配块,终结符后常带分配余量垃圾,读过去会把垃圾当路径;畸形表
///   首粒即 NUL 同理空表收口);
/// - 段内 UTF-16 → lossy String → PathBuf;
/// - 截断输入(无终结双 NUL,防御面)残段照收;
/// - 空输入 → 空表。
pub(crate) fn parse_hdrop_wide(units: &[u16]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut cur: Vec<u16> = Vec::new();
    for &unit in units {
        if unit != 0 {
            cur.push(unit);
            continue;
        }
        // NUL 分段边界:空段即终结(含收尾双 NUL 与畸形首粒 NUL)
        if cur.is_empty() {
            break;
        }
        out.push(PathBuf::from(String::from_utf16_lossy(&cur)));
        cur.clear();
    }
    // 截断输入(无终结双 NUL):残段照收(防御面;Explorer 等写方恒带终结)
    if !cur.is_empty() {
        out.push(PathBuf::from(String::from_utf16_lossy(&cur)));
    }
    out
}

/// 自写 seq 有界记录(SetText/SetDeferredFiles 写系统剪切板后记 seq,
/// WM_CLIPBOARDUPDATE 回声命中即吞)。HashSet 判成员 + VecDeque 保插入
/// 序做 FIFO 逐出(双结构一致由 [`SelfWrites::remember`] 单点维护)。
#[derive(Default)]
struct SelfWrites {
    set: HashSet<u32>,
    order: VecDeque<u32>,
}

impl SelfWrites {
    fn remember(&mut self, seq: u32) {
        if self.set.insert(seq) {
            self.order.push_back(seq);
        }
        // 有界收口:超帽挤最老(重复记同 seq 不扩位不逐人)
        while self.order.len() > SELF_WRITES_CAP {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            self.set.remove(&old);
        }
    }
}

// ---------------------------------------------------------------------------
// 泵线程状态与 thread-local 窗上下文
// ---------------------------------------------------------------------------

/// 泵线程单窗上下文(wndproc 与泵循环同线程共享;thread_local 承载,
/// RefCell 独占借用——win32 消息窗本就是单线程亲和物,无跨线程面)。
struct PumpCtx {
    /// daemon 共享态(store/settings/命令缝来源)。
    state: Arc<DaemonState>,
    /// daemon 运行时句柄(start() 时捕获):变更通知三连的投递面
    /// (notify_changed 注)。
    rt: Handle,
    /// 消息窗句柄(创建后回填;创建期早期消息经 None/占位臂直通默认窗
    /// 过程)。
    hwnd: HWND,
    /// 上次见过的剪贴板 seq(去重基线;启动取一次免倒捕旧内容)。
    last_seq: u32,
    /// 自写 seq 有界表(防回声)。
    self_writes: SelfWrites,
    /// WM_CLIPBOARDUPDATE 监听挂/摘态(幂等闸;capture 开关沿)。
    listening: bool,
    /// 延迟渲染壳的条目 id 单槽(SetDeferredFiles 声明;重复声明置换,
    /// SetText 清场同步清空)。Task 10 的渲染体按此读条目。
    pending_deferred: Option<DeferredShell>,
}

thread_local! {
    /// 泵线程专属上下文槽(wndproc 在同线程被系统回调;None = 窗创建
    /// 早期消息或上下文未及,直通默认窗过程)。
    static PUMP: RefCell<Option<PumpCtx>> = const { RefCell::new(None) };
}

// ---------------------------------------------------------------------------
// start:恰一次领取命令接收端并起专属泵线程
// ---------------------------------------------------------------------------

/// 启动剪切板消息窗(仅 Windows;`Daemon::start_inner` 托盘同门处调用):
/// WH_KEYBOARD_LL 钩子 ID(R4f:远端文件粘贴意图检测)。
static KBD_HOOK: std::sync::OnceLock<isize> = std::sync::OnceLock::new();

/// 键盘钩子回调(R4f):拦截 Ctrl+V → 查 pending 远端壳 → 前台探测 →
/// 触发传输窗口。**不消费按键**(始终 CallNextHookEx 放行——Explorer
/// 的空 HDROP 粘贴无害)。
unsafe extern "system" fn kbd_hook_proc(
    code: i32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if code >= 0 && wparam == windows_sys::Win32::UI::WindowsAndMessaging::WM_KEYDOWN as usize {
        let kb = &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::KBDLLHOOKSTRUCT);
        let vk = kb.vkCode;
        if vk == 0x56 {
            // V 键:检查 Ctrl 按下(GetAsyncKeyState(VK_CONTROL) 高位)
            let ctrl = (windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x11) as i32) < 0;
            if ctrl {
                kbd_on_paste();
            }
        }
    }
    windows_sys::Win32::UI::WindowsAndMessaging::CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// 传输小窗拉起去抖(R4i 起;R4j 收窄 1500→400ms):按源 id 一窗后,
/// 连续粘贴=新单要开新窗,去抖只防同一次按键的重复触发(系统按键重发
/// 与钩子重入),不得拦住真实的连续粘贴意图。
static KBD_SPAWN_LAST_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Ctrl+V 检测面:pending 远端壳 → 前台探测 → 传输小窗(R4i 用户钦定
/// 回归:静默下载的进度面在 Explorer 语境下不可见——粘贴已脱离 Synshu
/// 主窗,任务卡看不到;小窗携进度/重名对话/取消,贴着 Explorer 呈现)。
/// pending **不清**:传输成功后 `clipboard.paste_complete` 以本地落盘
/// 路径直写真实 HDROP 并清壳,此后 Ctrl+V = 原生本地粘贴(多次粘贴
/// 面);窗口关闭(=取消)后壳仍在,再次 Ctrl+V 重开窗口即重试。
fn kbd_on_paste() {
    // ① 有 pending 远端壳才继续(每一次系统级 Ctrl+V 都进本钩子,无壳
    // 时先于此零 COM 成本直返)。短借用:取 id 即放,COM 探测不在
    // PUMP 借用内做。
    let id = PUMP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let ctx = slot.as_mut()?;
        let shell = ctx.pending_deferred.clone()?;
        let self_dev = ctx.state.self_device_id().unwrap_or_default();
        match shell {
            // 条目壳(超级剪切板复制按钮,R4h 统一):本机条目已在
            // dispatch 臂直写真实 HDROP(pending 不设),钩子查到的
            // Entry 恒为远端;窗口从 store 取料。
            DeferredShell::Entry(entry_id) => {
                let remote = ctx
                    .state
                    .clipboard()
                    .get(&entry_id)
                    .map(|e| e.origin_device != self_dev && e.is_files)
                    .unwrap_or(false);
                remote.then_some(entry_id)
            }
            // 直接壳(Synshu Ctrl=C):文件清单在 direct claim 单槽,窗口
            // 以 claim id 取料(同一条 transfer_claim/start 缝)。
            DeferredShell::Direct { claim_id, device } => {
                (device != self_dev).then_some(claim_id)
            }
        }
    });
    let Some(id) = id else { return };
    // ② 前台是 Explorer/桌面才触发(粘贴意图过滤,同 R4b 语义)
    let target = crate::clipboard::paste_target::detect_paste_target();
    let Some(target) = target else { return };
    // ③ 去抖(见 KBD_SPAWN_LAST_MS 注)
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let last = KBD_SPAWN_LAST_MS.load(std::sync::atomic::Ordering::Relaxed);
    if now.saturating_sub(last) < 400 {
        return;
    }
    KBD_SPAWN_LAST_MS.store(now, std::sync::atomic::Ordering::Relaxed);
    // ④ 拉起传输小窗(pending 不清;失败仅留痕——壳仍在,再次 Ctrl+V
    // 即重试)
    tracing::info!(id = %id, target = %target.display(), "键盘钩子:Ctrl+V + 远端壳 → 弹传输小窗");
    if !crate::uilaunch::open_clipboard_transfer_window(&id, Some(&target)) {
        tracing::warn!(id = %id, "传输小窗拉起失败(ui 缺席/更新守卫拦截)");
    }
}

/// 恰一次领取命令缝接收端(`state.clip_cmd_take` 单槽,二次调用即
/// false),捕获 daemon 运行时句柄,起专属泵线程。返回是否完成领取
/// (false = 接收端已被领走/线程起不来——前者意味着已有窗在场)。
pub(crate) fn start(state: Arc<DaemonState>) -> bool {
    // 单槽领取(Task 7 注):被领走 = 已有窗在场,幂等让路
    let Some(rx) = state.clip_cmd_take() else {
        return false;
    };
    // daemon 运行时句柄:通知三连的 broadcast_mutation 内部 tokio::spawn
    // 需运行时上下文,泵线程是纯 std 线程(托盘同款)——Handle::spawn 可
    // 跨线程把任务投回 daemon 运行时。start 在 start_inner(async,运行时
    // 内)调用,try_current 恒有;缺席属装配异常,留痕后放弃起线程
    // (接收端已领走,api 命令面按「通道已关」debug 留痕,无害空转)。
    let Ok(rt) = Handle::try_current() else {
        tracing::error!("clipwin 启动失败:无 tokio 运行时上下文(装配异常)");
        return true;
    };
    let joined = std::thread::Builder::new()
        .name("mtdss-clipwin".into())
        .spawn(move || {
            if let Err(err) = clipwin_thread(state, rt, rx) {
                tracing::error!(error = format!("{err:#}"), "剪切板消息窗线程异常退出");
            }
        });
    match joined {
        Ok(_) => true,
        Err(err) => {
            tracing::error!(error = %err, "剪切板消息窗线程启动失败");
            false
        }
    }
}

// ---------------------------------------------------------------------------
// 泵线程主体:窗口类/消息窗/监听/热键装配 + MsgWait 泵循环(tray 同款)
// ---------------------------------------------------------------------------

/// 消息窗类名(进程内注册;message-only 窗不显示,名字只用于类唯一性)。
const CLASS_NAME: &str = "MTDSS_ClipWin";

/// 泵线程主体:装配 → 泵循环 → WAIT_FAILED 收尾。任何装配失败按 Err 退
/// (线程日志留痕,daemon 照常跑:api 命令面通道已关,debug 留痕空转)。
fn clipwin_thread(
    state: Arc<DaemonState>,
    rt: Handle,
    mut rx: Receiver<ClipCmd>,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    // 泵线程一次性 COM STA(R3):消息窗线程的规范套间形态——渲染应答
    // 的 shell 面与将来任何泵内线程 COM 需求都在 STA 一致套间内。粘贴
    // 目标探测的重 COM 面(ShellWindows 枚举)在 paste_target 的
    // watchdog 线程内自闭合(挂死 shell 不拖泵,见该模块注),本初始化
    // 是泵线程套间一致性的兜底。失败(RPC_E_CHANGED_MODE 等)仅 debug
    // 留痕不拦启动;进程存活期线程不做配对 Uninit(线程常驻到进程退场,
    // 套间随进程回收)。
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if com_hr.is_ok() {
        tracing::debug!("剪切板泵线程 COM STA 初始化完成");
    } else {
        tracing::debug!(hr = com_hr.0, "剪切板泵线程 COM 初始化未成功(不拦启动)");
    }
    // 上下文先入 thread-local(hwnd 占位):窗创建期早期消息(WM_NCCREATE/
    // WM_CREATE)经 Some-臂走默认过程;hwnd 建成后回填。capture/热键都要
    // 到 hwnd 之后才可能发生,占位窗无拦截面。
    PUMP.with(|cell| {
        *cell.borrow_mut() = Some(PumpCtx {
            state: Arc::clone(&state),
            rt,
            hwnd: std::ptr::null_mut(),
            last_seq: 0,
            self_writes: SelfWrites::default(),
            listening: false,
            pending_deferred: None as Option<DeferredShell>,
        });
    });
    let hwnd = unsafe { create_message_window() }.context("创建剪切板消息窗失败")?;
    PUMP.with(|cell| {
        if let Some(ctx) = cell.borrow_mut().as_mut() {
            ctx.hwnd = hwnd;
        }
    });
    // 启动基线:监听挂上前取一次 seq——daemon 启动不倒捕旧内容(模块注)
    let baseline = unsafe { GetClipboardSequenceNumber() };
    PUMP.with(|cell| {
        if let Some(ctx) = cell.borrow_mut().as_mut() {
            ctx.last_seq = baseline;
        }
    });
    // 初始监听按 settings 权威(capture 默认关:无监听,纯热键窗);
    // 开关沿经 Listen 命令幂等挂/摘(api capture_set 臂)。
    set_listener(state.clipboard_capture());

    // Alt+Shift+V 热键(MOD_NOREPEAT:按住不重入);失败仅 warn(组合键
    // 被占是常态,热键缺席不拦捕获)。
    let hotkey_ok = unsafe {
        RegisterHotKey(hwnd, HOTKEY_ID, MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, u32::from(b'V'))
    } != 0;
    if !hotkey_ok {
        tracing::warn!("Alt+Shift+V 热键注册失败(组合键可能被其他程序占用)");
    }

    // R4f:WH_KEYBOARD_LL 钩子(远端文件粘贴意图检测)——在泵线程安装
    // (钩子回调投递到安装线程;泵有消息循环 = 正确宿主)。失败仅 warn。
    let kbd_hook = unsafe {
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(kbd_hook_proc), std::ptr::null_mut(), 0)
    };
    if !kbd_hook.is_null() {
        let _ = KBD_HOOK.set(kbd_hook as isize);
        tracing::info!("WH_KEYBOARD_LL 键盘钩子已安装(R4f 远端粘贴检测)");
    } else {
        tracing::warn!("WH_KEYBOARD_LL 键盘钩子安装失败(远端粘贴检测退化到 WM_RENDERFORMAT)");
    }

    // 泵循环(tray 同款):空档轮询命令缝;有消息立即泵干,无消息
    // ~150ms 超时让出。MWMO_INPUTAVAILABLE:已有未处理输入也立即返回
    // (泵清空后新到消息不漏唤醒)。注:windows-sys 0.59 里 WM_CLIPBOARD
    // UPDATE/WM_HOTKEY/热键修饰常量全在 UI::WindowsAndMessaging。
    let pump_result: anyhow::Result<()> = loop {
        // 命令缝空档轮询(T7 七臂;try_recv 同步面,通道断即停——发送端
        // 全数弃置属 daemon 收尾路径,窗照旧泵消息至进程退场)
        while let Ok(cmd) = rx.try_recv() {
            dispatch_cmd(cmd);
        }
        unsafe {
            let wait = MsgWaitForMultipleObjectsEx(
                0,
                std::ptr::null(),
                150,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if wait == WAIT_OBJECT_0 {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            } else if wait == u32::MAX {
                // WAIT_FAILED:消息队列失效(线程/桌面异常),继续轮询也
                // 无产出,按异常收尾留痕(tray 同款口径)。
                break Err(anyhow::anyhow!("win32 消息泵失败(WAIT_FAILED)"));
            }
        }
    };
    // 收尾(best-effort;仅 WAIT_FAILED 路径到达):摘监听与热键、同线程
    // 拆窗——消息窗资源必须由创建线程销毁(win32 线程亲和,与托盘图标
    // 同款纪律)。
    PUMP.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(ctx) = slot.as_mut() {
            if ctx.listening {
                unsafe { RemoveClipboardFormatListener(ctx.hwnd) };
            }
            unsafe { UnregisterHotKey(ctx.hwnd, HOTKEY_ID) };
            unsafe { DestroyWindow(ctx.hwnd) };
        }
        *slot = None;
    });
    pump_result
}

/// 注册窗口类并建 message-only 窗(HWND_MESSAGE 父:不进屏幕布局、无
/// Z 序,只收广播/热键/延迟渲染消息)。返回窗句柄。
///
/// # Safety
/// win32 窗口装配 FFI;仅泵线程调用(thread_local 上下文已就位)。
unsafe fn create_message_window() -> Option<HWND> {
    let class_name: Vec<u16> = CLASS_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hinstance = GetModuleHandleW(std::ptr::null()) as HINSTANCE;
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(clip_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    if RegisterClassW(&wc) == 0 {
        return None;
    }
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        std::ptr::null(),
        0,
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        std::ptr::null_mut(),
        hinstance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        None
    } else {
        Some(hwnd)
    }
}

// ---------------------------------------------------------------------------
// 命令缝四臂(T7 ClipCmd 消费)
// ---------------------------------------------------------------------------

/// 命令缝分派(泵循环空档逐条;每条在 PUMP 独占借用内完成,全程无
/// DispatchMessage 重入——写剪贴板触发的 WM_CLIPBOARDUPDATE 是**投递**
/// 而非发送,下一轮泵才到,自写表接住)。**所有权不变量(模块注)**:
/// 写臂(SetText/SetDeferredFiles)以 ctx.hwnd 打开剪贴板,EmptyClipboard
/// 后属主 = 本窗(延迟渲染投递面)。同步
/// 到窗的消息面:本窗已是属主时(前次写在场),下一写臂的 EmptyClipboard
/// 会**同步发** WM_DESTROYCLIPBOARD 给本窗(属主清场告知)——此刻
/// dispatch_cmd 正持 PUMP 独占借用,wndproc 的 try_borrow 兜底臂直通
/// 默认过程(默认 proc 对该消息零动作),无害且无死锁。
fn dispatch_cmd(cmd: ClipCmd) {
    PUMP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(ctx) = slot.as_mut() else {
            return;
        };
        match cmd {
            ClipCmd::Listen { on } => set_listener(on),
            ClipCmd::SetText(text) => match unsafe { write_clipboard_text(ctx.hwnd, &text) } {
                SetTextOutcome::Written(seq) => {
                    ctx.pending_deferred = None; // EmptyClipboard 已清场,文件壳不复存在
                    ctx.self_writes.remember(seq);
                    tracing::debug!("剪切板确认:文字已写系统剪切板");
                }
                SetTextOutcome::FailedPostEmpty(msg) => {
                    // EmptyClipboard 已执行后失败:剪贴板已空,文件壳随
                    // EmptyClipboard 一起没了——槽同步清空(记账诚实)
                    ctx.pending_deferred = None;
                    tracing::warn!(msg, "剪切板确认写文字失败(剪切板已被清空)");
                }
                SetTextOutcome::FailedPreEmpty(msg) => {
                    // EmptyClipboard 未执行:剪贴板原样(文件壳若在场仍
                    // 有效),槽不动
                    tracing::warn!(msg, "剪切板确认写文字失败(剪切板未动)");
                }
            },
            ClipCmd::ArmShellDirect { device, files } => {
                // R4d:Synshu Ctrl=C 直接挂壳(零 store 条目)。
                // **本机文件绕过延迟渲染(R4e 现场修)**:路径就在本机盘上,
                // 无需延迟——直写真实 HDROP(EmptyClipboard → SetClipboardData
                // 带真字节)。延迟渲染壳的根本缺陷:剪贴板管理器(向日葵/
                // ToDesk 等)在壳挂上瞬间即来读取,触发 WM_RENDERFORMAT,
                // 意图过滤正确拒绝后管理器可能清掉/覆写剪贴板=壳丢失,
                // 真粘贴落空。真实 HDROP 无此面:数据已在剪贴板上,任何
                // 读取者(Explorer/向日葵)都拿到真文件列表,粘贴即得。
                // 远端文件保留延迟渲染(文件不在本机,无法直写;走传输小窗)。
                let self_dev = ctx.state.self_device_id().unwrap_or_default();
                if device == self_dev {
                    // 本机:直写真实 HDROP(存在性过滤 → 空=toast)。
                    // R4i 复用面:传输完成回写(clipboard.paste_complete)
                    // 也走本臂——落盘后的本地路径表以 self device 直写
                    // 真实 HDROP,后续 Ctrl+V = 原生本地粘贴(多次粘贴面)。
                    let pb: Vec<PathBuf> =
                        files.iter().map(|f| PathBuf::from(&f.path)).collect();
                    let existing: Vec<PathBuf> = pb.iter()
                        .filter(|p| std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false))
                        .cloned().collect();
                    if existing.is_empty() {
                        tracing::warn!(device = %device, "本机直写 HDROP:路径全部缺席,跳过");
                        return;
                    }
                    let bytes = build_hdrop_bytes(&existing);
                    match unsafe { write_real_hdrop(ctx.hwnd, &bytes) } {
                        RealHdropOutcome::Written(seq) => {
                            tracing::info!(
                                n = existing.len(),
                                "本机文件真实 HDROP 已写入(绕过延迟渲染,粘贴即得)"
                            );
                            ctx.pending_deferred = None; // 真实数据,无壳
                            ctx.self_writes.remember(seq);
                        }
                        RealHdropOutcome::Failed(msg) => {
                            ctx.pending_deferred = None;
                            tracing::warn!(msg, "本机真实 HDROP 写入失败");
                        }
                    }
                    return;
                }
                // 远端(R4f 键盘钩子方案,替代延迟渲染):写真**空** HDROP
                // (真实数据在剪贴板上,向日葵/剪贴板管理器读取得到空表,
                // 不会清板——延迟壳在管理器环境下的固有权衡彻底旁路)。
                // pending 槽保留远端信息;粘贴意图由 WH_KEYBOARD_LL 拦截
                // Ctrl+V + 前台探测触发传输窗口(WM_RENDERFORMAT 路径
                // 全部退役)。
                let bytes = build_hdrop_bytes(&[]);
                match unsafe { write_real_hdrop(ctx.hwnd, &bytes) } {
                    RealHdropOutcome::Written(seq) => {
                        // R4i:文件清单存 direct claim 单槽(传输窗口
                        // claim/start 取料面),pending 只携 claim id。
                        let claim_id =
                            ctx.state.clip_direct_claim_set(device.clone(), files);
                        tracing::debug!(
                            device = %device,
                            claim = %claim_id,
                            "远端空真 HDROP 已写入(粘贴意图由键盘钩子检测)"
                        );
                        ctx.pending_deferred = Some(DeferredShell::Direct {
                            claim_id,
                            device,
                        });
                        ctx.self_writes.remember(seq);
                    }
                    RealHdropOutcome::Failed(msg) => {
                        ctx.pending_deferred = None;
                        tracing::warn!(msg, "远端空真 HDROP 写入失败");
                    }
                }
                /* 延迟渲染退役(注释保历史):
                match unsafe { claim_deferred_files(ctx.hwnd) } {
                    ClaimOutcome::Claimed(seq) => {
                        tracing::debug!(
                            device = %device,
                            n = paths.len(),
                            "剪切板确认:直接文件壳已挂(Synshu 复制,零条目)"
                        );
                        ctx.pending_deferred =
                            Some(DeferredShell::Direct { device, paths });
                        ctx.self_writes.remember(seq);
                    }
                    ClaimOutcome::FailedPostEmpty => {
                        ctx.pending_deferred = None;
                        tracing::warn!("直接文件壳挂载失败(剪切板已被清空)");
                    }
                    ClaimOutcome::FailedPreEmpty => {
                        tracing::warn!("直接文件壳挂载失败(剪切板未动)");
                    }
                }
                延迟渲染退役 */
            }
            ClipCmd::PasteBack { expected_id, files } => {
                // R4i 多次粘贴回写:恰配在场 pending 壳才写(Entry/Direct
                // 同 id 域;check+write 与壳同线程串行=原子);不配 =
                // 传输期间剪贴板已被翻动,用户现行内容优先,整笔跳过。
                let matches = match &ctx.pending_deferred {
                    Some(DeferredShell::Entry(id)) => *id == expected_id,
                    Some(DeferredShell::Direct { claim_id, .. }) => *claim_id == expected_id,
                    None => false,
                };
                if !matches {
                    tracing::info!(
                        id = %expected_id,
                        "粘贴回写跳过:pending 壳已不在/已翻动,不覆写现行剪贴板"
                    );
                    return;
                }
                let pb: Vec<PathBuf> =
                    files.iter().map(|f| PathBuf::from(&f.path)).collect();
                let existing: Vec<PathBuf> = pb.iter()
                    .filter(|p| std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false))
                    .cloned().collect();
                if existing.is_empty() {
                    tracing::warn!(id = %expected_id, "粘贴回写:路径全部缺席,壳留场(再粘=重开窗口)");
                    return;
                }
                let bytes = build_hdrop_bytes(&existing);
                match unsafe { write_real_hdrop(ctx.hwnd, &bytes) } {
                    RealHdropOutcome::Written(seq) => {
                        tracing::info!(
                            id = %expected_id,
                            n = existing.len(),
                            "粘贴回写:真实本地 HDROP 已写入(后续 Ctrl+V=原生粘贴)"
                        );
                        ctx.pending_deferred = None;
                        ctx.self_writes.remember(seq);
                        // R4s 用户钦定:粘贴完在资源管理器里高亮刚落地
                        // 的文件(独立线程 STA,失败静默不反噬粘贴链)。
                        if let Some(dir) = existing.first().and_then(|p| p.parent()) {
                            let names = existing
                                .iter()
                                .filter_map(|p| {
                                    p.file_name().map(|n| n.to_string_lossy().into_owned())
                                })
                                .collect();
                            crate::clipboard::paste_target::select_pasted_in_explorer(
                                dir.to_path_buf(),
                                names,
                            );
                        }
                    }
                    RealHdropOutcome::Failed(msg) => {
                        tracing::warn!(id = %expected_id, msg, "粘贴回写失败,壳留场(再粘=重试)");
                    }
                }
            }
            ClipCmd::SetImage(dib) => {
                // R5:CF_DIB 原样写回(零转换);自写 seq 记表防捕获回声,
                // pending 无壳概念(位图不参与资源管理器粘贴链)。
                match unsafe { write_dib_to_clipboard(ctx.hwnd, &dib) } {
                    Some(seq) => {
                        tracing::info!(n = dib.len(), "位图条目已写回系统剪切板(CF_DIB)");
                        ctx.self_writes.remember(seq);
                    }
                    None => {
                        tracing::warn!(n = dib.len(), "位图条目写回失败(开板/分配/落板)");
                    }
                }
            }
            ClipCmd::SetDeferredFiles { entry_id } => {
                // **本机条目旁路(R4e)**:origin==self 的条目,文件路径在
                // 本机盘上——直写真实 HDROP(同 ArmShellDirect 旁路;
                // 延迟渲染在剪贴板管理器环境下的固有权衡,见该臂注)。
                // 远端条目保留延迟渲染(传输小窗流)。
                if let Some(entry) = ctx.state.clipboard().get(&entry_id) {
                    let self_dev = ctx.state.self_device_id().unwrap_or_default();
                    if entry.origin_device == self_dev && entry.is_files {
                        let existing: Vec<PathBuf> = entry.files.iter()
                            .map(|f| PathBuf::from(&f.path))
                            .filter(|p| std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false))
                            .collect();
                        if !existing.is_empty() {
                            let bytes = build_hdrop_bytes(&existing);
                            match unsafe { write_real_hdrop(ctx.hwnd, &bytes) } {
                                RealHdropOutcome::Written(seq) => {
                                    tracing::info!(
                                        id = %entry_id,
                                        n = existing.len(),
                                        "本机条目真实 HDROP 已写入(复制按钮,绕过延迟渲染)"
                                    );
                                    ctx.pending_deferred = None;
                                    ctx.self_writes.remember(seq);
                                    return;
                                }
                                RealHdropOutcome::Failed(msg) => {
                                    tracing::warn!(id = %entry_id, msg, "本机条目真实 HDROP 写入失败,回落延迟");
                                }
                            }
                        }
                    }
                }
                // **远端条目也改空真 HDROP + 键盘钩子(R4h 用户钦定统一)**:
                // 与 ArmShellDirect 远端臂同一路径(延迟渲染退役,WM_RENDERFORMAT
                // 的 COM 竞态不再适用)。pending 保留 Entry 形态(键盘钩子查到
                // Entry 时也走下载,源信息从 store 取)。
                if let Some(entry) = ctx.state.clipboard().get(&entry_id) {
                    let self_dev2 = ctx.state.self_device_id().unwrap_or_default();
                    if entry.origin_device != self_dev2 && entry.is_files {
                        let bytes = build_hdrop_bytes(&[]);
                        match unsafe { write_real_hdrop(ctx.hwnd, &bytes) } {
                            RealHdropOutcome::Written(seq) => {
                                tracing::debug!(id = %entry_id, "远端条目空真 HDROP 已写入(统一键盘钩子路径)");
                                ctx.pending_deferred = Some(DeferredShell::Entry(entry_id));
                                ctx.self_writes.remember(seq);
                                return;
                            }
                            RealHdropOutcome::Failed(msg) => {
                                tracing::warn!(id = %entry_id, msg, "远端条目空真 HDROP 写入失败");
                                ctx.pending_deferred = None;
                                return;
                            }
                        }
                    }
                }
                match unsafe { claim_deferred_files(ctx.hwnd) } {
                    ClaimOutcome::Claimed(seq) => {
                        tracing::debug!(id = %entry_id, "剪切板确认:文件延迟渲染壳已挂");
                        ctx.pending_deferred = Some(DeferredShell::Entry(entry_id));
                        ctx.self_writes.remember(seq);
                    }
                    ClaimOutcome::FailedPostEmpty => {
                        ctx.pending_deferred = None;
                        tracing::warn!("剪切板确认挂延迟渲染壳失败(剪切板已被清空)");
                    }
                    ClaimOutcome::FailedPreEmpty => {
                        tracing::warn!("剪切板确认挂延迟渲染壳失败(剪切板未动)");
                    }
                }
            }
        }
    })
}

/// 延迟渲染壳的 pending 载荷(R4d 双形态):
/// - [`DeferredShell::Entry`]:超级剪切板「复制」按钮 → 条目 id(渲染时
///   查 store;现有路径不动);
/// - [`DeferredShell::Direct`]:Synshu 内部 Ctrl=C → 直接文件信息(不经
///   store——用户钦定 Synshu 复制不进超级剪切板)。R4i:文件清单与
///   device 存 DaemonState 的 direct claim 单槽,pending 只携 claim id
///   与 device(键盘钩子据此拉起传输窗口,窗口 claim/start 从槽取料,
///   Entry 路径的 store 依赖在此形态下全部旁路)。
#[derive(Debug, Clone)]
enum DeferredShell {
    Entry(String),
    Direct { claim_id: String, device: String },
}

/// 监听挂/摘(幂等:同沿重复命令跳过,不重复 Add/Remove)。失败仅
/// warn(开关与监听短暂劈叉,下一沿自愈)。
fn set_listener(on: bool) {
    PUMP.with(|cell| {
        let mut slot = cell.borrow_mut();
        let Some(ctx) = slot.as_mut() else {
            return;
        };
        if ctx.listening == on {
            return; // 幂等闸
        }
        let ok = unsafe {
            if on {
                AddClipboardFormatListener(ctx.hwnd)
            } else {
                RemoveClipboardFormatListener(ctx.hwnd)
            }
        } != 0;
        if ok {
            ctx.listening = on;
            tracing::info!(on, "剪切板 WM_CLIPBOARDUPDATE 监听已挂/摘");
        } else {
            tracing::warn!(on, "剪切板监听挂/摘失败(下一开关沿重试自愈)");
        }
    })
}

// ---------------------------------------------------------------------------
// 捕获面(WM_CLIPBOARDUPDATE)
// ---------------------------------------------------------------------------

/// 读现行剪贴板 → build_* 条目 → upsert → 变更通知四连。返回条目 id
/// (None = 无可捕获内容:格式缺席/全被过滤/超帽)。CF_HDROP 先、
/// CF_UNICODETEXT 后(模块注);HDROP 产不出条目(如纯文件夹复制,
/// capture 存在性过滤剔目录后剔空)落空时**落到文字臂**——Explorer 复
/// 制常同时携双格式,文件表不可收时文字表是合法的次选表示。
fn capture_and_notify(state: &Arc<DaemonState>, rt: &Handle) -> Option<String> {
    let device = state.self_device_id().unwrap_or_default();
    let store = state.clipboard();
    let entry = read_clipboard_entry(&store, &device, now_ms())?;
    // 跨端回声抑制(R4,用户钦定 3s):远端条目应用后窗内同 id 捕获 =
    // 远端桌面工具(向日葵/ToDesk)双向文字同步的转写,跳过 upsert
    // (同 id 折叠本 no-op,跳过 = 入库不翻归属;不同内容 id 不同不受
    // 影响)。条目 id 回传供调试面,不计入变更通知。
    if state.clipboard_echo().is_remote_echo(&entry.id) {
        tracing::debug!(id = %entry.id, "捕获与远端应用同窗同 id,按同步回声跳过(归属不翻)");
        return Some(entry.id);
    }
    let changed = store.upsert(&entry);
    // 本地捕获记账(R4b 归属双向抑制:应用侧采纳的原料——远端推送后到
    // 时据此识别近同时双捕=回声对,采纳推送方归属)。
    state.clipboard_echo().note_local_captured(std::slice::from_ref(&entry.id));
    if changed {
        notify_changed(rt, state, &entry.id);
    }
    Some(entry.id)
}

/// 变更通知四连(api::clip_notify_changed 同形:note_dirty →
/// broadcast_mutation → emit_changed → autosync 入账)在 **daemon 运行
/// 时**上排程——泵线程无 tokio 上下文,broadcast_mutation 内部
/// tokio::spawn 会 panic,必须经 Handle::spawn 投回。upsert 已在本线程
/// 同步完成,排程任务只做通知面;来源标 `LocalCapture`(autosync 豁免
/// 臂:内容刚从系统剪切板读出,自动同步不回写,只入账 newest——clipwin
/// 真机自证:自家 SetText/SetDeferred 写成功的 seq 记自写表,捕获面吞同
/// seq 回声,自动写路径同理闭环)。daemon 收尾瞬窗内运行时已拆台时
/// spawn 会 panic,catch_unwind 吞掉留痕(不让泵线程带 panic 溅 stderr;
/// 变更已落 store,丢的只是一次通知)。
fn notify_changed(rt: &Handle, state: &Arc<DaemonState>, id: &str) {
    let st = Arc::clone(state);
    let id = id.to_string();
    let scheduled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rt.spawn(async move {
            let ids = [id];
            crate::clipboard::sync::note_dirty(&st, &ids);
            crate::clipboard::sync::broadcast_mutation(&st);
            emit_changed(&st, &ids);
            crate::clipboard::autosync::note_store_change(
                &st,
                crate::clipboard::autosync::ClipChangeOrigin::LocalCapture,
                &ids,
            );
        });
    }));
    if scheduled.is_err() {
        tracing::debug!("剪切板变更通知排程失败(运行时已收口)");
    }
}

/// 本机时钟(Unix 毫秒;时钟回拨退 0。api::clipboard_now_ms 同款口径,
/// 本地小工具不跨模块借用)。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 剪贴板 FFI 面(ipc_bridge clipboard_imp 同源调用形态;全部只在本泵线程)
// ---------------------------------------------------------------------------

/// 读现行剪贴板(开 → 读 → 关配对;任何一步失败/超窗 = None,不放大为
/// 错误——无可捕获本就是常态路径)。NULL owner 打开(所有权不变量:
/// 读路径无所有权语义,读不改属主)。
fn read_clipboard_entry(
    store: &Arc<crate::clipboard::ClipboardStore>,
    device: &str,
    now_ms: u64,
) -> Option<ClipEntry> {
    unsafe {
        if !open_clipboard_with_retry(std::ptr::null_mut()) {
            return None;
        }
        let entry = read_open_clipboard(store, device, now_ms);
        CloseClipboard();
        entry
    }
}

/// 已持剪贴板:CF_HDROP 先(文件),落空 CF_UNICODETEXT(文字),两落空
/// None(模块注)。
///
/// # Safety
/// 调用方必须已 OpenClipboard 成功(配对 CloseClipboard 由调用方完成)。
unsafe fn read_open_clipboard(
    store: &Arc<crate::clipboard::ClipboardStore>,
    device: &str,
    now_ms: u64,
) -> Option<ClipEntry> {
    if IsClipboardFormatAvailable(CF_HDROP as u32) != 0 {
        let handle = GetClipboardData(CF_HDROP as u32);
        if !handle.is_null() {
            let paths = read_hdrop_paths(handle);
            if !paths.is_empty() {
                return build_files_entry(store, device, &paths, now_ms);
            }
        }
    }
    // R5 位图臂:HDROP 落空后先于文字(截图/画图拷图只携 DIB 族格式,
    // 文字拷贝不携 DIB,双序无歧义)。DIBV5 优先(色彩管理面更全),
    // CF_DIB 兜底;读出字节走 capture::build_image_entry(BMP 合成 +
    // 缩略管线 + 帽),None = 落空继续文字臂。
    if IsClipboardFormatAvailable(CF_DIBV5) != 0 || IsClipboardFormatAvailable(CF_DIB) != 0 {
        if let Some(dib) = read_dib_bytes() {
            if let Some(entry) =
                crate::clipboard::capture::build_image_entry(store, device, dib, now_ms)
            {
                return Some(entry);
            }
        }
    }
    if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) != 0 {
        let handle = GetClipboardData(CF_UNICODETEXT as u32);
        if !handle.is_null() {
            if let Some(text) = read_text_wide(handle) {
                return build_text_entry(device, &text, now_ms);
            }
        }
    }
    None
}

/// R5:剪贴板标准格式 DIB/8、DIBV5/17(注册格式常量,非 Ole 头所辖)。
const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;

/// 已持剪贴板的 DIB 字节读取(DIBV5 先、CF_DIB 后;GlobalLock 直拷,
/// 句柄归剪贴板)。任一命中即返;双缺/锁失败 = None。
///
/// # Safety
/// 调用方必须已 OpenClipboard 成功。
unsafe fn read_dib_bytes() -> Option<Vec<u8>> {
    for fmt in [CF_DIBV5, CF_DIB] {
        if IsClipboardFormatAvailable(fmt) == 0 {
            continue;
        }
        let handle = GetClipboardData(fmt);
        if handle.is_null() {
            continue;
        }
        let p = GlobalLock(handle);
        if p.is_null() {
            continue;
        }
        let len = GlobalSize(handle);
        let out = if len > 0 {
            Some(std::slice::from_raw_parts(p.cast::<u8>(), len).to_vec())
        } else {
            None
        };
        GlobalUnlock(handle);
        if out.is_some() {
            return out;
        }
    }
    None
}

/// R5:CF_DIB 写回(位图条目「复制」/自动同步落板):开(本窗属主)→
/// 清 → GlobalAlloc 拷字节 → SetClipboardData(CF_DIB) → 关;成功返
/// 序号(自写回声表记帐),失败 None(调用方仅 warn)。失败路径的
/// GlobalAlloc 句柄配对释放;SetClipboardData 成功后句柄归系统不释放。
///
/// # Safety
/// hwnd 必须是本泵消息窗(OpenClipboard 属主)。
unsafe fn write_dib_to_clipboard(hwnd: HWND, dib: &[u8]) -> Option<u32> {
    if OpenClipboard(hwnd) == 0 {
        return None;
    }
    let out = (|| {
        if EmptyClipboard() == 0 {
            return None;
        }
        let h = GlobalAlloc(GMEM_MOVEABLE, dib.len());
        if h.is_null() {
            return None;
        }
        let p = GlobalLock(h);
        if p.is_null() {
            GlobalFree(h);
            return None;
        }
        std::ptr::copy_nonoverlapping(dib.as_ptr(), p.cast::<u8>(), dib.len());
        GlobalUnlock(h);
        if SetClipboardData(CF_DIB, h).is_null() {
            GlobalFree(h);
            return None;
        }
        Some(GetClipboardSequenceNumber())
    })();
    CloseClipboard();
    out
}

/// 已持剪贴板的 CF_HDROP 句柄 → 路径表(GlobalLock 直读 DROPFILES 头 +
/// [`parse_hdrop_wide`] 纯缝解宽表;句柄归剪贴板所有,只读不释放)。
/// 头形态防御(pFiles 越界/非宽字符表/对齐异常)= 空表。
///
/// # Safety
/// `handle` 必须是 GetClipboardData(CF_HDROP) 的返回句柄且剪贴板已开。
unsafe fn read_hdrop_paths(handle: HANDLE) -> Vec<PathBuf> {
    let p = GlobalLock(handle);
    if p.is_null() {
        return Vec::new();
    }
    let out = {
        let header = p.cast::<DROPFILES>();
        let offset = (*header).pFiles as usize;
        let wide = (*header).fWide != 0;
        let total = GlobalSize(handle);
        // 头形态防御:宽字符表才解(ANSI HDROP 是 Win95 时代遗物,现代
        // 写方恒宽;遇 ANSI 按「不可捕获」落空,不猜码页);表偏移须在
        // 头之外、分配块之内且 u16 对齐。
        let header_size = std::mem::size_of::<DROPFILES>();
        if !wide
            || offset < header_size
            || offset > total
            || !offset.is_multiple_of(2)
            || !(total - offset).is_multiple_of(2)
        {
            Vec::new()
        } else {
            let units = std::slice::from_raw_parts(
                (p as *const u8).add(offset).cast::<u16>(),
                (total - offset) / 2,
            );
            parse_hdrop_wide(units)
        }
    };
    GlobalUnlock(handle);
    out
}

/// 已持剪贴板的 CF_UNICODETEXT 句柄 → String(只读:GlobalLock 取宽串
/// 至 NUL,句柄归剪贴板所有不释放)。None = 空串(无可捕获语义,不造
/// 空条目)或分配块超帽(GlobalSize 预检:UTF-16 字节 > 2×1 MiB 时
/// UTF-8 长度必然 > 1 MiB——ASCII 每 2 字节 UTF-16 才 1 字节 UTF-8,2×
/// 是最小折算比,超帽巨块免读免锁;build_text_entry 的字节帽是第二道)。
///
/// # Safety
/// `handle` 必须是 GetClipboardData(CF_UNICODETEXT) 的返回句柄且剪贴板已开。
unsafe fn read_text_wide(handle: HANDLE) -> Option<String> {
    if GlobalSize(handle) > crate::clipboard::TEXT_CAPTURE_CAP.saturating_mul(2) {
        return None; // 必然超捕获帽,免读
    }
    let p = GlobalLock(handle);
    if p.is_null() {
        return None;
    }
    let wide = p.cast::<u16>();
    let max_units = GlobalSize(handle) / 2;
    let mut len = 0usize;
    while len < max_units && *wide.add(len) != 0 {
        len += 1;
    }
    let text = if len == 0 {
        None
    } else {
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(wide, len)))
    };
    GlobalUnlock(handle);
    text
}

/// SetText 结果三态(pending_deferred 槽记账的依据):Written 携写后
/// seq;失败按「EmptyClipboard 是否已执行」两分——已执行则文件壳随清场
/// 消失(槽须清),未执行则剪贴板原样(壳若在场仍有效,槽不动)。
enum SetTextOutcome {
    /// 写入成功,携写后剪贴板 seq(自写表记账)。
    Written(u32),
    /// EmptyClipboard 未执行即失败(开/分配/锁定):剪贴板原样。
    FailedPreEmpty(String),
    /// EmptyClipboard 已执行后 SetClipboardData 失败:剪贴板已空。
    FailedPostEmpty(String),
}

/// 写文本进系统剪贴板(CF_UNICODETEXT;ipc_bridge::write_text 同源形态
/// 逐段镜像:Open 带短重试 → GlobalAlloc(GMEM_MOVEABLE) 装宽串(含
/// 结尾 NUL)→ GlobalLock 拷贝 → GlobalUnlock → EmptyClipboard(使
/// 剪贴板与当前任务关联,Set 才生效)→ SetClipboardData → Close。
/// **写路径以 `hwnd`(本泵窗)打开**(所有权不变量,模块注):Empty-
/// Clipboard 后属主 = 本窗,Set 才有效;本窗成属主后还接收
/// WM_DESTROYCLIPBOARD(下次清场同步告知,wndproc 兜底臂无害直通)。
/// **Set 成功后句柄归剪贴板所有,不得 GlobalFree**(仅分配/锁定/Set 失败
/// 路径由本进程回收,且每条失败路径都与 Open 配对 Close,不吞成功前的
/// 清理)。成功返回写后 seq(EmptyClipboard 与 Set 各自推进 seq,取
/// Set 后值为准,自写表记账)。
///
/// # Safety
/// win32 剪贴板写 FFI;仅泵线程调用(`hwnd` = 泵窗句柄)。
unsafe fn write_clipboard_text(hwnd: HWND, text: &str) -> SetTextOutcome {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0); // 结尾 NUL
    if !open_clipboard_with_retry(hwnd) {
        return SetTextOutcome::FailedPreEmpty(
            "打开剪贴板失败(可能被其他程序长期占用)".into(),
        );
    }
    let h = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
    if h.is_null() {
        CloseClipboard();
        return SetTextOutcome::FailedPreEmpty("剪贴板内存分配失败".into());
    }
    let p = GlobalLock(h);
    if p.is_null() {
        GlobalFree(h);
        CloseClipboard();
        return SetTextOutcome::FailedPreEmpty("剪贴板内存锁定失败".into());
    }
    std::ptr::copy_nonoverlapping(wide.as_ptr(), p.cast::<u16>(), wide.len());
    GlobalUnlock(h);
    EmptyClipboard();
    if SetClipboardData(CF_UNICODETEXT as u32, h).is_null() {
        GlobalFree(h);
        CloseClipboard();
        return SetTextOutcome::FailedPostEmpty("写入剪贴板失败".into());
    }
    let seq = GetClipboardSequenceNumber();
    CloseClipboard(); // 成功:h 已移交系统,只配对 Close
    SetTextOutcome::Written(seq)
}

/// SetDeferredFiles 结果三态(槽记账依据同 [`SetTextOutcome`] 注)。
enum ClaimOutcome {
    /// 壳声明成功,携声明后剪贴板 seq(自写表记账)。
    Claimed(u32),
    /// EmptyClipboard 未执行即失败:剪贴板原样(旧壳若在场仍有效)。
    FailedPreEmpty,
    /// EmptyClipboard 已执行后声明失败:剪贴板已空,旧壳已没。
    FailedPostEmpty,
}

/// 挂 CF_HDROP 延迟渲染壳(EmptyClipboard + SetClipboardData(CF_HDROP,
/// null) = 声明式认领剪贴板,不携字节;他进程粘贴时系统以 WM_RENDERFORMAT
/// 来取,Task 10 挂真渲染体,Task 9 恒回空)。**壳的成立前提是 owner 窗
/// 口化**:`hwnd` 必须是本泵窗——WM_RENDERFORMAT 投递给剪贴板属主窗,
/// NULL 属主下声明无效、渲染消息无处可达(所有权不变量,模块注)。
/// 零分配,无句柄回收面;Set 失败路径配对 Close。
///
/// # Safety
/// win32 剪贴板写 FFI;仅泵线程调用(`hwnd` = 泵窗句柄)。
/// 真实 HDROP 写入结果(R4e 本机旁路)。
enum RealHdropOutcome {
    Written(u32),
    Failed(String),
}

/// 直写真实 CF_HDROP 字节到系统剪贴板(R4e 本机文件旁路)。
unsafe fn write_real_hdrop(hwnd: HWND, bytes: &[u8]) -> RealHdropOutcome {
    if !open_clipboard_with_retry(hwnd) {
        return RealHdropOutcome::Failed("OpenClipboard failed".into());
    }
    EmptyClipboard();
    let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if h.is_null() {
        CloseClipboard();
        return RealHdropOutcome::Failed("GlobalAlloc failed".into());
    }
    let p = GlobalLock(h);
    if p.is_null() {
        GlobalFree(h);
        CloseClipboard();
        return RealHdropOutcome::Failed("GlobalLock failed".into());
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
    GlobalUnlock(h);
    let ok = !SetClipboardData(CF_HDROP as u32, h).is_null();
    if !ok {
        GlobalFree(h);
    }
    CloseClipboard();
    if ok {
        RealHdropOutcome::Written(GetClipboardSequenceNumber())
    } else {
        RealHdropOutcome::Failed("SetClipboardData failed".into())
    }
}

unsafe fn claim_deferred_files(hwnd: HWND) -> ClaimOutcome {
    if !open_clipboard_with_retry(hwnd) {
        return ClaimOutcome::FailedPreEmpty;
    }
    EmptyClipboard();
    // 延迟渲染(NULL 句柄)的返回值语义(MSDN SetClipboardData):**成功
    // 也返回 NULL**——区分成败必须看 GetLastError(0 = 成功;现场实锚:
    // 旧判定 `!ret.is_null()` 把每一次成功声明都当失败丢弃,剪贴板上
    // 从无 CF_HDROP,文件粘贴链首日起来从未真正接通)。SetLastError(0)
    // 先清零防陈错污染。
    SetLastError(0);
    let ret = SetClipboardData(CF_HDROP as u32, std::ptr::null_mut());
    let claimed = !ret.is_null() || GetLastError() == 0;
    CloseClipboard();
    if claimed {
        ClaimOutcome::Claimed(GetClipboardSequenceNumber())
    } else {
        ClaimOutcome::FailedPostEmpty
    }
}

/// OpenClipboard 带重试(节奏见常量注:10 次尝试 + 递增退避 ~1.1s,
/// R3 捕获加固):全部失败返回 false(放弃 = 本轮无可捕获/写入失败
/// 留痕,不放大)。`owner` = 打开者窗口:**写路径传本泵窗 hwnd、读路径
/// 传 null**(所有权不变量,模块注)——写路径 EmptyClipboard 后属主 =
/// 本窗,SetClipboardData 才有效,WM_RENDERFORMAT 等属主消息才有投递
/// 面;读路径无所有权语义,null 直通。
///
/// # Safety
/// win32 剪贴板 FFI;仅泵线程调用。
unsafe fn open_clipboard_with_retry(owner: HWND) -> bool {
    // 尝试-间隙交替(间隙表 N-1 个 ↔ 尝试数 N:末次失败不再睡眠)
    for backoff_ms in OPEN_BACKOFF_MS {
        if OpenClipboard(owner) != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(backoff_ms));
    }
    OpenClipboard(owner) != 0
}

// ---------------------------------------------------------------------------
// 窗口过程(系统回调;只截四类消息,余者默认过程)
// ---------------------------------------------------------------------------

/// 消息窗过程:WM_CLIPBOARDUPDATE(捕获四闸)/ WM_HOTKEY(剪切板页)/
/// WM_RENDERFORMAT·WM_RENDERALLFORMATS(延迟渲染壳挂载点,Task 10 真
/// 渲染体)。try_borrow_mut 兜底:泵循环持借用期间系统同步派发到本窗的
/// 消息(EmptyClipboard 清场时对前属主即本窗发的 WM_DESTROYCLIPBOARD)
/// 直通默认过程,不 panic 不死锁。未截消息一律默认过程(WM_NCCREATE/
/// WM_CREATE 等)。
unsafe extern "system" fn clip_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let handled = PUMP.with(|cell| -> Option<LRESULT> {
        // 独占借用失败 = 泵循环正在处理命令(见函数注):直通默认过程
        let mut slot = cell.try_borrow_mut().ok()?;
        let ctx = slot.as_mut()?;
        handle_message(ctx, msg, wparam)
    });
    match handled {
        Some(ret) => ret,
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// 消息分派判定(返回 Some = 已截,Some 值即返回值;None = 默认过程)。
fn handle_message(ctx: &mut PumpCtx, msg: u32, wparam: WPARAM) -> Option<LRESULT> {
    if msg == WM_CLIPBOARDUPDATE {
        let seq = unsafe { GetClipboardSequenceNumber() };
        let enabled = ctx.state.clipboard_capture();
        if !should_capture(ctx.last_seq, seq, &ctx.self_writes.set, enabled) {
            // 同 seq / 自写回声 / 开关关:一律只推进基线(开关关期间的
            // 系统变更不致开关翻开后倒灌;自写回声即「record handled」)
            ctx.last_seq = seq;
            return Some(0);
        }
        ctx.last_seq = seq;
        if let Some(id) = capture_and_notify(&ctx.state, &ctx.rt) {
            tracing::debug!(id = %id, "剪切板自动捕获入库");
        }
        return Some(0);
    }
    if msg == WM_HOTKEY && wparam == HOTKEY_ID as usize {
        // Alt+Shift+V → 剪切板页(fire-and-forget:后台 spawn ui,失败
        // 仅 warn;Task 11 落 ui 侧参数接收端,现行构建惰性——模块注)
        crate::uilaunch::open_clipboard_page();
        return Some(0);
    }
    if msg == WM_RENDERALLFORMATS
        || (msg == WM_RENDERFORMAT && wparam == u32::from(CF_HDROP) as usize)
    {
        // 延迟渲染真体(R3):按 pending_deferred 的 entry_id 走 render.rs
        // 决策核心——本机直读装配 / 远端粘贴传输窗口流程(有界 ack 等待,
        // 恒空表);失败渲染空表 + toast,恒回 0(win32 约定:处理即回 0,
        // 成败以 SetClipboardData 是否发生为准)。两消息的剪贴板开合纪律
        // 不同(WM_RENDERFORMAT 剪贴板已隐式打开,**不得**再 OpenClipboard;
        // WM_RENDERALLFORMATS 须自行 Open/Close),纪律面归
        // [`set_hdrop_on_clipboard`] 的 open_first 参。
        return Some(render_deferred_files(ctx, msg == WM_RENDERALLFORMATS));
    }
    None
}

/// 延迟渲染体(R3 粘贴传输窗口模型):壳条目定位 → render.rs 决策 →
/// 按臂分派。**剪贴板线程亲和**:本函数只在泵线程被 wndproc 回调到达
/// (渲染应答必须在属主窗线程 SetClipboardData);远端臂的 ack 等待经
/// PumpCtx 的 daemon 运行时句柄 block_on(多线程运行时句柄可自外部线程
/// block_on,T9 通知桥同句柄),本机臂纯同步零桥接(R3:下载链退役)。
///
/// 口径(失败/远端全部渲染**空 HDROP**——对端粘贴得零文件而非悬挂/坏
/// 句柄,恒回 0):
/// - 槽空(无壳或远端臂已消费):静默空表(单窗口模型的常态重入,
///   无用户动作在途不 toast);
/// - 条目已不在(store 缺席):空表 + toast「条目已不在」,槽消费;
/// - 决策 Fail(壳条目破损):空表 + toast「粘贴拉取失败:<原因>」,槽消费;
/// - 本机条目:存在性过滤装配真表;全缺空表 + toast;槽**保留**(同壳
///   重复渲染幂等,Explorer 逐格式查询各得真表,重复粘贴零成本);
/// - 远端条目(R3):粘贴传输窗口流程([`remote_window_flow`]),槽
///   **消费**(一窗一「复制」)。
fn render_deferred_files(ctx: &mut PumpCtx, render_all: bool) -> LRESULT {
    let Some(shell) = ctx.pending_deferred.clone() else {
        return unsafe { set_hdrop_on_clipboard(ctx.hwnd, render_all, &build_hdrop_bytes(&[])) };
    };
    // R4d 双形态:Entry(超级剪切板路径,查 store)vs Direct(Synshu
    // Ctrl=C 路径,直接文件信息,不经 store——钦定不进超级剪切板)。
    let (entry, entry_label) = match shell {
        DeferredShell::Entry(entry_id) => {
            let Some(entry) = ctx.state.clipboard().get(&entry_id) else {
                // 条目已不在:槽消费(陈旧 id 不滞留)+ toast
                ctx.pending_deferred = None;
                tracing::warn!(id = %entry_id, "延迟渲染:条目已不在,渲染空表");
                crate::notify::notify_one("超级剪切板", "粘贴拉取失败:条目已不在");
                return unsafe { set_hdrop_on_clipboard(ctx.hwnd, render_all, &build_hdrop_bytes(&[])) };
            };
            (entry, format!("entry:{entry_id}"))
        }
        DeferredShell::Direct { claim_id, device } => {
            // 直接形态(R4i):文件清单从 direct claim 单槽取(本渲染路径
            // 已随空真 HDROP 壳退役,保编译齐整;远端文件本机 fs 不可得,
            // name/size 用 claim 面)。claim 陈旧(槽被新 arm 顶掉)按
            // 条目缺席同口径收口。
            let Some(claim) = ctx.state.clip_direct_claim_get(&claim_id) else {
                ctx.pending_deferred = None;
                tracing::warn!(id = %claim_id, "延迟渲染:direct claim 已不在,渲染空表");
                crate::notify::notify_one("超级剪切板", "粘贴拉取失败:条目已不在");
                return unsafe {
                    set_hdrop_on_clipboard(ctx.hwnd, render_all, &build_hdrop_bytes(&[]))
                };
            };
            let files: Vec<crate::clipboard::ClipFile> = claim
                .files
                .iter()
                .map(|f| crate::clipboard::ClipFile {
                    path: f.path.clone(),
                    name: f.name.clone(),
                    size: f.size,
                    mtime: 0,
                })
                .collect();
            let entry = crate::clipboard::ClipEntry {
                id: crate::clipboard::files_entry_id(&device, &files),
                is_files: true,
                files,
                origin_device: device.clone(),
                last_device: device,
                ..Default::default()
            };
            (entry, "direct".to_string())
        }
    };
    let self_device = ctx.state.self_device_id().unwrap_or_default();
    match render_plan(&entry, &self_device) {
        RenderPlan::Fail { reason } => {
            ctx.pending_deferred = None;
            tracing::warn!(id = %entry_label, reason = %reason, "延迟渲染决策失败,渲染空表");
            crate::notify::notify_one("超级剪切板", &format!("粘贴拉取失败:{reason}"));
            unsafe { set_hdrop_on_clipboard(ctx.hwnd, render_all, &build_hdrop_bytes(&[])) }
        }
        RenderPlan::Local { paths } => {
            // 本机条目:直读装配(存在性过滤),即时秒答(R3:零 block_on
            // ——本机臂纯盘面)。槽保留(同壳重复渲染幂等,模块注)。
            let plan = RenderPlan::Local { paths };
            let paths = match render::execute_local_render(&plan) {
                Ok(paths) => {
                    tracing::info!(
                        id = %entry_label,
                        n = paths.len(),
                        "本机条目渲染完成,真 HDROP 已投递(粘贴端从本机路径取件)"
                    );
                    paths
                }
                Err(reason) => {
                    tracing::warn!(id = %entry_label, reason = %reason, "本机渲染失败,渲染空表");
                    crate::notify::notify_one("超级剪切板", &format!("粘贴拉取失败:{reason}"));
                    Vec::new()
                }
            };
            unsafe { set_hdrop_on_clipboard(ctx.hwnd, render_all, &build_hdrop_bytes(&paths)) }
        }
        RenderPlan::RemoteWindow { device } => {
            if render_all {
                // WM_RENDERALLFORMATS(属主窗销毁前补渲染,仅泵收尾路径
                // 可达):进程将亡,不开窗口流程,静默空表;槽状态随泵线
                // 程消亡,无需记账。
                tracing::debug!(id = %entry_label, "延迟渲染收尾补渲染:远端不开窗口流程,空表");
                return unsafe {
                    set_hdrop_on_clipboard(ctx.hwnd, render_all, &build_hdrop_bytes(&[]))
                };
            }
            // 远端:粘贴传输窗口流程(R3 用户钦定)。槽先消费(一窗一
            // 「复制」;后续渲染请求/剪切板翻动不重弹)。
            ctx.pending_deferred = None;
            remote_window_flow(ctx, &entry.id, &device)
        }
    }
}

/// 粘贴传输窗口流程(R3,远端渲染臂;恒回空 HDROP):目标目录三层探测
/// (daemon 侧,渲染前)→ 武装 ack 槽 → uilaunch 唤起 ui
/// `--clipboard-transfer <entry_id>`(目标目录经 `MTDSS_CLIP_TARGET`
/// 环境变量)→ 有界 ≤5s 等 `clipboard.transfer_window_ack` → 收口。
///
/// 顺序纪律:**先武装后唤起**——warm ui 的 ack 可能快于泵臂的下一步,
/// 先 arm 才不丢竞速 ack(resolve 恰配 entry_id 才引爆)。spawn 失败
/// (守卫拦截/ui 缺席)即拆槽收口:没有进程会来 ack,等待是纯悬挂。
/// 超时同口径:拆槽(迟到 ack 落空)+ toast。真件下载归窗口(经
/// `clipboard.transfer_start` 直落目标目录),渲染面零下载零落盘。
fn remote_window_flow(ctx: &mut PumpCtx, entry_id: &str, device: &str) -> LRESULT {
    tracing::info!(id = %entry_id, device, "远端渲染:粘贴传输窗口流程开始(渲染面零下载)");
    // 目标目录三层探测(watchdog 线程 800ms 硬预算)。
    // **探测兼做粘贴意图过滤器(R4b 用户钦定:只有真粘贴才有弹窗)**:
    // 探测失败(前台非 Explorer/桌面——向日葵触碰剪贴板、格式探测类
    // 读取)= 非真消费 → **拒渲**:不 SetClipboardData(win32 语义:属主
    // 不应答则本次取数落空,延迟声明保留)、不消费壳、不开窗、无 toast。
    // 真 Ctrl+V/手动粘贴时前台必是文件夹/桌面,探测必成功,窗口才走。
    let target = paste_target::detect_paste_target();
    let Some(target) = target else {
        tracing::debug!(
            id = %entry_id,
            "目标目录探测失败(前台非粘贴目标):按非真粘贴拒渲,壳保留"
        );
        // 拒渲 = 恒回 0 不调 SetClipboardData(与空表应答的区别:空表会
        // 把延迟声明置换成真实空数据,壳就此失效;拒渲保声明存续)。
        return 0;
    };
    tracing::info!(
        id = %entry_id,
        target = target.display().to_string(),
        "目标目录探测收口"
    );
    // 先武装 ack 槽(顺序纪律,模块注),再唤起
    let rx = ctx.state.clip_transfer_ack_arm(entry_id);
    let spawned = crate::uilaunch::open_clipboard_transfer_window(entry_id, Some(&target));
    if !spawned {
        // 唤起失败:拆槽收口,不等一个不可能到来的 ack
        ctx.state.clip_transfer_ack_disarm(entry_id);
        tracing::warn!(id = %entry_id, "传输窗口唤起失败(spawn 面)");
        crate::notify::notify_one("超级剪切板", "粘贴传输窗口唤起失败");
        return unsafe { set_hdrop_on_clipboard(ctx.hwnd, false, &build_hdrop_bytes(&[])) };
    }
    // 有界 ack 等待(≤5s;catch_unwind 吞 block_on 面运行时收尾瞬窗
    // panic——渲染照走空表 + toast,泵线程不带 panic 溅 stderr)
    let wait = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ctx.rt
            .block_on(async { tokio::time::timeout(RENDER_ACK_WAIT, rx).await })
    }));
    match wait {
        Ok(Ok(Ok(()))) => {
            tracing::info!(id = %entry_id, "传输窗口已应答(ack),渲染空 HDROP 收口");
        }
        Ok(Ok(Err(_)) | Err(_)) => {
            // 超时 / oneshot 断开(槽被旁路拆走):拆槽 + 唤起失败口径
            ctx.state.clip_transfer_ack_disarm(entry_id);
            tracing::warn!(id = %entry_id, "传输窗口 ack 超时/断开");
            crate::notify::notify_one("超级剪切板", "粘贴传输窗口唤起失败");
        }
        Err(_) => {
            // block_on panic(运行时收尾瞬窗):同唤起失败口径
            ctx.state.clip_transfer_ack_disarm(entry_id);
            tracing::warn!(id = %entry_id, "ack 等待排程 panic(运行时收尾瞬窗?)");
            crate::notify::notify_one("超级剪切板", "粘贴传输窗口唤起失败");
        }
    }
    // 渲染面恒空 HDROP(真件由窗口经 clipboard.transfer_start 直落目标
    // 目录;Explorer 粘贴零文件、不悬挂)。WM_RENDERFORMAT 路径(render_
    // all=false:收尾补渲染臂在调用方提前折返,不走本流程)。
    unsafe { set_hdrop_on_clipboard(ctx.hwnd, false, &build_hdrop_bytes(&[])) }
}

/// 把 CF_HDROP 字节块挂上剪贴板(渲染应答的收口 FFI;返回值恒 0——
/// win32 约定 WM_RENDERFORMAT 处理即回 0,成败以 SetClipboardData 是否
/// 发生为准,系统据此删除/保留格式)。分配/锁定/Set 失败路径 GlobalFree
/// 回收;Set 成功句柄移交系统(write_clipboard_text 同款所有权纪律)。
///
/// 开合纪律(win32 延迟渲染语义,两消息不同):
/// - `open_first = false`(WM_RENDERFORMAT):剪贴板已随渲染请求**隐式
///   打开**,不得 OpenClipboard/EmptyClipboard(MSDN WM_RENDERFORMAT
///   remarks),SetClipboardData 直调;
/// - `open_first = true`(WM_RENDERALLFORMATS,窗销毁前全格式补渲染):
///   须以属主窗 OpenClipboard → Set → CloseClipboard 配对。
///
/// # Safety
/// win32 剪贴板 FFI;仅泵线程调用(`hwnd` = 泵窗句柄)。
unsafe fn set_hdrop_on_clipboard(hwnd: HWND, open_first: bool, bytes: &[u8]) -> LRESULT {
    let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if h.is_null() {
        return 0;
    }
    let p = GlobalLock(h);
    if p.is_null() {
        GlobalFree(h);
        return 0;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
    GlobalUnlock(h);
    let mut opened = false;
    if open_first {
        if OpenClipboard(hwnd) == 0 {
            GlobalFree(h);
            return 0;
        }
        opened = true;
    }
    if SetClipboardData(CF_HDROP as u32, h).is_null() {
        GlobalFree(h);
        if opened {
            CloseClipboard();
        }
        return 0;
    }
    if opened {
        CloseClipboard();
    }
    0
}

#[cfg(all(test, windows))]
mod tests {
    use super::{parse_hdrop_wide, should_capture, SelfWrites, OPEN_ATTEMPTS, OPEN_BACKOFF_MS, SELF_WRITES_CAP};
    use std::collections::HashSet;
    use std::path::PathBuf;

    /// OpenClipboard 重试节奏(R3 捕获加固钉面):间隙表长度 = 尝试数-1,
    /// 总和钉在 ~1s 量级(900-1300ms 窗)——远程桌面争持抵抗力与写路径
    /// 最坏失败耗时的双界。
    #[test]
    fn open_backoff_budget() {
        assert_eq!(
            OPEN_BACKOFF_MS.len(),
            OPEN_ATTEMPTS - 1,
            "间隙表恰配尝试数"
        );
        let total: u64 = OPEN_BACKOFF_MS.iter().sum();
        assert!(
            (900..=1300).contains(&total),
            "退避总和 ~1s 量级,得 {total}ms"
        );
        // 递增性:逐项不降(升级节奏)
        for pair in OPEN_BACKOFF_MS.windows(2) {
            assert!(pair[0] < pair[1], "退避递增: {pair:?}");
        }
    }

    /// should_capture 四臂矩阵(brief Step 1:同 seq 丢 / 自写丢 /
    /// 开关关丢 / 新 seq 收)。
    #[test]
    fn should_capture_matrix() {
        let writes: HashSet<u32> = [7u32, 8].into_iter().collect();
        // 新 seq ∧ 非自写 ∧ 开关开 → 收
        assert!(should_capture(10, 11, &writes, true), "新 seq 必收");
        // 同 seq 去重(重复 WM_CLIPBOARDUPDATE)
        assert!(!should_capture(10, 10, &writes, true), "同 seq 必丢");
        // 自写回声(seq 在记录表)
        assert!(!should_capture(10, 7, &writes, true), "自写 seq 必丢");
        assert!(!should_capture(10, 8, &writes, true), "自写 seq 必丢");
        // 开关关:一律只推进基线不捕获
        assert!(!should_capture(10, 11, &writes, false), "开关关必丢");
        assert!(!should_capture(10, 10, &writes, false), "开关关+同 seq 必丢");
        // 开关关但 seq 在自写表(同帧叠加)→ 仍 false
        assert!(!should_capture(10, 7, &writes, false), "开关关+自写必丢");
        // 空自写表(从未写过)不误伤
        let empty: HashSet<u32> = HashSet::new();
        assert!(should_capture(0, 1, &empty, true), "空表不误伤");
    }

    /// HDROP 宽表解析:多路径 + 收尾双 NUL(brief Step 1:内存构造
    /// DOUBLE_NULL_TERMINATED 宽串表往返)。
    #[test]
    fn parse_hdrop_wide_multi_path_with_terminator() {
        let mut wide: Vec<u16> = "C:\\a.txt\0D:\\b dir\\图.png\0"
            .encode_utf16()
            .collect();
        wide.push(0); // 收尾双 NUL 终结(字面量尾粒 + 手补一粒)
        let out = parse_hdrop_wide(&wide);
        assert_eq!(
            out,
            vec![
                PathBuf::from("C:\\a.txt"),
                PathBuf::from("D:\\b dir\\图.png"),
            ],
            "双路径表往返"
        );
    }

    /// 解析边界:空输入 / 单路径 / 截断无终结 / 首粒即 NUL / 终结后余量。
    #[test]
    fn parse_hdrop_wide_edges() {
        // 空输入 → 空表
        assert!(parse_hdrop_wide(&[]).is_empty(), "空输入空表");
        // 单路径 + 双 NUL
        let one: Vec<u16> = "C:\\x\0\0".encode_utf16().collect();
        assert_eq!(parse_hdrop_wide(&one), vec![PathBuf::from("C:\\x")]);
        // 截断(无终结双 NUL):残段照收(防御面)
        let cut: Vec<u16> = "C:\\x\0C:\\y".encode_utf16().collect();
        assert_eq!(
            parse_hdrop_wide(&cut),
            vec![PathBuf::from("C:\\x"), PathBuf::from("C:\\y")],
            "截断输入残段不丢"
        );
        // 首粒即 NUL(畸表):首个空段即终结 → 空表(不向后读垃圾)
        let junk: Vec<u16> = vec![0, 0x41, 0];
        assert!(parse_hdrop_wide(&junk).is_empty(), "畸表不产路径");
        // 终结后的分配余量垃圾不读(空段截断语义)
        let slack: Vec<u16> = "C:\\ok.txt\0\0"
            .encode_utf16()
            .chain([0x4142, 0x4344, 0])
            .collect();
        assert_eq!(
            parse_hdrop_wide(&slack),
            vec![PathBuf::from("C:\\ok.txt")],
            "终结后余量不读"
        );
    }

    /// 自写记录有界:FIFO 逐出(>16 挤最老)、重复记同 seq 不重复占位。
    #[test]
    fn self_writes_bounded_fifo() {
        let mut w = SelfWrites::default();
        for seq in 0..(SELF_WRITES_CAP as u32) {
            w.remember(seq);
        }
        assert_eq!(w.order.len(), SELF_WRITES_CAP, "帽内不逐出");
        assert!(w.set.contains(&0), "全在");
        // 第 17 记:挤掉 0
        w.remember(100);
        assert_eq!(w.order.len(), SELF_WRITES_CAP, "有界 16");
        assert!(!w.set.contains(&0), "最老被逐出");
        assert!(w.set.contains(&1), "次老仍在");
        assert!(w.set.contains(&100), "最新在场");
        // 重复记同 seq:不扩位不挤人
        w.remember(100);
        assert_eq!(w.order.len(), SELF_WRITES_CAP, "重复记不扩位");
        assert!(w.set.contains(&1), "重复记不逐出他人");
    }
}
