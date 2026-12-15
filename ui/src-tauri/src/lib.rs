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
//! 前端消费后走 `open_clipboard_window` 开独立窗(单例置前)。V4-2 R3b
//! 起 `--clipboard-transfer <entry_id>`(daemon 粘贴渲染臂拉起粘贴传输
//! 小窗)同构镜像:冷启动标记 + `take_clipboard_transfer_request`、热
//! 转发 `daemon://open-clipboard-transfer`(payload {entry_id})——前端
//! 消费后走 `open_clipboard_transfer_window` 开独立窗(单例置前)。
//! 目标目录不跨单实例进程边界(daemon 经 `MTDSS_CLIP_TARGET` 环境变量
//! 交给**被拉起进程**,暖启时该进程随即退出):带参启动进程在路由标记
//! 置位同处把环境值**落盘转交**(`ui-clip-transfer-<id>.txt`,见
//! [`stash_clip_transfer_target`]),窗口进程经
//! `take_clipboard_transfer_target` 读走即焚。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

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

/// 粘贴传输小窗路由:目标目录探测失败哨兵(R3b;daemon 侧
/// uilaunch::CLIP_TARGET_ERROR 的镜像,逐字对齐——daemon 恒写
/// `MTDSS_CLIP_TARGET`,缺席视为探测失败同款「无法确定粘贴目标」收口,
/// 无选择器退路)。
pub(crate) const CLIP_TARGET_ERROR: &str = "!error";

/// 冷启动 `--clipboard-transfer <entry_id>` 路由载荷(R3b,镜像
/// OPEN_CLIPBOARD_REQUESTED,载荷多一枚 entry_id):take-once,由前端
/// 挂载后的 [`take_clipboard_transfer_request`] 拉取消费。
static CLIP_TRANSFER_ENTRY: Mutex<Option<String>> = Mutex::new(None);

/// entry_id 形校验(路径缝防线):daemon 条目 id 是 hex,放行字母数字与
/// 连字符/下线(上限 128);其余(含 `..`/分隔符/控制字符)一律拒——
/// 防 argv 伪造拼路径(stash 文件名含 entry_id,不可信输入不进文件名)。
pub(crate) fn clip_entry_id_valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 参数表 → `--clipboard-transfer` 载荷(纯函数,单测钉形):`flag` 后
/// 紧邻位即 entry_id;缺载荷或形不合法返回 None(不带 id 的裸参数不路由,
/// 不猜)。
fn clip_transfer_entry_from_args(args: &[String]) -> Option<String> {
    let pos = args.iter().position(|a| a == "--clipboard-transfer")?;
    let id = args.get(pos + 1)?;
    if clip_entry_id_valid(id) {
        Some(id.clone())
    } else {
        None
    }
}

/// 目标目录转交 stash 文件路径(entry_id 已过 [`clip_entry_id_valid`]
/// 形校验才可调用):`{mtdss_home}/ui-clip-transfer-{id}.txt`,内容 =
/// 目标目录原串(或哨兵)。落盘转交的理由见模块头注:环境变量只在被
/// 拉起进程,暖启时该进程被单实例回调顶替退出,argv(单实例回调唯一
/// 透传面)按 daemon 裁定不携目录(免转义)——文件是两进程都能读的
/// 确定缝。写进程 = 带参启动进程(路由标记置位同处,先于单实例转发);
/// 读进程 = 小窗所在进程(`take_clipboard_transfer_target` 读走即焚)。
/// 时序天然无竞:stash 写先于单实例 argv 转发(Builder setup 之前),
/// 读必在转发事件之后。
pub(crate) fn clip_transfer_stash_path(entry_id: &str) -> Option<std::path::PathBuf> {
    if !clip_entry_id_valid(entry_id) {
        return None;
    }
    Some(
        mtdss_ipc::mtdss_home().join(format!("ui-clip-transfer-{entry_id}.txt")),
    )
}

/// 带参启动进程的启动期收口(在 [`run`] 最顶、Builder 装配前调,保证
/// 先于单实例回调的转发与退出):解析载荷 → 落盘转交目标目录 → 置冷启动
/// 标记。stash 写失败不阻断(best-effort;读侧缺席 = 哨兵同款错误态,
/// daemon 渲染臂照样在 ≤5s 收到 ack 恒回空 HDROP,不悬挂)。
fn boot_clipboard_transfer() {
    let Some(id) = clip_transfer_entry_from_args(&std::env::args().collect::<Vec<_>>()) else {
        return;
    };
    let target = std::env::var("MTDSS_CLIP_TARGET").unwrap_or_else(|_| CLIP_TARGET_ERROR.into());
    if let Some(p) = clip_transfer_stash_path(&id) {
        match std::fs::write(&p, &target) {
            Ok(()) => tracing::info!(id = %id, dir = %target, "粘贴传输目标目录已落盘转交"),
            Err(err) => tracing::warn!(id = %id, %err, "粘贴传输目标目录落盘失败(窗口将显无目标错误态)"),
        }
    }
    if let Ok(mut slot) = CLIP_TRANSFER_ENTRY.lock() {
        *slot = Some(id);
    }
}

