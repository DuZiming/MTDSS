//! 系统托盘(Task 9 Windows;V4-3 T3 桌面三平台):登录态换图标 + 右键
//! 菜单 + 优雅退出。
//!
//! 纯函数(`tray_icon_png` / `tray_tooltip` / `update_check_outcome` /
//! `unix_tray_asset_style`)跨平台编译可测;托盘装配按平台三分:
//! - **Windows**:win32 消息泵(`#[cfg(windows)]`,tray-icon 0.20 文档
//!   要求托盘与事件循环同线程);
//! - **Linux**:SNI(libayatana-appindicator 经 tray-icon 的 libappindicator
//!   绑定,**运行时 dlopen** `libayatana-appindicator3.so.1`,无链接期 C
//!   依赖;缺库/无桌面会话在托盘线程内 catch 降级,warn 不失败——spec §5
//!   「原生 GNOME 无扩展=托盘缺席,主窗兜底」同口径);
//! - **macOS**:NSStatusItem(T0 尖刺 M1 实证走主线);AppKit 硬约束=
//!   主线程,宿主形态见 `macos_tray_main`(mtdssd 入口重构)。
//!
//! 菜单构建([`TrayMenu::build`])与事件处置([`TrayMenu::dispatch_menu_event`])
//! 三平台单一真源(设计 §5「菜单结构纯函数复用」),纯函数决策面
//! (D4 联动/回滚模式/三分支)平台无关。
//!
//! 行为规范(设计 §5.1 / Task 9 简报;Task 13 增 tooltip 计数面;V3-2 品
//! 牌化;spec §5/§14 unix 资产口径):
//! - 图标(V3-2 双弧 S 单色版):Windows 深色任务栏用白色资产、浅色任务
//!   栏用深靛资产(启动时探测一次 SystemUsesLightTheme,运行中切换不追
//!   踪);**Linux 恒白系**(顶栏恒深,不探测);**macOS template 单色**
//!   (白资产 + `is_template`,系统按菜单栏深浅自适应渲染,启动时定一
//!   次)。登录态不透明、登出态 40% 不透明(dim)变体;登录翻转经 state
//!   的 login watch 通知,托盘轮询即换。
//! - tooltip(Task 13):非终态作业数 > 0 → 「Synshu — N 个传输中」,
//!   0 → 「Synshu」;Linux SNI 无 tooltip 面(set_tooltip 为 no-op,调用
//!   无害);数据源 = jobs 注册表的计数 watch(建队 +1/终态 -1)。
//! - 右键菜单(全平台同构):「打开主窗口」(`uilaunch::open_main_window`
//!   后台拉起 ui,已在运行时由 ui 侧 tauri-plugin-single-instance 唤起既
//!   有主窗)、Windows 托盘图标**双击**同入口(fix-wave:TrayIconEvent 通
//!   道;左键单击不再弹菜单——模态菜单会吞掉双击的第二次按下,右键菜
//!   单照旧;macOS 无 DoubleClick 面,单击弹菜单=AppKit 原生交互,开窗
//!   走菜单项)、
//!   「登录/登出」(文案随登录态动态翻转;已登录点击即 `state.logout()`,
//!   图标与文案随 login watch 自动翻转;未登录点击拉起主窗引导登录)、
//!   「设置 ▸ 开机自启」(勾选态 = settings.autostart,
//!   点击与 `autostart.set` RPC 走同一 `state.set_autostart` 路径)、
//!   「设置 ▸ 自动更新 / 自动安装」(Task 14,D4 三档联动:种子取
//!   settings 权威值;自动安装仅在自动更新开启时使能;取消自动更新成功
//!   后 daemon 侧连带关安装,安装项去勾+禁用;切换沿开机自启的「成功才
//!   落勾、失败回读」回滚模式。**unix 无「自动安装」项**(B 档无安装面,
//!   spec §5「更新三档=「自动检查」+提示」),句柄保留共用 dispatch)、
//!   「设置 ▸ 超级剪切板 ▸ 自动接收剪切板内容 / 自动发送剪切板内容」
//!   (V4-2 R1 双开关:嵌套子菜单,种子取 settings 权威值;捕获项与
//!   `clipboard.capture_set` RPC 同一 setter + Listen 开关沿,同步项同一
//!   setter 无通知面;同回滚模式)、
//!   「检查更新…」(Task 14:强制检查,三分支——有新版 → 通知
//!   「发现新版本 X」+ 拉起更新窗;无更新 → 「已是最新版本」;失败 →
//!   「检查更新失败」。检查是 async,托盘线程以专属 current-thread 运行时
//!   同步阻塞桥接,期间菜单事件在通道排队,泵恢复后照常消化。**V4-3 T5
//!   起 unix check-only 真身接通**(同一三分支;B 档无安装面,spec §8),
//!   三平台桌面同一 dispatch)、
//!   「退出」(优雅:经 watch 通知 main 选择分支,main 走完整
//!   `daemon.shutdown`,启动锁文件照删;shutdown 入口广播 `event.quit`,
//!   已连 UI 主窗随之收口——fix-wave Defect D,孤儿窗不再对着死端点)。
//!
//! 线程模型(逐平台):
//! - **Windows**(tray-icon 0.20 文档要求:"On Windows ... a win32 event
//!   loop must be running on the thread ... you have to create the tray
//!   icon on the same thread as the event loop"):专属 std::thread 上先建
//!   TrayIcon 与菜单,再进 `MsgWaitForMultipleObjectsEx` 泵循环——有消息
//!   立即泵干,无消息 ~150ms 超时让出;每个空档轮询退出标志、登录 watch
//!   与 muda 的全局菜单事件通道,兼顾菜单响应与可关停(无需跨线程
//!   PostThreadMessage)。
//! - **Linux**:tray-icon 文档同款约束("It doesn't need to be the main
//!   thread but you have to create the tray icon on the same thread as
//!   the event loop"):专属线程上 `gtk::init` + 装配 + 自驱泵
//!   (`gtk::main_iteration_do(false)` 非阻塞迭代 ×4 + ~120ms 让出——
//!   `gtk::main()` 的手工形态,退出标志照常轮询,无需 main_quit);SNI
//!   菜单事件经面板 → DBus 在迭代内分发进 muda 全局通道。libayatana 缺
//!   席 = libappindicator-sys 首次取用处 panic,线程体 catch 降级。
//! - **macOS**:NSStatusItem/NSApp runloop 必须进程主线程(objc2
//!   MainThreadMarker 硬约束;T0 尖刺同模式):mtdssd 入口把 tokio 主运
//!   行时整体挪后台线程,主线程进 `macos_tray_main` 等装配请求 → 建
//!   NSStatusItem(AppKit Accessory 政策)→ 手驱 runloop 泵
//!   (`runMode:beforeDate` 截短,事件即刻醒/否则 ~150ms 轮空,Windows
//!   泵同节奏)。**死锁坑(T0)**:AppKit 调用勿在主线程 dispatch_sync
//!   主队列——本形态全部 AppKit 调用都在主线程内联,无 dispatch 面。

/// 托盘图标边长(资产 32×32;桌面三平台共用)。
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
const ICON_SIZE: u32 = 32;

