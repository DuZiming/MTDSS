//! MTDSS 主窗口壳(Tauri v2):前端(React)经本 crate 的桥接命令访问
//! daemon IPC。见 ipc_bridge 模块文档:启动即尝试连接/拉起 mtdssd,
//! 事件转发为 `daemon://*` 窗口事件(守护进程优雅退出 `event.quit` 则由
//! 桥直接关窗,fix-wave Defect D),RPC 命令带超时(通用 10s,浏览/更新
//! 检查 35s)。
//! 单实例(tauri-plugin-single-instance):二次启动不新开进程窗,
//! 唤起既有主窗并聚焦——托盘「打开主窗口」重复点击即走此路聚焦;
//! 二次启动带 `--update-page`(托盘「检查更新…」拉起更新窗,Task 14)
//! 另转发 `daemon://open-update`,前端据此打开更新页覆盖层。冷启动
//! (无既有实例)同参数直接启动时,经 `OPEN_UPDATE_REQUESTED` 标记 +
//! `take_open_update_request` 命令由前端挂载后拉取消费。V4-2 Task 11
//! 起 `--clipboard-page`(daemon Alt+Shift+V 热键拉起超级剪切板窗)
//! 全套镜像同一双路:冷启动标记 `OPEN_CLIPBOARD_REQUESTED` +
//! `take_clipboard_page_request`,热转发 `daemon://open-clipboard`——
//! 前端消费后走 `open_clipboard_window` 开独立窗(单例置前)。

use std::sync::atomic::{AtomicBool, Ordering};

mod cmd_settings;
mod dropresolve;
mod ipc_bridge;
mod popout;

/// 冷启动 `--update-page` 路由标记(Task 15):ui.exe 带 `--update-page`
/// 直接启动且无既有实例可转发(单实例回调只在**第一个**实例进程内触发)
/// → 置位。由前端挂载后的 [`take_open_update_request`] 拉取消费(取走即
/// 清)。不直接 emit:setup 先于 webview 加载完成,事件会落在前端监听器
/// 注册之前而丢失(冷启动 WebView2 可达数秒),拉取式消费与加载耗时
/// 彻底解耦。
static OPEN_UPDATE_REQUESTED: AtomicBool = AtomicBool::new(false);

/// 冷启动 `--update-page` 路由标记的取走口(Task 15):true = 本次进程
/// 以 `--update-page` 启动且尚未消费,前端应打开更新页覆盖层。取走即清
/// (幂等:二次调用恒 false,防重复开页)。
#[tauri::command]
fn take_open_update_request() -> bool {
    OPEN_UPDATE_REQUESTED.swap(false, Ordering::AcqRel)
}

/// 冷启动 `--clipboard-page` 路由标记(V4-2 Task 11,镜像
/// OPEN_UPDATE_REQUESTED 全套):daemon Alt+Shift+V 热键拉起 ui.exe 带
/// `--clipboard-page` 且无既有实例可转发(单实例回调只在**第一个**实例
/// 进程内触发)→ 置位。由前端挂载后的 [`take_clipboard_page_request`]
/// 拉取消费(取走即清),消费面即调 `open_clipboard_window`(ipc_bridge)
/// 开剪切板独立窗。不直接 emit:setup 先于 webview 加载完成,事件会落在
/// 前端监听器注册之前而丢失(冷启动 WebView2 可达数秒),拉取式消费与
/// 加载耗时彻底解耦。
static OPEN_CLIPBOARD_REQUESTED: AtomicBool = AtomicBool::new(false);