/// 冷启动 `--clipboard-transfer <entry_id>` 路由标记的取走口(R3b):
/// Some(entry_id) = 本次进程以带参启动且尚未消费,前端应开粘贴传输小窗。
/// 取走即清(幂等:二次调用恒 None,防重复开窗)。
#[tauri::command]
fn take_clipboard_transfer_request() -> Option<String> {
    CLIP_TRANSFER_ENTRY.lock().ok().and_then(|mut s| s.take())
}

/// bundle 内 mtdssd 候选路径(unix 桌面形态;V4-3 T1):bundle.resources
/// 在 unix 不落「主二进制同目录」——macOS .app=Contents/Resources,
/// Linux AppImage/deb=<prefix>/usr/lib/{productName}(实测 2.12.5 布局;
/// 计划/spec §7.2 的「find_daemon_bin 同目录规则天然成立」假设对 AppImage
/// 不成立,此桥补位)。「Synshu」与 tauri.conf.json productName/mainBinaryName
/// 及打包布局对齐;find_daemon_bin 的 MTDSSD_BIN 逃生口优先级最高。
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn bundled_daemon_candidate() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let prefix = exe.parent()?.parent()?;
    if cfg!(target_os = "macos") {
        // .app:Contents/MacOS/Synshu → Contents/Resources/mtdssd
        (prefix.file_name() == Some(std::ffi::OsStr::new("Contents")))
            .then(|| prefix.join("Resources").join("mtdssd"))
    } else {
        // AppImage 挂载(/tmp/.mount_*/usr/bin)与 deb(/usr/bin)同构:
        // <prefix>/usr/bin/Synshu → <prefix>/usr/lib/Synshu/mtdssd
        Some(prefix.join("lib").join("Synshu").join("mtdssd"))
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // unix bundle 布局桥(V4-3 T1,见 bundled_daemon_candidate):把
    // bundle 内 mtdssd 填进 MTDSSD_BIN。run() 起点尚在 Builder 装配前
    //(单线程),set_var 的多线程顾虑不成立;dev(裸 cargo run)形态下
    // 候选不存在 → no-op。
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if let Some(cand) = bundled_daemon_candidate()
        && cand.is_file()
    {
        unsafe { std::env::set_var("MTDSSD_BIN", &cand) };
    }
    // 冷启动路由标记:置位(见各标记注释)。`--clipboard-transfer`(R3b)
    // 先收口:stash 落盘必须在单实例转发之前(时序纪律见
    // clip_transfer_stash_path 注),故在 Builder 装配前。
    if std::env::args().any(|a| a == "--update-page") {
        OPEN_UPDATE_REQUESTED.store(true, Ordering::Release);
    }
    if std::env::args().any(|a| a == "--clipboard-page") {
        OPEN_CLIPBOARD_REQUESTED.store(true, Ordering::Release);
    }
    boot_clipboard_transfer();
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
        // `--clipboard-transfer <entry_id>` 路由(V4-2 R3b):daemon 粘贴
        // 渲染臂拉起 ui.exe 带参 → 本回调转发 `daemon://open-clipboard-
        // transfer`(payload {entry_id}),由既有前端开粘贴传输小窗(单例
        // 置前;目标目录经启动期 stash 落盘转交,见模块头注)。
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
            let xfer_id = clip_transfer_entry_from_args(&args);
            if let Some(id) = xfer_id.clone()
                && let Err(err) = app.emit(
                    "daemon://open-clipboard-transfer",
                    serde_json::json!({ "entry_id": id }),
                )
            {
                tracing::warn!(%err, "单实例路由:粘贴传输窗打开事件发送失败");
            }
            // R4j 用户钦定:粘贴/剪切板页唤起 = 独立小窗的事,主窗不再
            // 跟着唤起(此前无条件 show+focus = 「弹小窗主页面也唤起」
            // 根因之一)。纯唤起(无路由参数)才恢复+显示+聚焦主窗;
            // --update-page 是主窗内覆盖层,仍随唤起。
            let clip_page_launch = args.iter().any(|a| a == "--clipboard-page");
            if xfer_id.is_none() && !clip_page_launch
                && let Some(win) = app.get_webview_window("main")
            {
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
            // R4j 用户钦定:主窗默认 visible:false(见 tauri.conf),由本
            // 门统一显窗——带粘贴传输/剪切板页参数的会话只开对应小窗,
            // 主窗保持隐藏(托盘常驻语义);其余一切正常启动路径(含
            // --update-page 覆盖层)显主窗。标记在装配前已置位(见 run
            // 头注),此处只读不消费(取走口归前端)。
            {
                use tauri::Manager as _;
                let transfer_only = CLIP_TRANSFER_ENTRY
                    .lock()
                    .map(|s| s.is_some())
                    .unwrap_or(false);
                let clip_page_only = OPEN_CLIPBOARD_REQUESTED.load(Ordering::Acquire);
                if !transfer_only
                    && !clip_page_only
                    && let Some(w) = app.get_webview_window("main")
                    && let Err(err) = w.show()
                {
                    tracing::warn!(%err, "启动显主窗失败");
                }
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
            ipc_bridge::clipboard_note_copy,
            ipc_bridge::clipboard_arm_shell,
            ipc_bridge::clipboard_paste_complete,
            ipc_bridge::clipboard_capture_get,
            ipc_bridge::clipboard_capture_set,
            ipc_bridge::clipboard_capture_now,
            ipc_bridge::clipboard_sync_get,
            ipc_bridge::clipboard_sync_set,
            ipc_bridge::clipboard_transfer_claim,
            ipc_bridge::clipboard_transfer_start,
            ipc_bridge::clipboard_transfer_window_ack,
            cmd_settings::settings_get,
            cmd_settings::settings_set,
            cmd_settings::roots_set,
            take_open_update_request,
            take_clipboard_page_request,
            take_clipboard_transfer_request,
            ipc_bridge::open_clipboard_transfer_window,
            ipc_bridge::take_clipboard_transfer_target,
            dropresolve::drop_resolve_at_cursor,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// entry_id 形校验(路径缝防线):hex/字母数字-下线放行;空串/超长/
    /// 路径分隔符/`..`/控制字符/Unicode 一律拒——stash 文件名含 entry_id,
    /// argv 不可信输入不得拼出逃逸路径。
    #[test]
    fn clip_entry_id_valid_gates_path_safe_shapes() {
        assert!(clip_entry_id_valid("0123456789abcdef0123456789abcdef"));
        assert!(clip_entry_id_valid("abc-DEF_123"));
        assert!(!clip_entry_id_valid(""), "空串拒");
        assert!(!clip_entry_id_valid(&"a".repeat(129)), "超长拒");
        assert!(!clip_entry_id_valid("../evil"), "相对路径拒");
        assert!(!clip_entry_id_valid("a/b"), "分隔符拒");
        assert!(!clip_entry_id_valid("a\\b"), "Windows 分隔符拒");
        assert!(!clip_entry_id_valid("a b"), "空格拒(daemon hex 不含)");
        assert!(!clip_entry_id_valid("条目"), "非 ASCII 拒");
    }

    /// 参数表解析(纯函数):flag 后紧邻位即载荷;缺载荷/形不合法/无 flag
    /// 一律 None(不路由不猜)。
    #[test]
    fn clip_transfer_entry_from_args_scans_flag_neighbor() {
        let args = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
        assert_eq!(
            clip_transfer_entry_from_args(&args(&[
                "ui.exe",
                "--clipboard-transfer",
                "e1a2"
            ])),
            Some("e1a2".into())
        );
        assert_eq!(
            clip_transfer_entry_from_args(&args(&["ui.exe", "--clipboard-transfer"])),
            None,
            "缺载荷不路由"
        );
        assert_eq!(
            clip_transfer_entry_from_args(&args(&["ui.exe", "--clipboard-transfer", "../x"])),
            None,
            "形不合法不路由"
        );
        assert_eq!(
            clip_transfer_entry_from_args(&args(&["ui.exe"])),
            None,
            "无 flag 不路由"
        );
    }

    /// stash 路径钉形:合法 id 落 mtdss_home 下定名文件;非法 id 恒 None
    /// (不进文件系统面)。
    #[test]
    fn clip_transfer_stash_path_only_for_valid_ids() {
        let p = clip_transfer_stash_path("abc123").expect("合法 id 必有路径");
        assert!(p.file_name().unwrap() == "ui-clip-transfer-abc123.txt");
        assert_eq!(clip_transfer_stash_path("../x"), None);
        assert_eq!(clip_transfer_stash_path(""), None);
    }
}