/// 托盘图标资产(V3-2 双弧 S 单色版,brand/exported 四态;源 SVG 入库
/// brand/assets,scripts/brand/export.ps1 导出):深色任务栏用白色资产,
/// 浅色任务栏用深靛资产;dim = 登出态 40% 不透明变体。
const TRAY_ASSET_LIGHT_ON: &[u8] = include_bytes!("../../../brand/exported/tray-light-on-32.png");
const TRAY_ASSET_LIGHT_DIM: &[u8] = include_bytes!("../../../brand/exported/tray-light-dim-32.png");
const TRAY_ASSET_DARK_ON: &[u8] = include_bytes!("../../../brand/exported/tray-dark-on-32.png");
const TRAY_ASSET_DARK_DIM: &[u8] = include_bytes!("../../../brand/exported/tray-dark-dim-32.png");

/// 托盘图标资产选择(V3-2,纯函数,跨平台可测):登录态 × 任务栏深浅 →
/// 对应 PNG 字节。命名按「资产颜色」:light 资产(白)=深色任务栏用,
/// dark 资产(深靛)=浅色任务栏用。
pub fn tray_icon_png(logged_in: bool, taskbar_light: bool) -> &'static [u8] {
    match (logged_in, taskbar_light) {
        (true, false) => TRAY_ASSET_LIGHT_ON,
        (false, false) => TRAY_ASSET_LIGHT_DIM,
        (true, true) => TRAY_ASSET_DARK_ON,
        (false, true) => TRAY_ASSET_DARK_DIM,
    }
}

/// 任务栏浅色主题探测(V3-2,cfg(windows) 装配面调用):HKCU
/// Themes\Personalize\SystemUsesLightTheme(DWORD,1=浅色任务栏)。读失败
/// 按浅色兜底——浅色条上误用白图标会隐形,深图标在两种条上都可辨。
#[cfg(windows)]
pub fn taskbar_light() -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
    hkcu.open_subkey_with_flags(
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        KEY_READ,
    )
    .and_then(|k| k.get_value::<u32, _>("SystemUsesLightTheme"))
    .map(|v| v != 0)
    .unwrap_or(true)
}

/// 非 Windows 探测垫片(纯函数面跨平台可测的伴生;unix 装配不走探测,
/// 见 [`unix_tray_asset_style`])。
#[cfg(not(windows))]
pub fn taskbar_light() -> bool {
    true
}

/// unix 托盘资产落定(V4-3 T3):template 面 + 资产深浅入参。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnixTrayAsset {
    /// macOS template 单色面可用(Linux SNI 恒 false)。
    pub template: bool,
    /// 资产深浅入参(交 [`tray_icon_png`];false=白系)。
    pub taskbar_light: bool,
}

/// unix 托盘资产选择(V4-3 T3,纯函数,spec §5/§14):Linux SNI 恒白系
/// (顶栏恒深,启动时不探测;template 无此面);macOS NSStatusItem
/// template 单色首选(tray-icon 支持 `with_icon_as_template`,白资产 +
/// is_template,系统按菜单栏深浅自适应渲染——探测二选一的退路不需要)。
/// 两平台 taskbar_light 恒 false(白系):Linux 误探测会选深靛资产在深色
/// 顶栏上隐身。
pub fn unix_tray_asset_style(is_macos: bool) -> UnixTrayAsset {
    UnixTrayAsset {
        template: is_macos,
        taskbar_light: false,
    }
}

/// 托盘 tooltip 文案(纯函数,跨平台可测;V3-2 品牌 → Synshu):非终态
/// 作业数 > 0 → 「Synshu — N 个传输中」(Task 13);0 → 静态「Synshu」。
pub fn tray_tooltip(count: usize) -> String {
    if count > 0 {
        format!("Synshu — {count} 个传输中")
    } else {
        "Synshu".to_string()
    }
}

/// 「检查更新…」三分支(Task 14,D4/D13):有新版 / 已是最新 / 失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    /// 有新版本(携带版本号,入通知文案)。
    Available(String),
    /// 已是最新。
    UpToDate,
    /// 检查失败(网络/验签/未配置;细节只进日志,不进通知文案)。
    Failed,
}

