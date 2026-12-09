//! 粘贴目标目录探测(V4-2 R3 粘贴传输窗口模型的探测面)。
//!
//! 远端条目渲染(WM_RENDERFORMAT)唤起传输窗口前,daemon 侧判「这次
//! 粘贴要落进哪个目录」。三层(pump 线程的渲染应答上下文里,前台窗 =
//! 粘贴目标):
//! - **层 (a)**:前台 HWND 与 ShellWindows COM 枚举(IWebBrowser2)逐窗
//!   HWND 比对 → 命中窗的 LocationURL(file:// → 本地路径)。可靠主路:
//!   Explorer 的真实当前目录,标题栏形态与「显示完整路径」设置无关;
//! - **层 (b)**:枚举未命中而前台类名是 CabinetWClass/ExploreWClass →
//!   窗口标题按**无歧义绝对路径形态**兜底(驱动器盘符 + 斜杠或 UNC 双
//!   反斜杠打头才收;纯文件夹名/「文件资源管理器」字样等不可解析形态
//!   一律放落,宁可失败不猜);
//! - **层 (c)**:前台是桌面(Progman/WorkerW)→ 已知文件夹 FOLDERID_
//!   Desktop。
//!
//! **无退路(用户钦定)**:三层全失败不存在选择器回退——探测结果经
//! `MTDSS_CLIP_TARGET=!error` 哨兵交给窗口,窗口显「无法确定粘贴目标」
//! 即自退;渲染面照常空 HDROP + ack 收口。
//!
//! ## 线程与预算(泵线程活性的红线)
//!
//! COM 调用可能被挂死的 shell 拖住,而渲染应答必须回到泵线程(剪贴板
//! 线程亲和)——探测**整体跑在专用短命线程**(watchdog 线程 + channel:
//! `recv_timeout(800ms)` 硬预算,超时即按层失败放行渲染;挂死线程泄漏
//! 是挂死 shell 的对价,泵线程永不陪绑),探测线程自带
//! `CoInitializeEx(COINIT_APARTMENTTHREADED)` + 配对 `CoUninitialize`。
//! 泵线程本体在启动时也做一次性 STA 初始化(clipwin_thread,消息窗 +
//! STA 的规范形态;探测的 COM 面在本模块线程内闭合,不跨套间)。
//!
//! ## 纯缝(全平台编译,Linux CI 可测)
//!
//! [`decide_paste_target`](层选择:纯函数,输入全注入)/
//! [`parse_title_path`](层 b 的标题判型)/[`file_url_to_path`](层 a 的
//! file:// URL 还原)三缝纯函数——FFI 采集面(GetForegroundWindow/类名/
//! 标题/ShellWindows 枚举/已知文件夹)全在 `cfg(windows)` 门内。消费面
//! 只有 clipwin 泵(Windows),非 Windows lib 面 dead,cfg_attr 门沿
//! render::build_hdrop_bytes 先例。

use std::path::PathBuf;
use std::time::Duration;

/// 探测预算(硬界):watchdog 通道 `recv_timeout` 上界——COM 挂死 shell
/// 时渲染面至多等这么久,超时 = 层失败(无退路口径,空 HDROP 照回)。
#[cfg_attr(not(windows), allow(dead_code))] // 消费面 = cfg(windows) ffi 探测入口
pub(crate) const TARGET_DETECT_BUDGET: Duration = Duration::from_millis(800);

/// 探测裁决(纯函数产物):
/// - `Folder(dir)`:粘贴目标目录已定(直接进 `MTDSS_CLIP_TARGET`);
/// - `Error`:三层全失败——无退路,`!error` 哨兵交窗口自退。
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum TargetDecision {
    Folder(PathBuf),
    Error,
}

