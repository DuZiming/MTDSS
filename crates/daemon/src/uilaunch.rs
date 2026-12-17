//! UI 可执行文件发现与主窗/更新窗唤起(Task 9/12):托盘「打开主窗口」
//! 与未登录点「登录」共用的唤起入口,及更新收尾的更新窗入口(`--update-
//! page` 参数;Task 15 处理参数面)。跨平台编译(纯文件查找 + 子进程拉起,
//! 无平台专属依赖),仅 Windows 消费,非 Windows 构建零负担。
//! R3 增补:粘贴传输窗口唤起([`open_clipboard_transfer_window`],
//! `--clipboard-transfer <id>` + `MTDSS_CLIP_TARGET` 环境变量;V4-2
//! WM_RENDERFORMAT 远端臂,消费面 = clipwin 泵)。
//!
//! 更新守卫(Task 12 / D11):唤起入口先查更新进行中标记
//! ([`launch_allowed`],纯决策面)——安装器即将接管,此时再拉新窗只会
//! 对着将死的 IPC 端点;标记读取失败的口径(坏标记按无标记)由 ipc 层钉死。
//!
//! 解析序镜像 `mtdss_ipc::find_daemon_bin`:
//! 1. 环境变量 `MTDSS_UI_BIN`(显式覆盖,原样采用,不验证存在性);
//! 2. 当前可执行文件同目录的 `Synshu[.exe]`(发布布局:mtdssd 与 ui 同目录
//!    分发;V3-2 起 bundle `mainBinaryName`=Synshu,装机产物已改名);
//! 3. unix bundle 布局(V4-3 T3,仅 Linux/macOS;T1 实测布局的反向):
//!    AppImage 挂载点 `<mount>/usr/lib/Synshu/mtdssd` → `<mount>/usr/bin/
//!    Synshu`,.app `Contents/Resources/mtdssd` → `Contents/MacOS/Synshu`
//!    (T1 在 ui 壳侧建 bundled_daemon_candidate+MTDSSD_BIN 桥的镜像面);
//! 4. debug 构建下从本 crate 的 `CARGO_MANIFEST_DIR` 逐级向上找
//!    `ui/src-tauri/target/{debug,release}/{Synshu,ui}[.exe]`(cargo run /
//!    测试场景用 cargo 原生名 ui,`tauri build --debug` 用改名 Synshu,双名
//!    都试;daemon 由工作区构建进根 target/,ui 独立 crate 自带
//!    src-tauri/target/,故兜底路径形态与 find_daemon_bin 不同)。
//!
//! 可注入测试面:`find_ui_bin_impl` 把 env 值与 exe 路径参数化,
//! `unix_layout_ui_bin_for` 把 target 面参数化,规避测试进程内
//! `std::env::set_var` 的并行竞态;`tray_logic.rs` 有三路+布局五路单测。

/// UI 可执行文件名(Windows 带后缀)。发布布局名:V3-2 品牌切换起
/// tauri `mainBinaryName`=Synshu(安装器/发布目录里的产物名)。
fn ui_bin_name() -> &'static str {
    if cfg!(windows) {
        "Synshu.exe"
    } else {
        "Synshu"
    }
}

/// debug 兜底检索的 cargo 原生产物名(tauri dev / cargo build 不改名)。
/// 仅 debug 构建消费(下方 debug_assertions 兜底块)——release 编译剔除
/// (V4-3 T3 遗留的 mac release dead_code warning,T5 顺手收口)。
#[cfg(debug_assertions)]
fn ui_dev_bin_name() -> &'static str {
    if cfg!(windows) {
        "ui.exe"
    } else {
        "ui"
    }
}

/// 唤起守卫(Task 12 / D11,纯决策面可测):更新进行中(update-in-progress
/// 标记在场)→ false,各唤起入口一律拒绝;home 实参注入,与 find_ui_bin_impl
/// 同款注入口径(测试不碰进程环境)。
pub fn launch_allowed(home: &std::path::Path) -> bool {
    mtdss_ipc::update_in_progress(home).is_none()
}