/// check() 成功返回的状态 JSON → 三分支投影(纯函数,跨平台可测):
/// `state == "available"` → Available(latest);其余(idle,及检查入口被
/// 服务幂等挡回的 downloading/pending_install/ready/installing)→
/// UpToDate。Err 分支不经投影——调用方直接落 Failed。
pub fn update_check_outcome(state_json: &serde_json::Value) -> UpdateCheckOutcome {
    if state_json["state"].as_str() == Some("available") {
        UpdateCheckOutcome::Available(
            state_json["latest"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    } else {
        UpdateCheckOutcome::UpToDate
    }
}

/// 三分支通知文案选择器(纯函数):(标题, 正文)。正文为设计钉死的三句;
/// 有新版的标题沿自动检查通知的「Synshu 更新可用」先例(update.rs;V3-2)。
pub fn update_check_notify(outcome: &UpdateCheckOutcome) -> (String, String) {
    match outcome {
        UpdateCheckOutcome::Available(v) => {
            ("Synshu 更新可用".to_string(), format!("发现新版本 {v}"))
        }
        UpdateCheckOutcome::UpToDate => ("Synshu".to_string(), "已是最新版本".to_string()),
        UpdateCheckOutcome::Failed => ("Synshu".to_string(), "检查更新失败".to_string()),
    }
}

/// 更新设置两档切换后的 UI 落定态(勾选/使能;决策表的输出面)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatePrefsUi {
    /// 「自动更新」勾选框落定值。
    pub auto_check_checked: bool,
    /// 「自动安装」勾选框落定值。
    pub auto_install_checked: bool,
    /// 「自动安装」使能落定值(仅自动更新开启时可勾)。
    pub auto_install_enabled: bool,
}

/// 「自动更新」切换决策表(纯函数,D4 三档联动):当前检查/安装值 ×
/// 点击目标 × set 成败 → 两档的 UI 落定。
/// - 成功开:检查勾上;安装项恢复使能、勾选不动(开检查不反向拉起安装);
/// - 成功关:检查勾下;安装项连带去勾+禁用(daemon 侧
///   `set_update_check(false)` 连带 auto_install=false,UI 跟进);
/// - 失败:设置零改动,两项回读权威值(开机自启同款回滚模式;权威值即
///   入参快照——失败意味着设置未动)。
pub fn update_check_toggle_ui(
    check_current: bool,
    install_current: bool,
    target: bool,
    set_ok: bool,
) -> UpdatePrefsUi {
    match (set_ok, target) {
        (true, true) => UpdatePrefsUi {
            auto_check_checked: true,
            auto_install_checked: install_current,
            auto_install_enabled: true,
        },
        (true, false) => UpdatePrefsUi {
            auto_check_checked: false,
            auto_install_checked: false,
            auto_install_enabled: false,
        },
        (false, _) => UpdatePrefsUi {
            auto_check_checked: check_current,
            auto_install_checked: install_current,
            auto_install_enabled: check_current,
        },
    }
}

/// 「自动安装」切换的勾选落定(纯函数):成功 = 目标态,失败回读当前;
/// 使能不受本项影响(只随「自动更新」联动,见 [`update_check_toggle_ui`])。
pub fn update_install_toggle_checked(install_current: bool, target: bool, set_ok: bool) -> bool {
    if set_ok {
        target
    } else {
        install_current
    }
}

/// 通用设置开关切换的勾选落定(纯函数,跨平台可测;V4-2 R1 剪切板双
/// 开关消费,与开机自启/自动安装同款「成功才落勾、失败回读」回滚模式):
/// 成功 = 目标态,失败回读当前权威值。
pub fn setting_toggle_checked(current: bool, target: bool, set_ok: bool) -> bool {
    if set_ok {
        target
    } else {
        current
    }
}

// ---------- 共用装配面(桌面三平台;V4-3 T3 抽取,Windows 语义零改) ----------

/// 托盘图标事件 → 是否拉起主窗(纯函数;入参类型随 tray-icon 的平台
/// 依赖门控,单测见 `windows_tray_event_tests`):
/// DoubleClick(任意键)→ true;单击/移入/移动/移出 → false。
/// Windows 侧语义:左双击唤起主窗(Explorer 惯例);单击不抢动作,
/// 右键菜单照旧。(macOS 无 DoubleClick 事件面,双击入口不存在——单击
/// 弹菜单即 AppKit 原生交互。)
#[cfg(windows)]
fn tray_event_opens_main(event: &tray_icon::TrayIconEvent) -> bool {
    matches!(event, tray_icon::TrayIconEvent::DoubleClick { .. })
}

/// 托盘菜单句柄束(三平台共用;全部保留句柄:登录项要改文案,勾选项
/// 要回滚勾选,退出项比对 id)。构建([`TrayMenu::build`])与事件处置
/// ([`TrayMenu::dispatch_menu_event`])单一真源——Windows 泵线程 /
/// Linux SNI 线程 / macOS 主线程宿主共用,菜单语义永不劈叉。
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
struct TrayMenu {
    open_item: tray_icon::menu::MenuItem,
    login_item: tray_icon::menu::MenuItem,
    autostart_item: tray_icon::menu::CheckMenuItem,
    auto_check_item: tray_icon::menu::CheckMenuItem,
    /// 「自动安装」句柄(unix 不入菜单——B 档无安装面,spec §5;句柄
    /// 保留以共用 dispatch 形态,id 永不命中)。
    auto_install_item: tray_icon::menu::CheckMenuItem,
    clip_capture_item: tray_icon::menu::CheckMenuItem,
    clip_sync_item: tray_icon::menu::CheckMenuItem,
    check_update_item: tray_icon::menu::MenuItem,
    quit_item: tray_icon::menu::MenuItem,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
impl TrayMenu {
    /// 菜单构建(设计 §5.1 + Task 14 + V4-2 R1):打开主窗口 / 登录·登出 /
    /// 设置▸(开机自启·自动更新·[自动安装:仅 with_auto_install]·
    /// 超级剪切板▸[自动接收剪切板内容·自动发送剪切板内容])/ 检查更新… /
    /// 退出。种子值取 settings 权威;自动安装的使能随自动更新联动(D4)
    /// ——仅在检查开启时可勾。
    fn build(
        logged_in: bool,
        state: &crate::state::DaemonState,
        with_auto_install: bool,
    ) -> anyhow::Result<(tray_icon::menu::Menu, Self)> {
        use anyhow::Context as _;
        use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, Submenu};

        let menu = Menu::new();
        let open_item = MenuItem::new("打开主窗口", true, None);
        let login_item = MenuItem::new(if logged_in { "登出" } else { "登录" }, true, None);
        let settings_sub = Submenu::new("设置", true);
        let autostart_item = CheckMenuItem::new("开机自启", true, state.autostart(), None);
        let auto_check_item = CheckMenuItem::new("自动更新", true, state.update_auto_check(), None);
        let auto_install_item = CheckMenuItem::new(
            "自动安装",
            state.update_auto_check(),
            state.update_auto_install(),
            None,
        );
        // 剪切板双开关(V4-2 R1 重裁定):嵌套「超级剪切板」子菜单,两项
        // 勾选态种子取 settings 权威;「自动接收剪切板内容」点击与
        // clipboard.capture_set RPC 同一 state.set_clipboard_capture 路径 +
        // Listen 开关沿;「自动同步到系统剪切板」同一
        // state.set_clipboard_sync_to_system 路径(引擎逐变更读权威值,
        // 无通知面)。
        let clip_sub = Submenu::new("超级剪切板", true);
        let clip_capture_item =
            CheckMenuItem::new("自动接收剪切板内容", true, state.clipboard_capture(), None);
        let clip_sync_item = CheckMenuItem::new(
            "自动发送剪切板内容",
            true,
            state.clipboard_sync_to_system(),
            None,
        );
        let check_update_item = MenuItem::new("检查更新…", true, None);
        let quit_item = MenuItem::new("退出", true, None);
        if with_auto_install {
            settings_sub
                .append_items(&[&autostart_item, &auto_check_item, &auto_install_item, &clip_sub])
                .context("装配「设置」子菜单失败")?;
        } else {
            // B 档(T5)前 unix 无安装面:三档联动只呈现「自动检查」档
            settings_sub
                .append_items(&[&autostart_item, &auto_check_item, &clip_sub])
                .context("装配「设置」子菜单失败")?;
        }
        clip_sub
            .append_items(&[&clip_capture_item, &clip_sync_item])
            .context("装配「超级剪切板」子菜单失败")?;
        menu.append_items(&[
            &open_item,
            &login_item,
            &settings_sub,
            &check_update_item,
            &quit_item,
        ])
        .context("装配托盘菜单失败")?;
        Ok((
            menu,
            Self {
                open_item,
                login_item,
                autostart_item,
                auto_check_item,
                auto_install_item,
                clip_capture_item,
                clip_sync_item,
                check_update_item,
                quit_item,
            },
        ))
    }

    /// 菜单事件处置(共用本体):逐 id 匹配 → 动作。`update_rt` = 「检查
    /// 更新…」的同步桥运行时(三平台桌面同款入参,见 Windows/Linux/macOS
    /// 泵环的构建点;None = 运行时构建失败的降级形态,走保底失败分支)。
    fn dispatch_menu_event(
        &self,
        event: &tray_icon::menu::MenuEvent,
        state: &std::sync::Arc<crate::state::DaemonState>,
        quit_tx: &tokio::sync::watch::Sender<bool>,
        update_rt: Option<&tokio::runtime::Runtime>,
    ) {
        if event.id == *self.open_item.id() {
            // 后台拉起 ui;已在运行时由 ui 侧单实例插件聚焦既有主窗
            crate::uilaunch::open_main_window();
            return;
        }
        if event.id == *self.login_item.id() {
            if state.logged_in() {
                // 已登录即登出:会话清理 + 登录态翻转,图标/文案随
                // login watch 循环自动换,此处不手动补 UI
                if let Err(err) = state.logout() {
                    tracing::warn!(error = format!("{err:#}"), "托盘登出失败");
                }
            } else {
                // 未登录:拉起主窗,登录引导在 UI 侧完成
                crate::uilaunch::open_main_window();
            }
            return;
        }
        if event.id == *self.autostart_item.id() {
            // 勾选态以 settings 为权威:目标 = 当前取反;失败回滚勾选框
            let target = !state.autostart();
            match state.set_autostart(target) {
                Ok(()) => {
                    self.autostart_item.set_checked(target);
                    tracing::info!(enabled = target, "托盘切换开机自启");
                }
                Err(err) => {
                    tracing::warn!(error = format!("{err:#}"), "托盘切换开机自启失败");
                    self.autostart_item.set_checked(state.autostart());
                }
            }
            return;
        }
        if event.id == *self.auto_check_item.id() {
            // 勾选态以 settings 为权威:目标 = 当前取反;成功才落勾,
            // 失败回读(开机自启回滚模式);关检查连带关安装(daemon 侧
            // 耦合),两档的勾选/使能按决策表一次落定
            let check_current = state.update_auto_check();
            let install_current = state.update_auto_install();
            let target = !check_current;
            let set_ok = state.set_update_check(target).is_ok();
            let ui = update_check_toggle_ui(check_current, install_current, target, set_ok);
            self.auto_check_item.set_checked(ui.auto_check_checked);
            self.auto_install_item.set_checked(ui.auto_install_checked);
            self.auto_install_item.set_enabled(ui.auto_install_enabled);
            if set_ok {
                tracing::info!(auto_check = target, "托盘切换更新自动检查");
            } else {
                tracing::warn!("托盘切换更新自动检查失败");
            }
            return;
        }
        if event.id == *self.auto_install_item.id() {
            // 同回滚模式;使能不动(只随「自动更新」联动)。unix 菜单无
            // 此项,id 永不命中;Windows 保留全项(Task 14 原语义)。
            let install_current = state.update_auto_install();
            let target = !install_current;
            let set_ok = state.set_update_install(target).is_ok();
            self.auto_install_item
                .set_checked(update_install_toggle_checked(install_current, target, set_ok));
            if set_ok {
                tracing::info!(auto_install = target, "托盘切换更新自动安装");
            } else {
                tracing::warn!("托盘切换更新自动安装失败");
            }
            return;
        }
        if event.id == *self.clip_capture_item.id() {
            // 勾选态以 settings 为权威:目标 = 当前取反;成功才落勾,
            // 失败回读(回滚模式)。成功沿命令缝发 Listen 开关沿——与
            // clipboard.capture_set RPC 同一接线(挂/摘 WM_CLIPBOARDUPDATE
            // 监听;持久化失败即不发,开关与监听不劈叉)。unix 无 clipwin
            // 消息窗,命令通道无接收端,发送即缓冲/弃(无害空转)。
            let current = state.clipboard_capture();
            let target = !current;
            let set_ok = state.set_clipboard_capture(target).is_ok();
            self.clip_capture_item
                .set_checked(setting_toggle_checked(current, target, set_ok));
            if set_ok {
                state.clip_cmd_send(crate::clipboard::ClipCmd::Listen { on: target });
                tracing::info!(enabled = target, "托盘切换剪切板自动捕获");
            } else {
                tracing::warn!("托盘切换剪切板自动捕获失败");
            }
            return;
        }
        if event.id == *self.clip_sync_item.id() {
            // 同回滚模式;无通知面(autosync 引擎逐变更读 settings 权威)
            let current = state.clipboard_sync_to_system();
            let target = !current;
            let set_ok = state.set_clipboard_sync_to_system(target).is_ok();
            self.clip_sync_item
                .set_checked(setting_toggle_checked(current, target, set_ok));
            if set_ok {
                tracing::info!(enabled = target, "托盘切换剪切板自动同步");
            } else {
                tracing::warn!("托盘切换剪切板自动同步失败");
            }
            return;
        }
        if event.id == *self.check_update_item.id() {
            // 强制检查(三平台桌面同款;V4-3 T5 起 unix check-only 真身
            // 接通,撤 T5 前恒失败占位):同步阻塞至多清单超时;结果三分支
            // → 通知(失败细节只进日志)+ 有新版拉起更新窗(open_update_
            // window 自带更新进行中守卫)。unix check-only 面同一 check:
            // 有新版 → 通知+更新窗;无更新 → 「已是最新」;失败 → 「检查
            // 更新失败」。
            if let Some(rt) = update_rt {
                let svc = state.update();
                let outcome = match rt.block_on(svc.check(true)) {
                    Ok(v) => update_check_outcome(&v),
                    Err(err) => {
                        tracing::warn!(
                            code = err.code,
                            message = %err.message,
                            "托盘检查更新失败"
                        );
                        UpdateCheckOutcome::Failed
                    }
                };
                let (title, body) = update_check_notify(&outcome);
                crate::notify::notify_one(&title, &body);
                if matches!(outcome, UpdateCheckOutcome::Available(_)) {
                    crate::uilaunch::open_update_window();
                }
                return;
            }
            // update_rt 缺席 = 运行时构建失败的降级形态(构建 Err 已在装配
            // 侧留痕):保底失败分支,菜单不空转。
            let (title, body) = update_check_notify(&UpdateCheckOutcome::Failed);
            crate::notify::notify_one(&title, &body);
            return;
        }
        if event.id == *self.quit_item.id() {
            tracing::info!("托盘「退出」:请求守护进程收尾");
            let _ = quit_tx.send(true);
        }
    }
}

/// 32×32 托盘图标(V3-2 双弧 S 单色资产:登录态 × 资产深浅选取,现场
/// PNG 解码为 RGBA)。资产由 brand/exported 生成,色深/尺寸由内联单测钉。
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn make_icon(logged_in: bool, taskbar_light: bool) -> anyhow::Result<tray_icon::Icon> {
    use anyhow::Context as _;
    let bytes = tray_icon_png(logged_in, taskbar_light);
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .context("解码托盘图标 PNG 失败")?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .context("解码托盘图标像素失败")?;
    anyhow::ensure!(
        info.width == ICON_SIZE && info.height == ICON_SIZE,
        "托盘资产必须 {ICON_SIZE}×{ICON_SIZE}(得到 {}×{})",
        info.width,
        info.height
    );
    tray_icon::Icon::from_rgba(buf, info.width, info.height)
        .map_err(|e| anyhow::anyhow!("构建托盘图标失败: {e}"))
}

/// 托盘线程句柄:Drop 即收尾(置退出标志并 join 泵线程;线程内同线程
/// drop TrayIcon,任务栏/面板/菜单栏图标即时移除)。shutdown 与异常路径
/// 共用同一入口,不留双通道。macOS 例外:托盘线程即进程主线程(NSApp
/// runloop 常驻,无 join 面),`join` 恒 None——Drop 仅置位,宿主轮询到
/// 即收尾,图标随进程退出移除。
pub(crate) struct TrayHandle {
    quit: std::sync::Arc<std::sync::atomic::AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.quit
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Windows/Linux 共用骨架:专属线程装配托盘并起消息泵;线程体 = `body`。
/// `quit_tx` 是「退出」菜单项的信号出口,Daemon 持接收端交 main 与
/// Ctrl-C 同台 select。图标/菜单创建与泵同线程,满足 tray-icon 的
/// 「托盘与事件循环同线程」要求(两平台文档同款)。
#[cfg(any(windows, target_os = "linux"))]
fn spawn_tray_thread(
    state: std::sync::Arc<crate::state::DaemonState>,
    quit_tx: tokio::sync::watch::Sender<bool>,
    body: impl FnOnce(
        std::sync::Arc<crate::state::DaemonState>,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        tokio::sync::watch::Sender<bool>,
    ) -> anyhow::Result<()>
    + Send
    + 'static,
) -> anyhow::Result<TrayHandle> {
    use anyhow::Context as _;
    let quit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let join = {
        let quit = quit.clone();
        std::thread::Builder::new()
            .name("mtdss-tray".into())
            .spawn(move || {
                if let Err(err) = body(state, quit, quit_tx) {
                    tracing::error!(error = format!("{err:#}"), "托盘线程异常退出");
                }
            })
            .context("启动托盘线程失败")?
    };
    Ok(TrayHandle {
        quit,
        join: Some(join),
    })
}

/// 专属线程装配托盘并起 win32 消息泵(Windows;线程体见 [`tray_thread`])。
#[cfg(windows)]
pub(crate) fn spawn_tray(
    state: std::sync::Arc<crate::state::DaemonState>,
    quit_tx: tokio::sync::watch::Sender<bool>,
) -> anyhow::Result<TrayHandle> {
    spawn_tray_thread(state, quit_tx, tray_thread)
}

/// 托盘线程主体(Windows):建菜单与图标 → win32 消息泵循环 → 收尾 drop。
/// 菜单与事件处置共用 [`TrayMenu`] 三平台真源;本线程保留:双击事件接线
/// (fix-wave)与 win32 泵。
#[cfg(windows)]
fn tray_thread(
    state: std::sync::Arc<crate::state::DaemonState>,
    quit: std::sync::Arc<std::sync::atomic::AtomicBool>,
    quit_tx: tokio::sync::watch::Sender<bool>,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use tray_icon::menu::MenuEvent;
    use tray_icon::{TrayIconBuilder, TrayIconEvent};

    let logged_in = state.logged_in();
    // 任务栏主题启动时探测一次(运行中切换不追踪,下次启动生效);双图标
    // 预建(登录/登出各一,同主题),登录翻转时仅 clone 交换。
    let light = taskbar_light();
    let icon_on = make_icon(true, light)?;
    let icon_dim = make_icon(false, light)?;

    // 菜单与事件处置(共用体;Windows 呈全项含「自动安装」)
    let (menu, items) = TrayMenu::build(logged_in, &state, true)?;

    // menu_on_left_click 关断(fix-wave):默认 true 时左键按下即弹模态
    // TrackPopupMenu,双击的第二次按下被菜单循环吞掉,WM_LBUTTONDBLCLK
    // 永远到不了托盘窗——双击唤起形同虚设。关断后左双击干净产出
    // DoubleClick 事件(下方 TrayIconEvent 通道消费),右键菜单不受影响
    // (WM_RBUTTONDOWN 无条件弹菜单)。
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Synshu")
        .with_icon(if logged_in {
            icon_on.clone()
        } else {
            icon_dim.clone()
        })
        .build()
        .context("创建托盘图标失败")?;

    // 登录态 watch:托盘线程同步轮询 has_changed(tokio watch 接收端
    // 的同步面),先借初始值避免陈旧值误报。
    let mut login_rx = state.login_watch();
    let _ = login_rx.borrow_and_update();

    // 作业计数 watch(Task 13):tooltip「N 个传输中」面,与 login watch
    // 同一同步轮询样板(建队 +1 / 终态 -1)。
    let mut count_rx = state.jobs_count_rx();
    let _ = count_rx.borrow_and_update();

    // 「检查更新…」的 async 桥(Task 14):托盘线程无 tokio 上下文,备一个
    // 专属 current-thread 运行时同步阻塞跑 check。check 只触服务内部同步
    // 锁与自带超时的 HTTP 客户端,不依赖守护运行时的任务面,异运行时阻塞
    // 安全;点击期间菜单事件经通道排队,泵恢复后照常消化(有界:清单
    // 超时 15s,收尾后积压事件一次批处理)。
    let update_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("创建托盘更新检查运行时失败")?;

    loop {
        if quit.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        // 菜单事件:muda 在 DispatchMessageW 里转入全局通道,此处逐条消化
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            items.dispatch_menu_event(&event, &state, &quit_tx, Some(&update_rt));
        }
        // 托盘图标事件通道(fix-wave):双击 = 唤起主窗(经单实例插件在
        // ui 侧聚焦/恢复既有主窗,与「打开主窗口」菜单项同一入口);
        // Enter/Move/Leave 是鼠标滑过高频噪音,逐条丢弃不动作。
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if tray_event_opens_main(&event) {
                crate::uilaunch::open_main_window();
            }
        }
        // 登录翻转 → 换图标(同主题的 on/dim)+ 改菜单文案
        if login_rx.has_changed().unwrap_or(false) {
            let logged = *login_rx.borrow_and_update();
            tracing::info!(logged, "登录态变化,切换托盘图标");
            let icon = if logged {
                icon_on.clone()
            } else {
                icon_dim.clone()
            };
            if let Err(err) = tray.set_icon(Some(icon)) {
                tracing::warn!(%err, "切换托盘图标失败");
            }
            items.login_item.set_text(if logged { "登出" } else { "登录" });
        }
        // 作业计数变化(Task 13)→ 更新 tooltip「Synshu — N 个传输中」
        // (0 → 静态「Synshu」)。set_tooltip 失败仅 warn:tooltip 是锦上
        // 添花面,不进错误路径。
        if count_rx.has_changed().unwrap_or(false) {
            let n = *count_rx.borrow_and_update();
            if let Err(err) = tray.set_tooltip(Some(tray_tooltip(n))) {
                tracing::warn!(count = n, %err, "更新托盘 tooltip 失败");
            }
        }
        // 泵:有消息立即泵干;无消息 ~150ms 超时让出(退出标志/事件通道
        // 的轮询空档)。MWMO_INPUTAVAILABLE:已有未处理输入也立即返回,
        // 避免泵清空后新到消息漏唤醒。注意 windows-sys 0.59 里这些原语
        // 全在 Win32::UI::WindowsAndMessaging(非 Threading/Foundation)。
        unsafe {
            let wait = windows_sys::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjectsEx(
                0,
                std::ptr::null(),
                150,
                windows_sys::Win32::UI::WindowsAndMessaging::QS_ALLINPUT,
                windows_sys::Win32::UI::WindowsAndMessaging::MWMO_INPUTAVAILABLE,
            );
            if wait == windows_sys::Win32::Foundation::WAIT_OBJECT_0 {
                let mut msg: windows_sys::Win32::UI::WindowsAndMessaging::MSG =
                    std::mem::zeroed();
                while windows_sys::Win32::UI::WindowsAndMessaging::PeekMessageW(
                    &mut msg,
                    std::ptr::null_mut(),
                    0,
                    0,
                    windows_sys::Win32::UI::WindowsAndMessaging::PM_REMOVE,
                ) != 0
                {
                    windows_sys::Win32::UI::WindowsAndMessaging::TranslateMessage(&msg);
                    windows_sys::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
                }
            } else if wait == u32::MAX {
                // WAIT_FAILED:消息队列失效(线程/桌面异常),继续轮询也
                // 无产出,按异常收尾留痕。
                anyhow::bail!("win32 消息泵失败(WAIT_FAILED)");
            }
        }
    }
    // 收尾:同线程 drop TrayIcon(Windows 上 Shell_NotifyIcon 移除必须
    // 由创建线程执行),任务栏图标即时消失。
    drop(tray);
    Ok(())
}