/// 层选择(纯函数,输入全注入,单测直驱;优先序 (a)→(c)→(b)→失败:
/// 枚举命中最可靠;桌面类名次之(判定零歧义);标题兜底最后(形态可
/// 猜性最高)):
/// - `shell_hit` 在场 → Folder(层 a,已还原成本地路径);
/// - 前景类名拿不到 → Error(层 b/c 都要类名参与判型);
/// - Progman/WorkerW → desktop_dir 在场即 Folder,缺席 Error(层 c);
/// - CabinetWClass/ExploreWClass → 标题无歧义绝对路径形态才收(层 b),
///   其余 Error(纯文件夹名/「文件资源管理器」字样不猜);
/// - 其余类名(Edge/记事本/终端/…)→ Error(粘贴目标不是文件夹)。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn decide_paste_target(
    shell_hit: Option<PathBuf>,
    fg_class: Option<&str>,
    fg_title: &str,
    desktop_dir: Option<PathBuf>,
) -> TargetDecision {
    // 层 (a):ShellWindows 枚举命中(前台 HWND 恰配)直接收
    if let Some(dir) = shell_hit {
        if !dir.as_os_str().is_empty() {
            return TargetDecision::Folder(dir);
        }
    }
    let Some(class) = fg_class else {
        return TargetDecision::Error;
    };
    // 层 (c):桌面(图标面/壁纸面两种宿主窗)
    if class == "Progman" || class == "WorkerW" {
        return match desktop_dir {
            Some(dir) if !dir.as_os_str().is_empty() => TargetDecision::Folder(dir),
            _ => TargetDecision::Error,
        };
    }
    // 层 (b):Explorer 框窗(含旧版类名)标题兜底——无歧义才收
    if class == "CabinetWClass" || class == "ExploreWClass" {
        return match parse_title_path(fg_title) {
            Some(dir) => TargetDecision::Folder(dir),
            None => TargetDecision::Error,
        };
    }
    TargetDecision::Error
}

/// 层 (b) 标题判型(纯函数):**无歧义绝对路径形态**才收——
/// - 首尾空白裁掉;空/超长(>1024)/携换行或 NUL → None(标题是多段拼
///   接物,不可能是单一路径);
/// - 绝对形态 = 盘符 + 冒号 + 斜杠(`C:\…`/`C:/…`,裸 `C:` 盘根无斜杠
///   不收——PathBuf 的盘相对语义是另一个目录,猜测面)或 UNC 双反斜杠
///   打头(`\\srv\share\…`);其余(纯文件夹名、「文件资源管理器」、文
///   档名等)→ None 放落;
/// - 不碰盘不校验存在性:标题所指目录可能已被删/改名,存在性由传输引
///   擎落盘面自会呈现(报错在窗口内可见,不静默猜别处)。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn parse_title_path(title: &str) -> Option<PathBuf> {
    let t = title.trim();
    if t.is_empty() || t.len() > 1024 {
        return None;
    }
    if t.contains('\n') || t.contains('\r') || t.contains('\0') {
        return None;
    }
    let b = t.as_bytes();
    let drive_form =
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    let unc_form = t.starts_with("\\\\");
    if drive_form || unc_form {
        Some(PathBuf::from(t))
    } else {
        None
    }
}

/// 层 (a) 的 file:// URL 还原(纯函数;IWebBrowser2::LocationURL 产物):
/// - `file:///C:/dir%20name/x.txt`(本地):剥 `file://` + 单斜杠 →
///   percent-decode → `/` → `\`;
/// - `file://srv/share/dir`(UNC):剥 `file://` → percent-decode →
///   `/` → `\` → 前补 `\\`;
/// - 非 file:// 前缀(http 等)→ None(壳窗非文件夹面);`#`/`?` 后缀
///   防御性剥除;decode 后 UTF-8 不合法段 lossy(路径出现 U+FFFD 的现实
///   概率≈0,不另设失败臂)。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn file_url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // 防御:query/fragment 剥除(LocationURL 惯不带,防御拖尾)
    let rest = match rest.find(['#', '?']) {
        Some(i) => &rest[..i],
        None => rest,
    };
    if rest.is_empty() {
        return None;
    }
    let decoded = percent_decode(rest);
    if let Some(local) = decoded.strip_prefix('/') {
        // 本地形态:file:///C:/… → /C:/… → C:/…
        let p = local.replace('/', "\\");
        if p.len() < 2 {
            return None; // 只剩 `\` 之类,不是路径
        }
        Some(PathBuf::from(p))
    } else {
        // UNC 形态:file://srv/share/… → \\srv\share\…
        let p = decoded.replace('/', "\\");
        if p.is_empty() {
            return None;
        }
        Some(PathBuf::from(format!("\\\\{p}")))
    }
}