/// `find_ui_bin` 的可注入实现(测试面):env 值与当前 exe 路径参数化。
/// 解析序:env 原样采用 → exe 同目录 `ui[.exe]` → debug 下清单目录逐级
/// 向上(清单目录进程级不可注入,兜底路以「优雅返回」口径测)。
pub fn find_ui_bin_impl(
    env: Option<String>,
    exe: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    if let Some(p) = env {
        return Some(std::path::PathBuf::from(p));
    }
    let file_name = ui_bin_name();
    if let Some(dir) = exe.as_deref().and_then(std::path::Path::parent) {
        let cand = dir.join(file_name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    // unix bundle 布局(V4-3 T3):同目录无 ui 时按相邻目录解析
    //(AppImage 的 usr/lib/Synshu/mtdssd → usr/bin/Synshu;.app 的
    // Contents/Resources/mtdssd → Contents/MacOS/Synshu)。Windows 无此
    // 布局,编译期剔除;纯函数见 unix_layout_ui_bin_for(tray_logic.rs)。
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(exe_path) = exe.as_deref() {
        if let Some(cand) = unix_layout_ui_bin_for(cfg!(target_os = "macos"), exe_path) {
            return Some(cand);
        }
    }
    #[cfg(debug_assertions)]
    {
        if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
            for anc in std::path::PathBuf::from(manifest).ancestors() {
                for profile in ["debug", "release"] {
                    // 双名都试:cargo 原生 ui[.exe](dev/测试)与改名
                    // Synshu[.exe](tauri build --debug)。
                    for file_name in [ui_bin_name(), ui_dev_bin_name()] {
                        let cand = anc
                            .join("ui")
                            .join("src-tauri")
                            .join("target")
                            .join(profile)
                            .join(file_name);
                        if cand.is_file() {
                            return Some(cand);
                        }
                    }
                }
            }
        }
    }
    None
}

/// unix bundle 布局定位(V4-3 T3,纯函数可测面;T1 实测布局的反向):
/// bundle 内 mtdssd 不在 ui 同目录,而在相邻目录——
/// - macOS .app:`Contents/Resources/mtdssd` → `Contents/MacOS/Synshu`
///   (Resources 守卫 + Contents 祖守卫,与 ui 壳 bundled_daemon_candidate
///   同款结构判定);
/// - Linux(AppImage 挂载与 deb/前缀安装同构):`<prefix>/lib/Synshu/mtdssd`
///   → `<prefix>/bin/Synshu`(usr/lib|usr/bin 双层)。
///
/// 候选必须真文件在场(存在性口径与同目录命中一致);结构不成立/缺席
/// 返回 None,交还调用方的后续兜底。
///
/// **宿主无关**:叶子名恒 `"Synshu"` 字面量(unix bundle 的 ui 主程序名
/// = tauri `mainBinaryName`,V3-2;unix 无 `.exe` 后缀)——不取
/// `ui_bin_name()`(那个按 `cfg!(windows)` host 分流,会让本纯函数在
/// Windows host 测试里算出 `Synshu.exe`,T3 fix 实录);本函数在运行时
/// 只被 `cfg(linux|macos)` 门控的调用方触达,彼处 `ui_bin_name()` 恒
/// `"Synshu"`,运行时行为不变。
pub fn unix_layout_ui_bin_for(
    is_macos: bool,
    exe: &std::path::Path,
) -> Option<std::path::PathBuf> {
    /// unix bundle 布局的 ui 叶子名(恒 Synshu;宿主无关,见函数注)。
    const UNIX_UI_BIN: &str = "Synshu";
    let dir = exe.parent()?;
    if is_macos {
        // .app:Contents/Resources/mtdssd → Contents/MacOS/Synshu
        if dir.file_name() != Some(std::ffi::OsStr::new("Resources")) {
            return None;
        }
        let contents = dir.parent()?;
        if contents.file_name() != Some(std::ffi::OsStr::new("Contents")) {
            return None;
        }
        let cand = contents.join("MacOS").join(UNIX_UI_BIN);
        cand.is_file().then_some(cand)
    } else {
        // <prefix>/lib/Synshu/mtdssd → <prefix>/bin/Synshu
        if dir.file_name() != Some(std::ffi::OsStr::new("Synshu")) {
            return None;
        }
        let lib = dir.parent()?;
        if lib.file_name() != Some(std::ffi::OsStr::new("lib")) {
            return None;
        }
        let prefix = lib.parent()?;
        let cand = prefix.join("bin").join(UNIX_UI_BIN);
        cand.is_file().then_some(cand)
    }
}

/// 解析 ui 可执行文件路径(解析序见模块文档)。
pub fn find_ui_bin() -> Option<std::path::PathBuf> {
    find_ui_bin_impl(
        std::env::var("MTDSS_UI_BIN").ok(),
        std::env::current_exe().ok(),
    )
}

/// 拉起主窗:先过更新守卫(见 [`launch_allowed`]),再找到 ui 后台 spawn
/// (不等子进程,生命周期归其自身;stdout/stderr 置空——子进程与托盘线程
/// 无输出关系)。找不到或拉起失败只 warn 留痕,不 panic——托盘线程 panic
/// 即静默死亡,唤起失败绝不容异常上抛。
pub fn open_main_window() {
    if !launch_allowed(&mtdss_ipc::mtdss_home()) {
        tracing::warn!("更新进行中,暂不唤起主窗口(安装器即将接管)");
        return;
    }
    spawn_ui(&[]);
}

/// 拉起更新窗(Task 12):同守卫、同发现序,ui 带 `--update-page` 参数
/// (参数的面由 Task 15 处理,本入口只负责带上)。更新收尾场景由更新侧
/// 接线(Task 15),此处仅提供入口。
pub fn open_update_window() {
    if !launch_allowed(&mtdss_ipc::mtdss_home()) {
        tracing::warn!("更新进行中,暂不打开更新窗口");
        return;
    }
    spawn_ui(&["--update-page"]);
}

/// 拉起剪切板页(V4-2 T9:daemon Alt+Shift+V 热键的 WM_HOTKEY 臂):
/// 同守卫、同发现序,ui 带 `--clipboard-page` 参数(Task 11 落 ui 侧
/// 参数接收端;现行 ui 构建对该参数惰性——冷启动标记与单实例回调都只
/// 点名 `--update-page`,带本参数二次启动仅唤起聚焦既有主窗)。
pub fn open_clipboard_page() {
    if !launch_allowed(&mtdss_ipc::mtdss_home()) {
        tracing::warn!("更新进行中,暂不打开剪切板窗口");
        return;
    }
    spawn_ui(&["--clipboard-page"]);
}

/// 粘贴传输窗口唤起失败哨兵(R3):目标目录三层探测全失败时写入
/// `MTDSS_CLIP_TARGET` 的定值——窗口据它显「无法确定粘贴目标」即自退
/// (无选择器退路)。哨兵含 `!` 打头,任何真实绝对路径(盘符/UNC/斜杠
/// 形态)都不可能与之相等,无歧义。
pub const CLIP_TARGET_ERROR: &str = "!error";

/// 拉起粘贴传输窗口(V4-2 R3:WM_RENDERFORMAT 远端臂):ui 带
/// `--clipboard-transfer <entry_id>` 参数;目标目录经 `MTDSS_CLIP_TARGET`
/// 环境变量携带(目录可含空格/Unicode/引号,不走 argv 面免转义;entry_id
/// 是 hex,留在 argv 面足够 ASCII 安全)。探测失败(target=None)置
/// [`CLIP_TARGET_ERROR`] 哨兵。返回是否成功 spawn(false = 守卫拦截 /
/// ui 缺席 / 拉起失败)——泵臂据 false 跳过 ack 等待直接按唤起失败口径
/// 收口(不等一个不可能到来的 ack)。
pub fn open_clipboard_transfer_window(entry_id: &str, target: Option<&std::path::Path>) -> bool {
    if !launch_allowed(&mtdss_ipc::mtdss_home()) {
        tracing::warn!("更新进行中,暂不唤起粘贴传输窗口");
        return false;
    }
    let target_val = target
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| CLIP_TARGET_ERROR.to_string());
    spawn_ui_with_env(
        &["--clipboard-transfer", entry_id],
        &[("MTDSS_CLIP_TARGET", target_val.as_str())],
    )
}

/// 后台 spawn ui(共用本体):args 原样透传;Windows 加 CREATE_NO_WINDOW
/// (debug 构建的 ui 是控制台子系统,不加会闪控制台窗;对 release 无害);
/// 失败仅 warn。
fn spawn_ui(args: &[&str]) {
    let _ = spawn_ui_with_env(args, &[]);
}

/// spawn 共用实现(带环境变量注入面,R3 粘贴传输窗口用):返回是否成功
/// spawn(找不到 ui / spawn 失败 = false)。
fn spawn_ui_with_env(args: &[&str], envs: &[(&str, &str)]) -> bool {
    let Some(bin) = find_ui_bin() else {
        tracing::warn!(
            "未找到 ui 可执行文件(MTDSS_UI_BIN 未设置且部署/调试路径均未命中),无法打开主窗口"
        );
        return false;
    };
    let mut cmd = std::process::Command::new(&bin);
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.spawn() {
        Ok(_) => true,
        Err(err) => {
            tracing::warn!(%err, bin = %bin.display(), "拉起主窗口失败");
            false
        }
    }
}