// ---------- Linux SNI 臂(V4-3 T3) ----------

/// 专属线程装配 SNI 托盘并起 gtk 迭代泵;线程体包 catch_unwind——
/// libayatana-appindicator3 经 libloading 运行时 dlopen(libappindicator-sys),
/// 缺库 = 首次取用处 panic,catch 降级无托盘模式(warn 不失败;spec §5
/// 原生 GNOME 无扩展/无桌面会话同口径,主窗兜底)。
#[cfg(target_os = "linux")]
pub(crate) fn spawn_tray(
    state: std::sync::Arc<crate::state::DaemonState>,
    quit_tx: tokio::sync::watch::Sender<bool>,
) -> anyhow::Result<TrayHandle> {
    spawn_tray_thread(state, quit_tx, |state, quit, quit_tx| {
        let body = std::panic::AssertUnwindSafe(|| tray_thread_linux(state, quit, quit_tx));
        // Err 与 panic 同口径降级(spec §5「托盘缺席不失败」):libayatana
        // 缺库 = 线程体内 panic(libappindicator-sys 首取处);headless/
        // 无桌面会话 = gtk init/build Err。warn 留痕不失败,主窗兜底。
        match std::panic::catch_unwind(body) {
            Ok(Ok(())) => {}
            Ok(Err(err)) => tracing::warn!(
                error = format!("{err:#}"),
                "托盘装配失败(Linux),以无托盘模式继续"
            ),
            Err(panic) => tracing::warn!(
                panic = format!("{panic:?}"),
                "托盘线程 panic(疑似 libayatana 缺席/桌面会话异常),以无托盘模式继续"
            ),
        }
        Ok(())
    })
}

