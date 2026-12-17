//! 门内 X11 剪切板 e2e(V4-3 T8):env 门 `MTDSS_X11_TESTS=1` 且 DISPLAY
//! 在场才跑(WSL:`apt install xvfb` 后 `xvfb-run -a cargo test -p
//! mtdss-daemon --test clipx11_xvfb`;CI ubuntu 臂加 xvfb 亦可直跑)。
//! 三臂(T8 brief Step 1 两臂 + T9 增手动导入臂):
//! - **捕获臂**:第二 x11rb 连接扮「其他应用」——set_selection_owner +
//!   写 UTF8_STRING 属性 + **应答 SelectionRequest**(TARGETS/数据两相,
//!   X11 属主协议的测试侧真身;不应答 = 属主沉默,daemon 读序超时)→
//!   daemon 侧 clipx11 线程 XFixes 感知 → TARGETS 偏好读 → store 见文字
//!   条目;
//! - **写回臂**:daemon SetText(clipboard.copy/autosync 同缝)→ daemon
//!   成为属主 → 其他应用 ConvertSelection 读回写回文字(paste 面成立,
//!   daemon 的 SelectionRequest 应答服务真身)→ 自家**不再捕获**(store
//!   无写回文字条目——回声面成立);
//! - **手动导入臂**(V4-3 T9):daemon 仍属主时 clip_capture_now_for_test
//!   (活动层一次性同步读 → capture 纯核入板)成功导入写回文字并入板
//!   ——capture_now 的 X11 读取面真协议流。
//!
//! 测试经 `Daemon::start`(tempdir home,tray:false——生产启动门不触发)
//! 与 doc(hidden) 直驱缝显式起 clipx11 线程;X 事件真流由 xvfb 提供,零
//! 真实桌面触碰。
#![cfg(target_os = "linux")]

use std::path::Path;
use std::time::Duration;

use serde_json::json;
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    self, AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, SelectionNotifyEvent,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::x11_utils::Serialize as _;

/// 门:env + DISPLAY(两者齐备才跑;缺席 = 跳过留痕)。
fn gate_ready() -> bool {
    let env_on = std::env::var("MTDSS_X11_TESTS").ok().as_deref() == Some("1");
    let display = std::env::var("DISPLAY").map(|d| !d.is_empty()).unwrap_or(false);
    if !(env_on && display) {
        eprintln!("skip: gate env_on={env_on} display={display}");
        return false;
    }
    true
}

/// 临时 home + 显式 recv_dir 的启动选项(不碰真实 mtdss home;
/// clipfuse_e2e 同款)。
fn opts(home: &Path) -> mtdss_daemon::DaemonOpts {
    mtdss_daemon::DaemonOpts {
        recv_dir: home.join("inbox"),
        tray: false,
        authorized_roots: None,
        inbox_staging: None,
        inbox_publish: false,
        photo_serve: false,
        ctrl_tuning: None,
    }
}

/// 「其他应用」侧的属主应答(排干该连接的 SelectionRequest:TARGETS →
/// [UTF8_STRING] 原子表;UTF8_STRING → 文字字节;其余拒答 property=None
/// ——X11 属主协议的测试侧真身)。不做阻塞等待,调用方在轮询节奏里反复
/// 驱动。
fn serve_as_owner(
    conn: &RustConnection,
    fake_app: u32,
    targets: u32,
    utf8: u32,
    text: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    while let Some(ev) = conn.poll_for_event()? {
        let Event::SelectionRequest(r) = ev else {
            continue; // SelectionClear 等:丢弃
        };
        if r.owner != fake_app {
            continue;
        }
        let served = if r.target == targets {
            conn.change_property32(
                PropMode::REPLACE,
                r.requestor,
                r.property,
                AtomEnum::ATOM,
                &[utf8],
            )
            .is_ok()
        } else if r.target == utf8 {
            conn.change_property8(PropMode::REPLACE, r.requestor, r.property, utf8, text)
                .is_ok()
        } else {
            false
        };
        let notify = SelectionNotifyEvent {
            response_type: xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: r.time,
            requestor: r.requestor,
            selection: r.selection,
            target: r.target,
            property: if served { r.property } else { x11rb::NONE },
        };
        // 核心 SelectionNotify 序列化 24 字节 → 补零 32 字节事件帧
        let payload = notify.serialize();
        let mut wire = [0u8; 32];
        wire[..payload.as_ref().len()].copy_from_slice(payload.as_ref());
        conn.send_event(false, r.requestor, xproto::EventMask::NO_EVENT, wire)?;
        conn.flush()?;
    }
    Ok(())
}