/// 最小 percent-decoder(%XX 十六进制逐字节还原;非法 `%` 序列原样保留
/// ——防御面,不因拖尾 `%` 丢整串;`+` 不转空格:路径 URL 不是表单编
/// 码)。
#[cfg_attr(not(windows), allow(dead_code))]
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // %XX:须再有两字节可读,且两 nibble 都合法;否则原样保留
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------------
// FFI 采集面(仅 Windows 编译;消费面 = clipwin 泵臂)
// ---------------------------------------------------------------------------

// ---------- 粘贴完成选中(R4s 用户钦定) ----------

/// 粘贴完成后在资源管理器里高亮刚落地的文件(Explorer 原生 Ctrl+V 后
/// 选中同款观感)。独立 STA 线程(pump 不吃 COM 时延,探测同款形态),
/// 500ms 起步延迟给视图刷新留窗;失败静默——选中是锦上添花,绝不反噬
/// 粘贴链(调用点 = clipwin PasteBack 臂 HDROP 写成功后)。
#[cfg(windows)]
pub(crate) fn select_pasted_in_explorer(dir: std::path::PathBuf, names: Vec<String>) {
    let _ = std::thread::Builder::new()
        .name("mtdss-clip-select".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            select_once(&dir, &names);
        });
}

/// 单轮:STA → ShellWindows 枚举 → LocationURL 还原路径与目标目录比对
/// (大小写不敏感)→ 命中窗 Document→IShellFolderViewDual→Items 按名
/// 匹配 → SelectItem(SELECT|FOCUSED|ENSUREVISIBLE|DESELECTOTHERS)。
/// 选中态 SVSI 常量取 Windows SDK 值(FOCUSED=16/DESELECTOTHERS=4)。
#[cfg(windows)]
fn select_once(dir: &std::path::Path, names: &[String]) {
    use windows::core::Interface;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_LOCAL_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Variant::{
        VariantClear, VARIANT, VARIANT_0, VARIANT_0_0, VT_DISPATCH, VT_I4,
    };
    use windows::Win32::UI::Shell::{
        IShellFolderViewDual, IShellWindows, ShellWindows, SVSI_DESELECTOTHERS, SVSI_ENSUREVISIBLE,
        SVSI_FOCUSED, SVSI_SELECT,
    };

    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let norm = |p: &std::path::Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    let target = norm(dir);
    let flags = SVSI_SELECT.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0 | SVSI_DESELECTOTHERS.0;
    'outer: {
        let Ok(shell) = (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_LOCAL_SERVER) }) else {
            break 'outer;
        };
        let Ok(count) = (unsafe { shell.Count() }) else {
            break 'outer;
        };
        for i in 0..count {
            // Item(i) 的 i4 VARIANT(探测枚举同款手工铺)。
            let mut idx = VARIANT::default();
            // SAFETY: union 裸指针重解释(同 shell_windows_folder_for)。
            unsafe {
                let slot = &mut idx.Anonymous as *mut VARIANT_0 as *mut VARIANT_0_0;
                (*slot).vt = VT_I4;
                (*slot).Anonymous.lVal = i;
            }
            let Ok(disp) = (unsafe { shell.Item(&idx) }) else {
                continue;
            };
            let Ok(browser) = disp.cast::<windows::Win32::UI::Shell::IWebBrowser2>() else {
                continue;
            };
            let Ok(url) = (unsafe { browser.LocationURL() }) else {
                continue;
            };
            let Some(p) = file_url_to_path(&url.to_string()) else {
                continue;
            };
            if norm(&p) != target {
                continue;
            }
            let Ok(doc) = (unsafe { browser.Document() }) else {
                continue;
            };
            let Ok(view) = doc.cast::<IShellFolderViewDual>() else {
                continue;
            };
            // Folder()->Items():dual 无直接 Items,经 Folder 对象取集合。
            let Ok(items) = (unsafe { view.Folder().and_then(|f| f.Items()) }) else {
                continue;
            };
            let Ok(n) = (unsafe { items.Count() }) else {
                continue;
            };
            let mut picked = 0usize;
            for j in 0..n {
                let mut jx = VARIANT::default();
                // SAFETY: 同上。
                unsafe {
                    let slot = &mut jx.Anonymous as *mut VARIANT_0 as *mut VARIANT_0_0;
                    (*slot).vt = VT_I4;
                    (*slot).Anonymous.lVal = j;
                }
                let Ok(item) = (unsafe { items.Item(&jx) }) else {
                    continue;
                };
                let Ok(path) = (unsafe { item.Path() }) else {
                    continue;
                };
                let base = std::path::Path::new(&path.to_string())
                    .file_name()
                    .map(|b| b.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !names.iter().any(|nm| nm.eq_ignore_ascii_case(&base)) {
                    continue;
                }
                // SelectItem 收 VARIANT(FolderItem 的 dispatch 包装);
                // 用毕 VariantClear 配对(引用计数不泄漏)。
                let mut v = VARIANT::default();
                // SAFETY: VT_DISPATCH 变体持接口裸指针(AddRef 语义由
                // VARIANT 所有权约定;Clear 配对回收)。
                unsafe {
                    let slot = &mut v.Anonymous as *mut VARIANT_0 as *mut VARIANT_0_0;
                    (*slot).vt = VT_DISPATCH;
                    (*slot).Anonymous.pdispVal =
                        core::mem::transmute::<*mut core::ffi::c_void, core::mem::ManuallyDrop<Option<windows::Win32::System::Com::IDispatch>>>(
                            windows::core::Interface::as_raw(&item),
                        );
                }
                let sel = unsafe { view.SelectItem(&v, flags) };
                let _ = unsafe { VariantClear(&mut v) };
                if sel.is_ok() {
                    picked += 1;
                }
            }
            if picked > 0 {
                tracing::info!(dir = %dir.display(), picked, "粘贴完成:Explorer 已选中落地文件");
            }
            return;
        }
    }
    if com_ok {
        unsafe { CoUninitialize() };
    }
}