/// SNI 托盘线程主体(Linux):gtk::init → 菜单与图标 → 自驱迭代泵 → 收尾。
/// tray-icon 文档约束("It doesn't need to be the main thread but you have
/// to create the tray icon on the same thread as the event loop"):gtk init
/// 与全部 gtk/托盘调用留在本线程。菜单与事件处置共用 [`TrayMenu`] 真源。
#[cfg(target_os = "linux")]
fn tray_thread_linux(
    state: std::sync::Arc<crate::state::DaemonState>,
    quit: std::sync::Arc<std::sync::atomic::AtomicBool>,
    quit_tx: tokio::sync::watch::Sender<bool>,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use tray_icon::menu::MenuEvent;
    use tray_icon::TrayIconBuilder;

    // gtk 初始化:headless/无显示会话 = Err → 无托盘模式(warn 不失败,
    // 与 SNI 缺席同口径)。assert_initialized 断言要求 init 与后续 gtk
    // 调用同线程——本函数整体在一个线程内,满足。
    gtk::init().context("gtk 初始化失败(headless/无桌面会话 = 无托盘模式)")?;

    let logged_in = state.logged_in();
    // spec §5/§14:Linux 资产恒白系(顶栏恒深,不探测;SNI 无 template 面)
    let style = unix_tray_asset_style(false);
    let icon_on = make_icon(true, style.taskbar_light)?;
    let icon_dim = make_icon(false, style.taskbar_light)?;

    let (menu, items) = TrayMenu::build(logged_in, &state, false)?;

    // SNI 交互惯例:点击面板图标即弹菜单(menu_on_left_click 在 Linux 无
    // 事件面,显式 false 与 Windows 同值,语义由面板托管)。无双击入口:
    // 打开主窗走菜单项。
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Synshu")
        .with_icon(if logged_in {
            icon_on.clone()
        } else {
            icon_dim.clone()
        })
        .build()
        .context("创建 SNI 托盘失败")?;

    // 登录态 / 作业计数 watch:同步轮询样板与 Windows 同款。
    let mut login_rx = state.login_watch();
    let _ = login_rx.borrow_and_update();
    let mut count_rx = state.jobs_count_rx();
    let _ = count_rx.borrow_and_update();

    // 「检查更新…」的 async 桥(V4-3 T5:unix check-only 真身接通,同
    // Windows Task 14 手法):托盘线程无 tokio 上下文,备专属
    // current-thread 运行时同步阻塞跑 check。check 只触服务内部同步锁与
    // 自带超时的 HTTP 客户端,不依赖守护运行时的任务面,异运行时阻塞安全。
    let update_rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("创建托盘更新检查运行时失败")?;

    loop {
        if quit.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        // 菜单事件:SNI 宿主(面板)激活 → DBus → gtk 迭代内分发进 muda
        // 全局通道,此处逐条消化(处置语义三平台同一 dispatch)
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            items.dispatch_menu_event(&event, &state, &quit_tx, Some(&update_rt));
        }
        // 登录翻转 → 换图标(恒白 on/dim)+ 改菜单文案。indicator 写入在
        // 本 gtk 线程(跨线程 gtk = 未定义行为,须避)。
        if login_rx.has_changed().unwrap_or(false) {
            let logged = *login_rx.borrow_and_update();
            tracing::info!(logged, "登录态变化,切换托盘图标");
            let icon = if logged {
                icon_on.clone()
            } else {
                icon_dim.clone()
            };
            if let Err(err) = tray.set_icon(Some(icon)) {
                tracing::warn!(%err, "切换托盘图标失败");
            }
            items.login_item.set_text(if logged { "登出" } else { "登录" });
        }
        // 作业计数变化 → tooltip(Linux SNI 无 tooltip 面,调用为 no-op,
        // 保留调用点与 Windows 对齐;面板语义由「打开主窗」菜单项承载)
        if count_rx.has_changed().unwrap_or(false) {
            let n = *count_rx.borrow_and_update();
            if let Err(err) = tray.set_tooltip(Some(tray_tooltip(n))) {
                tracing::warn!(count = n, %err, "更新托盘 tooltip 失败");
            }
        }
        // gtk 泵:`gtk::main()` 的手工形态——非阻塞迭代排空挂起事件
        // (DBus/面板回调在迭代内分发),无事件立即返回;从不调用
        // main_quit,退出走轮询标志 + drop(指标随线程收尾 Passive)。
        for _ in 0..4 {
            let _ = gtk::main_iteration_do(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    drop(tray);
    Ok(())
}

// ---------- macOS NSStatusItem 臂(V4-3 T3;T0 尖刺 M1 实证形态) ----------

/// macOS 托盘装配请求(守护线程 → 主线程宿主):state/quit_tx 与
/// Windows/Linux 同参;`quit` 由发送方创建,宿主轮询,Drop 置位收尾。
/// pub 可见性仅为 [`macos_tray_channel`]/[`macos_tray_main`] 的签名面
/// (mtdssd 内部载荷,字段不公开)。
#[cfg(target_os = "macos")]
pub struct TrayRequest {
    state: std::sync::Arc<crate::state::DaemonState>,
    quit_tx: tokio::sync::watch::Sender<bool>,
    quit: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// 装配请求通道发送端(进程级单例——Daemon 启动锁保证全进程恰一次
/// spawn_tray)。
#[cfg(target_os = "macos")]
static TRAY_REQ_TX: std::sync::OnceLock<std::sync::mpsc::Sender<TrayRequest>> =
    std::sync::OnceLock::new();

/// macOS 托盘通道初建(mtdssd 的 macOS 入口在**派生守护线程之前**调用,
/// fix:T3 评审 minor①——原形态 channel 在 `macos_tray_main`(主线程)
/// 内首建,守护线程若先抢到 `spawn_tray` 即撞上 TRAY_REQ_TX 未置位,
/// 托盘静默降级;先建通道再分线程,时序由构造顺序保证)。发送端存入
/// [`TRAY_REQ_TX`],接收端交 [`macos_tray_main`](本调用方持有)。
#[cfg(target_os = "macos")]
pub fn macos_tray_channel(
) -> (std::sync::mpsc::Sender<TrayRequest>, std::sync::mpsc::Receiver<TrayRequest>)
{
    let (tx, rx) = std::sync::mpsc::channel::<TrayRequest>();
    let _ = TRAY_REQ_TX.set(tx.clone());
    (tx, rx)
}

/// macOS 托盘投递(守护线程侧):请求交主线程宿主,句柄不 join(托盘
/// 线程即进程主线程)。宿主缺席(mtdssd 之外嵌入/测试形态未起
/// [`macos_tray_channel`])= Err → 调用方降级无托盘模式。
#[cfg(target_os = "macos")]
pub(crate) fn spawn_tray(
    state: std::sync::Arc<crate::state::DaemonState>,
    quit_tx: tokio::sync::watch::Sender<bool>,
) -> anyhow::Result<TrayHandle> {
    use anyhow::Context as _;
    let tx = TRAY_REQ_TX.get().context("macOS 托盘主线程宿主未运行(测试/嵌入形态)")?;
    let quit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    tx.send(TrayRequest {
        state,
        quit_tx,
        quit: quit.clone(),
    })
    .context("托盘装配请求发送失败(主线程宿主已亡?)")?;
    Ok(TrayHandle {
        quit,
        join: None,
    })
}

/// macOS 托盘宿主(mtdssd 的 macOS 形态入口;**进程主线程**):消费
/// [`macos_tray_channel`] 的接收端,逐请求建 NSStatusItem + 手驱 NSApp
/// runloop 泵。永不返回——「退出」经 quit watch 交回守护线程,由其
/// shutdown 完毕后 `process::exit` 整体出清(runloop 无常规返回路径);
/// `--no-tray`/测试嵌入 = 请求永不来,本调用阻塞至进程退出。
///
/// 为什么在主线程:AppKit 硬约束(NSStatusItem/NSApplication 需
/// MainThreadMarker,tray-icon 文档 "an event loop must be running on the
/// main thread");T0 尖刺(M1 ✓)即此模式,代价 = main.rs 把 tokio 运行
/// 时挪后台线程(见 crates/daemon/src/main.rs macOS 入口注)。
#[cfg(target_os = "macos")]
pub fn macos_tray_main(rx: std::sync::mpsc::Receiver<TrayRequest>) -> ! {
    // 单请求形态(V4-3 T10 顺手收口:原 while-let 外环永不迭代——内环
    // park 挂起至 process::exit,clippy never_loop deny 实红;语义不变
    // 的直陈改写,发送端进程级单例,接收 Err 即不可达)。
    let Ok(req) = rx.recv() else {
        unreachable!("托盘请求通道发送端为进程级单例,不会先行消亡")
    };
    // 装配/运行期 panic(AppKit 异常面)= 降级无托盘:catch 后留痕,
    // 守护进程照常服务(spec「托盘缺席不失败」口径)。
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Err(err) = macos_tray_body(req) {
            tracing::error!(error = format!("{err:#}"), "macOS 托盘装配失败,无托盘模式继续");
        }
    }));
    if let Err(panic) = outcome {
        tracing::error!(
            panic = format!("{panic:?}"),
            "macOS 托盘宿主 panic,无托盘模式继续"
        );
    }
    // 请求已收尾(退出标志置位 → 泵环 break):守护侧主导退出,
    // 本线程挂起至 process::exit
    loop {
        std::thread::park();
    }
}

