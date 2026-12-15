#![cfg(not(any(target_os = "android", target_os = "ios")))]
//! daemon 更新 B 档 e2e(V4-3 T5,spec §8):unix check-only 三平台公共核
//! ——同一 manifest 拉取 + ed25519 验签 + 版本比对 + 状态 JSON;无下载/
//! 无安装/无标记。Windows 侧既有安装链(update_e2e.rs,`#![cfg(windows)]`)
//! 不在本文件——两文件合起来 = B 档全语义。
//!
//! 文件门(V4-3 T8 顺手修 ②):原 `#![cfg(unix)]` 收窄为
//! `not(any(android, ios))`——与 update 模块本体的编译门对齐(mobile
//! 剔除面);桌面三平台全编译,平台面(host 键/URL 段/下载页锚点)全部
//! host 自适应(PLATFORM/SEGMENT 按 cfg! 派生),仅场景④(check-only
//! apply 拒绝语义)保持 `#[cfg(not(windows))]`——Windows 安装链归
//! update_e2e.rs,本文件不重复覆盖。
//!
//! 全部场景经显式注入的 `UpdateConfig`(base_url = 本地 axum 测试服,
//! pubkey = 测试生成钥)驱动真 daemon,**零 env 依赖、零真实端点接触**
//! (沿 update_e2e.rs 同款手法)。测试服路由:`/manifest.json`(force
//! 检查)、`/{段}/{ver}/manifest.json`(钉扎;段 = host 派生,见 SEGMENT)。
//!
//! 场景矩阵(brief Step 1 三分支 + URL 段接线 + apply 拒绝):
//! ① 指新版本 → force check 返回 available(latest/download_page 锚点
//!    /平台资产 url 逐项核对);
//! ② 404 → 无更新常态落 idle(「已是最新」分支;**不是 failed**——
//!    spec §8 托盘三分支「无更新」与 Windows 既有钉扎语义 404=idle 同源,
//!    brief 概述「404→失败态」按 spec 与实现语义落 idle,见任务报告);
//! ③ 篡改签名(换钥签)→ check Err、state=failed、latest 保持 null
//!    (不误报成有新版)、零下载残留;
//! ④ apply 一律 Err(词面含「请到下载页手动更新」;check-only 无安装面;
//!    unix 桌面臂,Windows 不编译——见文件门注);
//! ⑤ URL 段接线:非 force(定时自动检查)拉 `/{段}/{current}/
//!    manifest.json`(启动即首查的路由命中计数钉死段名)。

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use ed25519_dalek::SigningKey;
use mtdss_core::update::{asset_sha256_hex, sign_manifest, PlatformAsset, UpdateManifest};
use mtdss_daemon::update::{platform_key, UpdateConfig};
use mtdss_daemon::{Daemon, DaemonOpts};
use mtdss_ipc::{IpcClient, RpcError};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 常规 RPC 调用上界(IpcClient::call 无内建超时)。
const CALL: Duration = Duration::from_secs(15);

/// 清单平台键(host 派生,T8 ② 门拓宽的自适应面:daemon 以 platform_key
/// 查资产,测试服清单须携同键——直读同一函数保证逐字一致)。
fn platform() -> &'static str {
    platform_key()
}

/// URL 段(host 派生;与 update.rs url_segment 的 cfg! 分支同源同值——
/// 该函数私有,此处按编译目标复刻,platform_pair 矩阵单测钉死一致性)。
const SEGMENT: &str = if cfg!(windows) {
    "win"
} else if cfg!(target_os = "macos") {
    "macos"
} else {
    "linux"
};

// ---------- 测试更新服务器(全内存,无文件系统) ----------

#[derive(Default)]
struct ServerState {
    /// force 检查(`{base}/manifest.json`)的清单;None → 404。
    force: Mutex<Option<Value>>,
    /// 钉扎(`{base}/{seg}/{ver}/manifest.json`)的清单表。
    pinned: Mutex<HashMap<String, Value>>,
    /// 钉扎路由命中计数(场景⑤断言段名接线)。
    pinned_hits: Mutex<HashMap<String, usize>>,
}