#[cfg(windows)]
mod ffi {
    use std::path::PathBuf;

    use windows::core::Interface;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_LOCAL_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VT_I4};
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, IShellWindows, IWebBrowser2, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath,
        ShellWindows,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    };

    use super::{decide_paste_target, file_url_to_path, TargetDecision, TARGET_DETECT_BUDGET};

    /// 探测入口(watchdog 预算内;泵臂调用):探测整体在专用短命线程
    /// (COM 挂死 shell 不拖泵,模块注),channel + `recv_timeout` 硬预算
    /// 收口;spawn 失败/超时/三层全失败一律 None(层失败 → `!error` 哨兵
    /// 交窗口)。
    pub(crate) fn detect_paste_target() -> Option<PathBuf> {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("mtdss-clip-target".into())
            .spawn(move || {
                let _ = tx.send(detect_once());
            });
        match spawned {
            Ok(_) => {}
            // 线程起不来:探测面整体缺席(与三层失败同口径,不放大)
            Err(err) => {
                tracing::warn!(%err, "目标目录探测线程启动失败");
                return None;
            }
        }
        match rx.recv_timeout(TARGET_DETECT_BUDGET) {
            Ok(hit) => hit,
            Err(_) => {
                tracing::warn!(budget_ms = TARGET_DETECT_BUDGET.as_millis() as u64,
                    "目标目录探测超预算(shell 可能挂死),按失败处理");
                None
            }
        }
    }

    /// 探测单轮(专用线程内):STA 初始化(配对 Uninit)→ FFI 采集三面
    /// → 纯缝裁决。任何采集失败都折进对应 None 输入,裁决面统一收口。
    fn detect_once() -> Option<PathBuf> {
        // STA(消息窗泵线程同款形态):S_OK/S_FALSE 都算成功,均须配对
        // CoUninitialize;失败(RPC_E_*)不拦——本线程 COM 面随后会自然
        // 报错,折进 None。
        let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let out = detect_with_com();
        if com_ok {
            unsafe { CoUninitialize() };
        }
        out
    }

    /// COM 就绪后的采集 + 裁决。
    fn detect_with_com() -> Option<PathBuf> {
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() {
            tracing::debug!("目标目录探测:无前台窗,按失败");
            return None;
        }
        let (class, title) = foreground_class_title(fg);
        let shell_hit = shell_windows_folder_for(fg);
        // 桌面已知文件夹(廉价 FFI,恒取;裁决面只在 Progman/WorkerW 臂
        // 消费——纯函数输入全集注入,单测可复现)
        let desktop_dir = desktop_known_dir();
        tracing::debug!(
            class = class.as_deref().unwrap_or(""),
            title = %title,
            shell = if shell_hit.is_some() { "hit" } else { "miss" },
            "目标目录探测采集完成"
        );
        match decide_paste_target(shell_hit, class.as_deref(), &title, desktop_dir) {
            TargetDecision::Folder(dir) => Some(dir),
            TargetDecision::Error => None,
        }
    }

    /// 前景窗类名 + 标题(GetClassNameW/GetWindowTextW;拿不到 = None/空)。
    fn foreground_class_title(fg: HWND) -> (Option<String>, String) {
        let mut buf = [0u16; 256];
        let class = unsafe { GetClassNameW(fg, &mut buf) };
        let class = if class > 0 {
            String::from_utf16_lossy(&buf[..class.min(256) as usize])
        } else {
            String::new()
        };
        let len = unsafe { GetWindowTextLengthW(fg) };
        let title = if len > 0 {
            let mut buf = vec![0u16; (len as usize + 1).min(2048)];
            let got = unsafe { GetWindowTextW(fg, &mut buf) };
            if got > 0 {
                String::from_utf16_lossy(&buf[..got.min(buf.len() as i32) as usize])
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        (if class.is_empty() { None } else { Some(class) }, title)
    }

    /// 层 (a):ShellWindows COM 枚举(CLSID_ShellWindows 本地服务器)→
    /// 逐窗 IWebBrowser2 → HWND 恰配前台 → LocationURL 还原本地路径。
    /// 任何一窗解不开(cast/HWND/URL 失败)都跳过继续,枚举尽未命中 =
    /// None(层 b 兜底)。枚举期间 shell 挂死由 watchdog 预算收口(模块注)。
    fn shell_windows_folder_for(fg: HWND) -> Option<PathBuf> {
        let shell: IShellWindows =
            unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER) }.ok()?;
        let count = match unsafe { shell.Count() } {
            Ok(n) => n,
            Err(_) => return None,
        };
        for i in 0..count {
            // Item(i) 的 i4 VARIANT(手工铺:windows 无整型 VARIANT 构造
            // 器;嵌套 union 字段经裸指针写——ManuallyDrop 的 DerefMut 不
            // 自动下沉,default() 已零化,vt/lVal 顺序落位即合法 i4 变体;
            // VT_I4 无堆面,丢弃零回收)
            let mut idx = VARIANT::default();
            // SAFETY: union 裸指针重解释 + 字段写,全程本线程持有。
            unsafe {
                let slot = &mut idx.Anonymous as *mut VARIANT_0 as *mut VARIANT_0_0;
                (*slot).vt = VT_I4;
                (*slot).Anonymous.lVal = i;
            }
            let Ok(disp) = (unsafe { shell.Item(&idx) }) else {
                continue;
            };
            let Ok(browser) = disp.cast::<IWebBrowser2>() else {
                continue; // 非浏览器壳窗(如 Edge 托管面):跳过
            };
            // SAFETY: COM 接口调用;HWND() 返回壳窗顶层句柄(SHANDLE_PTR)。
            let Ok(hwnd) = (unsafe { browser.HWND() }) else {
                continue;
            };
            if hwnd.0 != fg.0 as isize {
                continue;
            }
            let Ok(url) = (unsafe { browser.LocationURL() }).map(|u| u.to_string()) else {
                continue;
            };
            if let Some(p) = file_url_to_path(&url) {
                tracing::info!(dir = %p.display(), "目标目录探测:ShellWindows 命中(层 a)");
                return Some(p);
            }
        }
        None
    }

    /// 层 (c) 的桌面已知文件夹(SHGetKnownFolderPath + CoTaskMemFree 配对;
    /// KF_FLAG_DEFAULT(0) = 常规语义)。
    fn desktop_known_dir() -> Option<PathBuf> {
        // SAFETY: FFI 输出 PWSTR 由 CoTaskMemFree 释放;失败路径指针为
        // null 无释放面(.ok()? 先行)。
        let path =
            unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None) }.ok()?;
        // SAFETY: PWSTR 指向 NUL 终结 UTF-16(SHGetKnownFolderPath 成功
        // 契约),to_string 读至终结符。
        let s = unsafe { path.to_string() }.ok();
        // SAFETY: path 非 null(SHGetKnownFolderPath 成功产物),配对释放。
        unsafe { CoTaskMemFree(Some(path.as_ptr().cast())) };
        s.map(PathBuf::from)
    }
}