/// macOS 托盘宿主主体:AppKit 会话(T0 模式)→ 菜单与图标 → runMode 泵
/// 环。AppKit 调用全部内联在主线程(死锁坑:T0 实证主线程内不得
/// dispatch_sync 主队列——本形态无 dispatch 面)。
#[cfg(target_os = "macos")]
fn macos_tray_body(req: TrayRequest) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use objc2::rc::autoreleasepool;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use objc2_foundation::{NSDate, NSDefaultRunLoopMode, NSRunLoop};
    use tray_icon::menu::MenuEvent;
    use tray_icon::{TrayIconBuilder, TrayIconEvent};

    let TrayRequest {
        state,
        quit_tx,
        quit,
    } = req;
    let mtm = MainThreadMarker::new().context("托盘宿主不在主线程(不可达)")?;
    let logged_in = state.logged_in();
    // spec §14:macOS template 单色首选(白资产 + is_template,系统按菜
    // 单栏深浅自适应;探测二选一的退路不需要——tray-icon 支持 template)
    let style = unix_tray_asset_style(true);
    let icon_on = make_icon(true, style.taskbar_light)?;
    let icon_dim = make_icon(false, style.taskbar_light)?;

    autoreleasepool(|_pool| {
        // AppKit 会话:Accessory 政策 = 无 Dock 图标(托盘常驻形态)。
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        // 预热几轮 runloop(T0 坑5:NSStatusBarButton 启动瞬间 frame 未
        // 布局),随后才装配 NSStatusItem。
        let runloop = NSRunLoop::currentRunLoop();
        for _ in 0..3 {
            let deadline = NSDate::dateWithTimeIntervalSinceNow(0.05);
            let _ = runloop.runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &deadline);
        }

        // 菜单与事件处置(共用体;unix 无「自动安装」项)
        let (menu, items) = TrayMenu::build(logged_in, &state, false)?;

        // macOS 惯例:单击状态项即弹菜单(AppKit 原生交互;Windows 的
        // 「右键菜单+双击唤起」惯例不带过来——tray-icon 的 macOS 臂不产
        // DoubleClick 事件,单击弹菜单即 mac 的「打开」入口,开主窗走
        // 菜单项)。
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(true)
            .with_icon_as_template(style.template)
            .with_tooltip("Synshu")
            .with_icon(if logged_in {
                icon_on.clone()
            } else {
                icon_dim.clone()
            })
            .build()
            .context("创建 NSStatusItem 托盘失败")?;

        // 登录态 / 作业计数 watch:同步轮询样板与 Windows 同款(tokio
        // watch 接收端的同步面跨线程可用)。
        let mut login_rx = state.login_watch();
        let _ = login_rx.borrow_and_update();
        let mut count_rx = state.jobs_count_rx();
        let _ = count_rx.borrow_and_update();

        // 「检查更新…」的 async 桥(V4-3 T5:unix check-only 真身接通,
        // 同 Windows Task 14 手法):托盘线程无 tokio 上下文,备专属
        // current-thread 运行时同步阻塞跑 check(异运行时阻塞安全,见
        // Linux 臂注)。
        let update_rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("创建托盘更新检查运行时失败")?;

        // 主线程泵环(Windows 泵同节奏):事件到达即刻醒,否则 ~150ms 轮空。
        // 登录/计数翻转与菜单处置都在本线程落托盘面(跨线程 AppKit =
        // 未定义行为,须避)。
        loop {
            if quit.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            // 剪切板系统层泵拍(V4-3 T10):AppKit/Carbon 全量主线程亲和,
            // 托盘泵每拍复用——命令缝排干/changeCount 500ms 档轮询/下载落
            // 箱回写(槽未置 = 启动竞窗/宿主缺席的空转面,clipmac 内收敛)。
            #[cfg(target_os = "macos")]
            crate::clipboard::clipmac::pump_tick();
            // NSEvent 排干(V4-3 T10):runMode 泵只跑 runloop 源与定
            // 时器,不拉 NSApp 事件队列——此处排干是 NSApp 队列卫生面
            // (deadline = distantPast 非阻塞,与 Windows 泵排干同款纪
            // 律)。注意:Carbon RegisterEventHotKey 的热键事件**不走此
            // 队列**(实机实证),其通路 = clipmac::carbon_pump 的
            // ReceiveNextEvent 泵(上方 pump_tick 拍内)。
            #[cfg(target_os = "macos")]
            {
                while let Some(ev) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                    objc2_app_kit::NSEventMask::KeyDown,
                    Some(&NSDate::distantPast()),
                    unsafe { NSDefaultRunLoopMode },
                    true,
                ) {
                    app.sendEvent(&ev);
                }
            }
            // 菜单事件:muda 在菜单 action 回调里转入全局通道,此处逐条消化
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                items.dispatch_menu_event(&event, &state, &quit_tx, Some(&update_rt));
            }
            // 托盘图标事件通道照排(防积压;Click/Enter/Move/Leave 高频
            // 噪音逐条丢弃):macOS 无 DoubleClick 面,单击已弹菜单。
            while TrayIconEvent::receiver().try_recv().is_ok() {}
            // 登录翻转 → 换图标(template 面沿 set_icon_with_as_template
            // 保住——set_icon 在 macOS 臂会把 template 位洗掉)+ 改菜单文案
            if login_rx.has_changed().unwrap_or(false) {
                let logged = *login_rx.borrow_and_update();
                tracing::info!(logged, "登录态变化,切换托盘图标");
                let icon = if logged {
                    icon_on.clone()
                } else {
                    icon_dim.clone()
                };
                if let Err(err) = tray.set_icon_with_as_template(Some(icon), style.template) {
                    tracing::warn!(%err, "切换托盘图标失败");
                }
                items.login_item.set_text(if logged { "登出" } else { "登录" });
            }
            // 作业计数变化 → tooltip(NSStatusBarButton setToolTip 原生面)
            if count_rx.has_changed().unwrap_or(false) {
                let n = *count_rx.borrow_and_update();
                if let Err(err) = tray.set_tooltip(Some(tray_tooltip(n))) {
                    tracing::warn!(count = n, %err, "更新托盘 tooltip 失败");
                }
            }
            let deadline = NSDate::dateWithTimeIntervalSinceNow(0.15);
            let _ = runloop.runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &deadline);
        }
        // 收尾:同线程 drop TrayIcon(removeStatusItem),菜单栏图标即时消失。
        drop(tray);
        Ok(())
    })
}