async fn spawn_update_server() -> (Arc<ServerState>, SocketAddr) {
    let st = Arc::new(ServerState::default());
    let app = Router::new()
        .route("/manifest.json", get(serve_force))
        .route(&format!("/{SEGMENT}/{{ver}}/manifest.json"), get(serve_pinned))
        .with_state(st.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (st, addr)
}

async fn serve_force(State(st): State<Arc<ServerState>>) -> Response {
    match st.force.lock().unwrap().clone() {
        Some(m) => Json(m).into_response(),
        None => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

async fn serve_pinned(State(st): State<Arc<ServerState>>, Path(ver): Path<String>) -> Response {
    *st.pinned_hits.lock().unwrap().entry(ver.clone()).or_insert(0) += 1;
    match st.pinned.lock().unwrap().get(&ver).cloned() {
        Some(m) => Json(m).into_response(),
        None => axum::http::StatusCode::NOT_FOUND.into_response(),
    }
}

// ---------- 装配助手 ----------

/// 签好名的清单 JSON(platform = host 键;无下载面,资产字节仅作占位,
/// URL 不会被触达)。
fn signed_manifest(sk: &SigningKey, ver: &str, addr: SocketAddr) -> Value {
    let bytes = b"placeholder asset bytes (never downloaded on check-only)";
    let mut platforms = std::collections::BTreeMap::new();
    platforms.insert(
        platform().to_string(),
        PlatformAsset {
            url: format!("http://{addr}/asset/{ver}"),
            sha256: asset_sha256_hex(bytes),
            size: bytes.len() as u64,
        },
    );
    let mut m = UpdateManifest {
        version: ver.to_string(),
        notes: format!("{ver} 测试更新(B 档)"),
        pubdate: "2026-12-15T00:00:00Z".to_string(),
        platforms,
        signature: String::new(),
    };
    sign_manifest(&mut m, sk);
    serde_json::to_value(&m).unwrap()
}

struct Rig {
    _home: tempfile::TempDir,
    daemon: Daemon,
    client: IpcClient,
}

/// 注入 UpdateConfig 启动真 daemon(零 env;unix 无安装面,spawner 不注
/// ——apply 臂根本不存在安装路径)。**默认开档(定时自动检查)**:后台
/// tick 启动即首查,场景⑤消费(段名接线)。
async fn rig_with(cfg: UpdateConfig) -> Rig {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start_with_update(
        home.path(),
        DaemonOpts { recv_dir: home.path().join("inbox"), tray: false, authorized_roots: None, inbox_staging: None, inbox_publish: false, photo_serve: false, ctrl_tuning: None },
        cfg,
    )
    .await
    .unwrap();
    let client = IpcClient::connect(home.path()).await.unwrap();
    Rig { _home: home, daemon, client }
}

/// 预关「自动检查」的装配(settings.json 种子;D8 缺省开,此处显式关):
/// RPC 面场景(force check/apply)与后台定时臂解耦——startup tick 的钉
/// 扎 404 settle_idle 不得与测试刚落的 failed/available 竞速(否则 tick
/// 的 idle 会打翻测试态)。定时臂真身(段名接线 + idle 落定)由场景⑤
/// 在默认开档下专测。
async fn rig_without_auto_check(cfg: UpdateConfig) -> Rig {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join("settings.json"),
        r#"{"update_auto_check": false}"#,
    )
    .unwrap();
    let daemon = Daemon::start_with_update(
        home.path(),
        DaemonOpts { recv_dir: home.path().join("inbox"), tray: false, authorized_roots: None, inbox_staging: None, inbox_publish: false, photo_serve: false, ctrl_tuning: None },
        cfg,
    )
    .await
    .unwrap();
    let client = IpcClient::connect(home.path()).await.unwrap();
    Rig { _home: home, daemon, client }
}

fn cfg_for(addr: SocketAddr, pubkey: Option<ed25519_dalek::VerifyingKey>) -> UpdateConfig {
    UpdateConfig {
        base_url: format!("http://{addr}"),
        ca: None,
        pubkey,
        current: "1.0.0".to_string(),
        spawner: None,
    }
}

async fn call(client: &IpcClient, method: &str, params: Value) -> Result<Value, RpcError> {
    match tokio::time::timeout(CALL, client.call(method, params)).await {
        Ok(r) => r,
        Err(_) => panic!("RPC {method} 超时({CALL:?})"),
    }
}

async fn update_state(client: &IpcClient) -> Value {
    call(client, "update.state", json!({})).await.unwrap()
}

// ---------- 场景①:指新版本 — force check → available + 锚点 + url ----------

#[tokio::test(flavor = "multi_thread")]
async fn check_newer_version_returns_available_with_anchor_and_url() {
    let run = tokio::time::timeout(Duration::from_secs(60), async {
        let (srv, addr) = spawn_update_server().await;
        let sk = SigningKey::from_bytes(&[7; 32]);
        *srv.force.lock().unwrap() = Some(signed_manifest(&sk, "1.0.1", addr));
        let rig = rig_without_auto_check(cfg_for(addr, Some(sk.verifying_key()))).await;

        let r = call(&rig.client, "update.check", json!({})).await.unwrap();
        assert_eq!(r["state"], "available", "check 结果: {r}");
        assert_eq!(r["latest"], "1.0.1", "{r}");
        assert_eq!(r["current"], "1.0.0", "{r}");
        assert!(r["notes"].is_string(), "{r}");
        assert!(r["progress"].is_null(), "{r}");
        // 平台锚点(B 档 UI 单一消费面:daemon 推导,前端零嗅探)
        assert_eq!(
            r["download_page"],
            json!(format!("https://www.mtdss.top/dl/#{SEGMENT}")),
            "{r}"
        );
        // 平台资产 URL(available 清单缓存在场即有值;check-only 跳转/展示面)
        assert_eq!(
            r["url"],
            format!("http://{addr}/asset/1.0.1"),
            "{r}"
        );

        // update.state 同形(快照与事件单一形态;download_page 恒在)
        let st = update_state(&rig.client).await;
        assert_eq!(st["state"], "available", "{st}");
        assert_eq!(
            st["download_page"],
            json!(format!("https://www.mtdss.top/dl/#{SEGMENT}")),
            "{st}"
        );
        assert_eq!(st["url"], format!("http://{addr}/asset/1.0.1"), "{st}");

        rig.daemon.shutdown().await.unwrap();
    });
    run.await.expect("scenario 1 exceeded 60s");
}

// ---------- 场景②:404 — 无更新常态落 idle(「已是最新」分支) ----------

#[tokio::test(flavor = "multi_thread")]
async fn check_404_settles_up_to_date_not_failed() {
    let run = tokio::time::timeout(Duration::from_secs(60), async {
        let (_srv, addr) = spawn_update_server().await;
        let sk = SigningKey::from_bytes(&[7; 32]);
        // force 路由恒 404(清单表空;服务器在后台自持 Arc,持有句柄即可)
        let rig = rig_without_auto_check(cfg_for(addr, Some(sk.verifying_key()))).await;

        let r = call(&rig.client, "update.check", json!({})).await.unwrap();
        assert_eq!(r["state"], "idle", "404 = 无更新常态,必须落 idle: {r}");
        assert!(r["latest"].is_null(), "{r}");
        assert!(r["error"].is_null(), "无更新不是失败,error 必空: {r}");

        rig.daemon.shutdown().await.unwrap();
    });
    run.await.expect("scenario 2 exceeded 60s");
}

// ---------- 场景③:篡改签名 — check Err、failed、不误报有新版 ----------

#[tokio::test(flavor = "multi_thread")]
async fn tampered_signature_fails_check_without_false_positive() {
    let run = tokio::time::timeout(Duration::from_secs(60), async {
        let (srv, addr) = spawn_update_server().await;
        let sk = SigningKey::from_bytes(&[7; 32]);
        let wrong = SigningKey::from_bytes(&[9; 32]); // 换钥签 = 篡改
        *srv.force.lock().unwrap() = Some(signed_manifest(&wrong, "1.0.1", addr));
        let rig = rig_without_auto_check(cfg_for(addr, Some(sk.verifying_key()))).await;

        let err = call(&rig.client, "update.check", json!({})).await.unwrap_err();
        assert_eq!(err.code, 1, "验签失败是业务错: {err:?}");
        let st = update_state(&rig.client).await;
        assert_eq!(st["state"], "failed", "Err 必落 failed: {st}");
        assert!(
            st["error"].as_str().unwrap_or_default().contains("验签"),
            "error 须可辨: {st}"
        );
        // 不误报:failed 态 latest 必须 null(未验签清单不得呈现为新版)
        assert!(st["latest"].is_null(), "篡改清单不得误报有新版: {st}");
        // 零下载(check-only 无下载面;下载目录只在安装链创建):
        assert!(
            !rig._home.path().join("downloads").exists(),
            "check-only 不得有下载面"
        );

        rig.daemon.shutdown().await.unwrap();
    });
    run.await.expect("scenario 3 exceeded 60s");
}

// ---------- 场景④:apply 一律 Err — 词面含「请到下载页手动更新」 ----------
// (check-only 桌面臂语义;Windows 安装链归 update_e2e.rs,本场景在
// Windows 不编译——见文件头门注)

#[cfg(not(windows))]
#[tokio::test(flavor = "multi_thread")]
async fn apply_is_rejected_with_download_page_hint() {
    let run = tokio::time::timeout(Duration::from_secs(60), async {
        let (srv, addr) = spawn_update_server().await;
        let sk = SigningKey::from_bytes(&[7; 32]);
        *srv.force.lock().unwrap() = Some(signed_manifest(&sk, "1.0.1", addr));
        let rig = rig_without_auto_check(cfg_for(addr, Some(sk.verifying_key()))).await;

        // 先检得新版(available,缓存清单在场)再 apply:仍须拒绝——
        // check-only 平台无安装面,与是否检得无关。
        call(&rig.client, "update.check", json!({})).await.unwrap();
        let err = call(&rig.client, "update.apply", json!({})).await.unwrap_err();
        assert_eq!(err.code, 1, "check-only apply 拒绝是业务错: {err:?}");
        assert!(
            err.message.contains("请到下载页手动更新"),
            "文案须引导下载页: {}",
            err.message
        );
        // 显式版本同拒(钉扎面在 unix 不存在)
        let err = call(
            &rig.client,
            "update.apply",
            json!({ "version": "1.0.1" }),
        )
        .await
        .unwrap_err();
        assert!(
            err.message.contains("请到下载页手动更新"),
            "显式版本同文案: {}",
            err.message
        );
        // 拒绝不翻状态:available 保持(拒绝类不落 failed)
        let st = update_state(&rig.client).await;
        assert_eq!(st["state"], "available", "apply 拒绝不得打翻 available: {st}");

        rig.daemon.shutdown().await.unwrap();
    });
    run.await.expect("scenario 4 exceeded 60s");
}

// ---------- 场景⑤:URL 段接线 — 定时自动检查拉 /{段}/{current}/… ----------

#[tokio::test(flavor = "multi_thread")]
async fn auto_check_pulls_platform_segment_url() {
    let run = tokio::time::timeout(Duration::from_secs(60), async {
        let (srv, addr) = spawn_update_server().await;
        let sk = SigningKey::from_bytes(&[7; 32]);
        // 钉扎位(1.0.0 = 当前版)放等版清单:命中即判无更新落 idle;
        // force 面留 404(不干扰)。
        srv.pinned
            .lock()
            .unwrap()
            .insert("1.0.0".to_string(), signed_manifest(&sk, "1.0.0", addr));
        // 默认开档(update_auto_check=true = D8 缺省):定时臂真身在此消费
        let rig = rig_with(cfg_for(addr, Some(sk.verifying_key()))).await;

        // 启动即首查(tick 首拍):轮询钉扎路由命中——命中即证明非 force
        // 检查拼的是 /{SEGMENT}/{current}/manifest.json(段名接线钉死)。
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let hits = *srv.pinned_hits.lock().unwrap().get("1.0.0").unwrap_or(&0);
            if hits >= 1 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "定时检查必须命中 /{SEGMENT}/1.0.0/manifest.json(段名接线)"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let st = update_state(&rig.client).await;
        assert_eq!(st["state"], "idle", "等版清单 = 无更新: {st}");

        rig.daemon.shutdown().await.unwrap();
    });
    run.await.expect("scenario 5 exceeded 60s");
}