#[cfg(windows)]
pub(crate) use ffi::detect_paste_target;

#[cfg(test)]
mod tests {
    use super::*;

    /// 层选择矩阵:shell 命中直收(空路径不收)/ 无类名失败 / 桌面两臂 /
    /// Explorer 标题兜底两态 / 异类名失败。
    #[test]
    fn decide_matrix() {
        use TargetDecision::{Error, Folder};
        // 层 a:命中直收
        assert_eq!(
            decide_paste_target(Some(PathBuf::from("C:\\a")), Some("CabinetWClass"), "标题", None),
            Folder(PathBuf::from("C:\\a")),
            "shell 命中最优先"
        );
        // 层 a 命中但空路径:不作数,落到类名臂(桌面)
        assert_eq!(
            decide_paste_target(Some(PathBuf::new()), Some("Progman"), "", Some(PathBuf::from("C:\\Users\\x\\Desktop"))),
            Folder(PathBuf::from("C:\\Users\\x\\Desktop")),
            "空 shell 命中不冒充层 a"
        );
        // 前景类名拿不到:失败(层 b/c 都要类名)
        assert_eq!(decide_paste_target(None, None, "随便", None), Error);
        // 层 c:桌面
        assert_eq!(
            decide_paste_target(None, Some("Progman"), "", Some(PathBuf::from("D:\\Desktop"))),
            Folder(PathBuf::from("D:\\Desktop"))
        );
        assert_eq!(
            decide_paste_target(None, Some("WorkerW"), "", Some(PathBuf::from("D:\\Desktop"))),
            Folder(PathBuf::from("D:\\Desktop"))
        );
        // 层 c:桌面但已知文件夹缺席 → 失败
        assert_eq!(decide_paste_target(None, Some("Progman"), "", None), Error);
        // 层 b:Explorer 类名 + 无歧义标题
        assert_eq!(
            decide_paste_target(None, Some("CabinetWClass"), "C:\\工作\\报告", None),
            Folder(PathBuf::from("C:\\工作\\报告"))
        );
        // 层 b:Explorer 类名 + 纯文件夹名(不可解析)→ 失败(不猜)
        assert_eq!(
            decide_paste_target(None, Some("CabinetWClass"), "报告", None),
            Error
        );
        // 层 b:旧版类名同门
        assert_eq!(
            decide_paste_target(None, Some("ExploreWClass"), "\\\\srv\\share", None),
            Folder(PathBuf::from("\\\\srv\\share"))
        );
        // 异类名(Edge/记事本):失败
        assert_eq!(
            decide_paste_target(None, Some("Chrome_WidgetWin_1"), "C:\\x", None),
            Error
        );
    }