#[cfg(all(
    test,
    any(windows, target_os = "linux", target_os = "macos")
))]
mod asset_tests {
    //! 托盘资产内联单测(V3-2):四态 PNG 全部可解码、32×32、RGBA——
    //! 在测试期就拦住资产损坏/尺寸漂移,而不是等托盘线程运行时才炸。
    use super::{tray_icon_png, ICON_SIZE};

    #[test]
    fn tray_assets_decode_32x32_rgba() {
        for (logged, light) in [(true, false), (false, false), (true, true), (false, true)] {
            let bytes = tray_icon_png(logged, light);
            let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .expect("PNG 头解码");
            let mut buf = vec![0u8; reader.output_buffer_size()];
            let info = reader.next_frame(&mut buf).expect("像素解码");
            assert_eq!((info.width, info.height), (ICON_SIZE, ICON_SIZE), "必须 32×32");
            assert_eq!(
                info.color_type,
                png::ColorType::Rgba,
                "必须 RGBA(含透明通道)"
            );
        }
    }
}

#[cfg(all(test, windows))]
mod windows_tray_event_tests {
    //! 托盘图标事件 → 动作判定(纯函数)单测:构造真实 `TrayIconEvent`
    //! 逐变体钉死「双击拉起主窗、其余不动作」。tray-icon 是 cfg(windows)
    //! 依赖,本模块随之门控(Linux 交叉检查构建不进依赖图)。
    use super::tray_event_opens_main;
    use tray_icon::dpi::PhysicalPosition;
    use tray_icon::{MouseButton, Rect, TrayIconEvent, TrayIconId};