/// 其他应用侧的 ConvertSelection 读(CLIPBOARD/UTF8_STRING → 字节):设
/// 请求属性 → 轮询 SelectionNotify → GetProperty 取回字节。属性缺席 /
/// 拒应答 / 超时 = Err(调用方重试——属主换手是异步事件)。
fn request_selection_text(
    conn: &RustConnection,
    clipboard: u32,
    utf8: u32,
    requestor: u32,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let prop = conn
        .intern_atom(false, b"MTDSS_TEST_SEL")
        .map_err(Box::new)?
        .reply()
        .map_err(Box::new)?
        .atom;
    conn.convert_selection(requestor, clipboard, utf8, prop, x11rb::CURRENT_TIME)
        .map_err(Box::new)?;
    conn.flush().map_err(Box::new)?;
    // 轮询事件面(≤2s):SelectionNotify 带属性 = 应答就位
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(Event::SelectionNotify(n)) = conn.poll_for_event().map_err(Box::new)? {
            if n.requestor == requestor && n.property != x11rb::NONE {
                let reply = conn
                    .get_property(false, requestor, prop, AtomEnum::ANY, 0, 0x1_0000)
                    .map_err(Box::new)?
                    .reply()
                    .map_err(Box::new)?;
                return Ok(reply.value);
            }
            // 拒应答不算终局(属主换手窗内常见):外层重试
        }
        if std::time::Instant::now() >= deadline {
            return Err("2s 内未见 SelectionNotify".into());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// store 内是否存在给定全文的文字条目(doc(hidden) 快照投影直读)。
fn store_has_text(daemon: &mtdss_daemon::Daemon, text: &str) -> bool {
    daemon
        .clipboard_entries_snapshot()
        .iter()
        .any(|e| e.get("text") == Some(&json!(text)))
}

/// 捕获臂 + 写回臂(合并一具:同一 daemon 上先外捕后写回,少起一 daemon
/// 与一 X 连接)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_copy_captures_and_own_write_echoes() {
    if !gate_ready() {
        return;
    }
    let dir = tempfile::tempdir().expect("临时 home");
    let daemon = mtdss_daemon::Daemon::start(dir.path(), opts(dir.path()))
        .await
        .expect("daemon 启动");
    // 恰一次领取命令接收端并起 clipx11 线程(生产门 tray:false 不触碰;
    // 本缝显式起,xvfb 环境驱动的真事件流)
    assert!(daemon.clipx11_start_for_test(), "接收端应恰一次领取");
    // 线程连接 + XFixes 订阅是异步面(数百 ms 内):settle 后再驱动外部
    // 复制,免「订阅前属主已换手」的启动竞速;下方循环另有再挂兜底。
    tokio::time::sleep(Duration::from_millis(500)).await;

    let (conn, screen) = x11rb::connect(None).expect("第二连接(X 服务器)");
    let atom = |name: &[u8]| -> u32 {
        conn.intern_atom(false, name)
            .expect("发内省")
            .reply()
            .expect("内省应答")
            .atom
    };
    let clipboard = atom(b"CLIPBOARD");
    let utf8 = atom(b"UTF8_STRING");
    let targets = atom(b"TARGETS");

    // ---------- 捕获臂:外部应用模拟复制 ----------
    let fake_app = conn.generate_id().expect("分配窗口 id");
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        fake_app,
        conn.setup().roots[screen].root,
        -1,
        -1,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )
    .expect("发建窗")
    .check()
    .expect("建窗应答");
    let text = b"xvfb-e2e-\xe6\x8d\x95\xe8\x8e\xb7\xe6\x96\x87-8271"; // 捕获文-8271
    conn.change_property8(PropMode::REPLACE, fake_app, utf8, utf8, text)
        .expect("发 UTF8_STRING 属性")
        .check()
        .expect("UTF8_STRING 属性应答");
    conn.set_selection_owner(fake_app, clipboard, x11rb::CURRENT_TIME)
        .expect("发 set_selection_owner")
        .check()
        .expect("set_selection_owner 应答");
    conn.flush().expect("冲刷 X 请求");

    // 轮询 store 直至见条目(XFixes 感知 → TARGETS → 数据;每轮先驱动
    // 「其他应用」的属主应答面,X11 属主协议两相才闭合;≤10s。中途(~3s
    // 处)重挂一次属主——订阅竞速兜底:重挂必产生新 XFixes 事件)
    let mut seen = false;
    for i in 0..100 {
        serve_as_owner(&conn, fake_app, targets, utf8, text)
            .expect("扮属主应答面");
        if store_has_text(&daemon, "xvfb-e2e-捕获文-8271") {
            seen = true;
            break;
        }
        if i == 30 {
            conn.set_selection_owner(fake_app, clipboard, x11rb::CURRENT_TIME)
                .expect("发再挂属主")
                .check()
                .expect("再挂属主应答");
            conn.flush().expect("冲刷再挂");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        seen,
        "外部复制须捕获入板(10s 窗): {:#?}",
        daemon.clipboard_entries_snapshot()
    );

    // ---------- 写回臂:daemon SetText → 回声 + paste 面 ----------
    let wb = "xvfb-e2e-回声文-9999";
    daemon.clipboard_write_text_for_test(wb);

    // paste 面:等属主换手(≤10s)后,其他应用 ConvertSelection 读回 =
    // 写回文字(我们成属主并应答 SelectionRequest 的直接证据)
    let mut pasted: Option<Vec<u8>> = None;
    for _ in 0..100 {
        match request_selection_text(&conn, clipboard, utf8, fake_app) {
            Ok(bytes) => {
                pasted = Some(bytes);
                break;
            }
            Err(err) => {
                eprintln!("paste 探测未成(重试): {err}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    let pasted = pasted.expect("10s 内应能自属主读回写回文字(paste 面)");
    assert_eq!(String::from_utf8_lossy(&pasted), wb, "读回文字 = 写回文字");

    // 回声面:写回后自家不再捕获(store 无写回文字条目;给 2s 收敛窗
    // ——回声若漏,XFixes 捕获早已入板)
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert!(
        !store_has_text(&daemon, wb),
        "写回不得被自家捕获成新条目(回声面): {:#?}",
        daemon.clipboard_entries_snapshot()
    );

    // ---------- 手动导入臂(V4-3 T9 capture_now) ----------
    // 属主仍是 daemon(写回臂未翻动):clip_capture_now_for_test(活动
    // 层一次性同步读,X11 臂)应导入成功且入板(同文 id 折叠幂等;写回
    // 臂的回声面保证此前无该条目,本臂是唯一入库面)。
    let imported = daemon
        .clip_capture_now_for_test()
        .expect("属主在场的文字板应可导入");
    assert!(!imported.is_empty(), "导入应返回条目 id");
    assert!(
        store_has_text(&daemon, wb),
        "手动导入入板: {:#?}",
        daemon.clipboard_entries_snapshot()
    );

    daemon.shutdown().await.expect("daemon 收口");
}