    /// 标题判型:盘符形态(正反斜杠)收;裸 `C:` 不收;UNC 收;空/超长/
    /// 换行/纯名放落。
    #[test]
    fn title_parse_matrix() {
        assert_eq!(
            parse_title_path("C:\\工作\\报告"),
            Some(PathBuf::from("C:\\工作\\报告"))
        );
        assert_eq!(
            parse_title_path("C:/dir/x"),
            Some(PathBuf::from("C:/dir/x"))
        );
        assert_eq!(
            parse_title_path("\\\\srv\\share"),
            Some(PathBuf::from("\\\\srv\\share"))
        );
        // 裸盘根无斜杠:不收(盘相对语义歧义)
        assert_eq!(parse_title_path("C:"), None);
        // 纯文件夹名 / 「文件资源管理器」/ 空白:放落
        assert_eq!(parse_title_path("报告"), None);
        assert_eq!(parse_title_path("文件资源管理器"), None);
        assert_eq!(parse_title_path("   "), None);
        // 换行(N 标题拼接物):放落
        assert_eq!(parse_title_path("C:\\a\nC:\\b"), None);
        // 超长:放落
        let long = format!("C:\\{}", "x".repeat(1100));
        assert_eq!(parse_title_path(&long), None);
        // 前后空白裁掉后仍是路径形态:收
        assert_eq!(
            parse_title_path("  C:\\x  "),
            Some(PathBuf::from("C:\\x"))
        );
    }