    /// 最小事件坐标面(判定只看变体,坐标恒零)。
    fn pos() -> PhysicalPosition<f64> {
        PhysicalPosition::new(0.0, 0.0)
    }

    #[test]
    fn double_click_any_button_opens_main_window() {
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            let ev = TrayIconEvent::DoubleClick {
                id: TrayIconId::new("mtdss"),
                position: pos(),
                rect: Rect::default(),
                button,
            };
            assert!(tray_event_opens_main(&ev), "双击({button:?})必须拉起主窗");
        }
    }

    #[test]
    fn click_enter_move_leave_never_open() {
        let mk = || TrayIconId::new("mtdss");
        let events = [
            TrayIconEvent::Click {
                id: mk(),
                position: pos(),
                rect: Rect::default(),
                button: MouseButton::Left,
                button_state: tray_icon::MouseButtonState::Up,
            },
            TrayIconEvent::Click {
                id: mk(),
                position: pos(),
                rect: Rect::default(),
                button: MouseButton::Left,
                button_state: tray_icon::MouseButtonState::Down,
            },
            TrayIconEvent::Enter { id: mk(), position: pos(), rect: Rect::default() },
            TrayIconEvent::Move { id: mk(), position: pos(), rect: Rect::default() },
            TrayIconEvent::Leave { id: mk(), position: pos(), rect: Rect::default() },
        ];
        for ev in &events {
            assert!(!tray_event_opens_main(ev), "非双击事件({ev:?})不得拉起主窗");
        }
    }
}