/// 冷启动 `--clipboard-page` 路由标记的取走口(V4-2 Task 11):true =
/// 本次进程以 `--clipboard-page` 启动且尚未消费,前端应开剪切板独立窗。
/// 取走即清(幂等:二次调用恒 false,防重复开窗)。
#[tauri::command]
fn take_clipboard_page_request() -> bool {
    OPEN_CLIPBOARD_REQUESTED.swap(false, Ordering::AcqRel)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 冷启动路由标记:置位(见各标记注释)。
    if std::env::args().any(|a| a == "--update-page") {
        OPEN_UPDATE_REQUESTED.store(true, Ordering::Release);
    }
    if std::env::args().any(|a| a == "--clipboard-page") {
        OPEN_CLIPBOARD_REQUESTED.store(true, Ordering::Release);
    }
    tauri::Builder::default()
        // 单实例必须最先注册(官方建议):第二实例启动即触达回调——
        // 唤起既有主窗(恢复最小化 + 显示 + 聚焦)后自身退出;窗口缺失
        //(理论不可达:tauri.conf.json 唯一窗口 label 缺省为 "main")则
        // 静默放过。unminimize 必须先行(fix-wave):Windows 的 show()
        // 只置可见位、不反转最小化态(SW_SHOW ≠ SW_RESTORE),最小化的
        // 主窗此前仅 show+set_focus 时表现为「托盘唤起无响应」。
        // `--update-page` 路由(Task 15):托盘「检查更新…」拉起 ui.exe
        // 带参 → 本回调转发 `daemon://open-update`,由既有前端打开更新
        // 页覆盖层(与唤起聚焦并存:更新页叠在既有界面上层)。
        // `--clipboard-page` 路由(V4-2 Task 11):daemon Alt+Shift+V 热
        // 键拉起 ui.exe 带参 → 本回调转发 `daemon://open-clipboard`,由
        // 既有前端开剪切板独立窗(单例置前)。
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            use tauri::{Emitter as _, Manager as _};
            if args.iter().any(|a| a == "--update-page")
                && let Err(err) = app.emit("daemon://open-update", ())
            {
                tracing::warn!(%err, "单实例路由:更新页打开事件发送失败");
            }
            if args.iter().any(|a| a == "--clipboard-page")
                && let Err(err) = app.emit("daemon://open-clipboard", ())
            {
                tracing::warn!(%err, "单实例路由:剪切板窗打开事件发送失败");
            }
            if let Some(win) = app.get_webview_window("main") {
                if let Err(err) = win.unminimize() {
                    tracing::warn!(%err, "单实例唤起:恢复最小化主窗失败");
                }
                if let Err(err) = win.show() {
                    tracing::warn!(%err, "单实例唤起:显示主窗失败");
                }
                if let Err(err) = win.set_focus() {
                    tracing::warn!(%err, "单实例唤起:聚焦主窗失败");
                }
            }
        }))
        .plugin(tauri_plugin_opener::init())
        // 系统目录选择器(Task 12「下载到本机…」):经 ipc_bridge::pick_folder
        // 包装为 Tauri 命令,前端不直接依赖插件的 JS 命令面
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // 常驻 IPC 泵:连接/拉起 daemon + 事件转发;桥状态注册进 app
            ipc_bridge::setup(app.handle().clone());
            // field r21 #4:F12 拦截——devtools feature 已从 Cargo.toml 撤除
            // (WebView2 层 AreDevToolsEnabled=false,F12 静默;JS 层 F5/F7
            // 拦截在 App.tsx 捕获相位)。
            // field 诊断回退(2026-11-23 弹窗样式根因已定位=CSP 拒运行时
            // <style>,静态 css 修复):主窗 devtools 自开随诊断撤;弹窗
            // 归因钩子 MTDSS_POPUP_TEST(popout.rs)保留至波尾清场。
            // field 自复现(2026-11-23;r12 扩双弹):MTDSS_POPUP_TEST=1 →
            // 3s/6s 各弹一枚测试预览(假载荷,kind=image)——双窗验证多开
            // (第二窗=运行时创建路径)+Esc/X 真销毁+探针;归因探针在
            // popout.rs 的 boot eval 同 spawn 内(见 popout.rs r10e 注)。
            if std::env::var("MTDSS_POPUP_TEST").ok().as_deref() == Some("1") {
                let h = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    for (delay, name) in
                        [(3u64, "自复现A.jpg"), (6, "自复现B.jpg")]
                    {
                        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                        let payload = serde_json::json!({
                            "title": name,
                            "boot": { "req": { "kind": "image", "urls": {}, "meta": { "name": name, "size": 1 } }, "handle": format!("test-{name}") }
                        });
                        if let Err(e) = crate::popout::preview_popout(h.clone(), payload).await {
                            eprintln!("[popup-test] err: {e}");
                        }
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ipc_bridge::daemon_hello,
            ipc_bridge::status,
            ipc_bridge::devices,
            ipc_bridge::list,
            ipc_bridge::stat,
            ipc_bridge::delete,
            ipc_bridge::fs_move,
            ipc_bridge::fs_copy,
            ipc_bridge::transfer_start,
            ipc_bridge::transfer_list,
            ipc_bridge::transfer_pause,
            ipc_bridge::transfer_resume,
            ipc_bridge::transfer_cancel,
            ipc_bridge::transfer_reinitiate,
            ipc_bridge::transfer_clear,
            ipc_bridge::update_check,
            ipc_bridge::update_state,
            ipc_bridge::update_apply,
            ipc_bridge::clipboard_files,
            ipc_bridge::copy_text,
            ipc_bridge::pick_folder,
            ipc_bridge::pick_ca_cert,
            ipc_bridge::login_request_code,
            ipc_bridge::login_verify,
            ipc_bridge::login_submit_code,
            ipc_bridge::login_status,
            ipc_bridge::login_evict,
            ipc_bridge::login_cancel,
            ipc_bridge::login_qr_begin,
            ipc_bridge::login_qr_status,
            ipc_bridge::approval_respond,
            ipc_bridge::kv_get,
            ipc_bridge::kv_put,
            ipc_bridge::preview_open,
            ipc_bridge::preview_close,
            popout::preview_popout,
            ipc_bridge::logout,
            ipc_bridge::open_clipboard_window,
            ipc_bridge::close_clipboard_window,
            ipc_bridge::clipboard_list,
            ipc_bridge::clipboard_get,
            ipc_bridge::clipboard_thumb,
            ipc_bridge::clipboard_make_newest,
            ipc_bridge::clipboard_copy,
            ipc_bridge::clipboard_delete,
            ipc_bridge::clipboard_capture_get,
            ipc_bridge::clipboard_capture_set,
            ipc_bridge::clipboard_sync_get,
            ipc_bridge::clipboard_sync_set,
            cmd_settings::settings_get,
            cmd_settings::settings_set,
            cmd_settings::roots_set,
            take_open_update_request,
            take_clipboard_page_request,
            dropresolve::drop_resolve_at_cursor,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