    /// file:// URL 还原:本地 / UNC / 带 %20 空格 / 非 file 前缀 / 空。
    #[test]
    fn url_convert_matrix() {
        assert_eq!(
            file_url_to_path("file:///C:/dir/x.txt"),
            Some(PathBuf::from("C:\\dir\\x.txt"))
        );
        assert_eq!(
            file_url_to_path("file:///C:/dir%20name/%E6%8A%A5%E5%91%8A"),
            Some(PathBuf::from("C:\\dir name\\报告"))
        );
        assert_eq!(
            file_url_to_path("file://srv/share/dir"),
            Some(PathBuf::from("\\\\srv\\share\\dir"))
        );
        // 拖尾斜杠:还原为拖尾反斜杠(合法目录路径)
        assert_eq!(
            file_url_to_path("file:///C:/dir/"),
            Some(PathBuf::from("C:\\dir\\"))
        );
        // http 面(非文件夹壳窗):放落
        assert_eq!(file_url_to_path("https://example.com/x"), None);
        // 空路径:放落
        assert_eq!(file_url_to_path("file://"), None);
        assert_eq!(file_url_to_path("file:///"), None);
    }

    /// percent-decoder:常规还原 / 非法 `%` 序列原样保留 / `+` 不转空格。
    #[test]
    fn percent_decode_matrix() {
        assert_eq!(super::percent_decode("a%20b"), "a b");
        assert_eq!(super::percent_decode("%E6%8A%A5"), "报");
        // 非法序列(拖尾 %/%G1):原样保留
        assert_eq!(super::percent_decode("a%"), "a%");
        assert_eq!(super::percent_decode("a%G1"), "a%G1");
        // `+` 是字面量(路径 URL 非表单编码)
        assert_eq!(super::percent_decode("a+b"), "a+b");
        assert_eq!(super::percent_decode("100%25"), "100%");
    }
}
