//! 剪切板 serve 三臂端到端(V4-2 T5):进程内双 daemon(spawn_test_server
//! 同 ctrl_e2e 模板),A 侧经 doc(hidden) 测试缝直插 store(clipboard.
//! import RPC 归 Task 7),B 侧对真 ctrl 连接发 digest(单帧对账)/
//! fetch(流式:DataBegin → DataChunk* → DataEnd,拼接字节 = [u32 LE
//! len][ClipboardBatch] 前缀帧序列,评审 Ruling 契约)/ push(单帧
//! applied),逐臂断言:
//! - digest:线上 count/fold/max_last_copied_ms 与注入侧本地 digest 全等;
//! - fetch:空仓 = 良构流收尾零批(begin+end,空段零帧纪律);注入后
//!   全条目按 `[u32 LE len][ClipboardBatch]` 前缀帧重组解码(容忍多批);
//!   tripwire:~700KiB 大条目(远超 256KiB 泵拆帧帽)经重组原样到达,
//!   3 条大条目两批打包 → 多批解码同证;
//! - push:1 条新条目 applied=1 且 A 的 store 可见;变更广播
//!   event.clipboard_changed(ids=applied 集);幂等重推 applied=0 无事件;
//!   墓碑臂 applied=1 且条目消失。
//!
//! 全部测试限定 worker_threads = 2(ctrl_e2e 同款:并行负载下过度订阅
//! 会饿穿 ctrl 请求预算)。

use mtdss_core::identity::DeviceIdentity;
use mtdss_core::transport::ctrl::{CtrlStreamOutcome, CtrlStreamResponse};
use mtdss_daemon::{Daemon, DaemonOpts};
use mtdss_ipc::{EventFrame, IpcClient, RpcError};
use mtdss_proto::ctrl::{
    ctrl_request, ctrl_response, ClipboardBatch, ClipboardDigest, ClipboardEntry,
    ClipboardFetch, ClipboardPush, ClipboardTombstone, CtrlRequest,
};
use prost::Message as _;
use serde_json::{json, Value};
use signaling::spawn_test_server;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 常规调用超时:含打洞(send_request 15s 上界 + 信号往返),给足余量
/// 防悬挂;超时即测试失败(暴露卡点)。
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// 同文件用例并发闸(ctrl_e2e 同款:每用例双 daemon + 独立信令服务器,
/// 削峰防打洞预算被并行饿穿)。
static CASE_GATE: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(2)));

/// 持有至用例体结束的并发许可(用例体开头取,async 块结束即还)。
async fn case_gate() -> tokio::sync::OwnedSemaphorePermit {
    CASE_GATE
        .clone()
        .acquire_owned()
        .await
        .expect("semaphore never closed")
}

/// 临时 home + 显式 recv_dir 的启动选项(不碰真实 mtdss_home)。
fn opts(home: &Path) -> DaemonOpts {
    DaemonOpts {
        recv_dir: home.join("inbox"),
        tray: false,
        authorized_roots: None,
        inbox_staging: None,
        inbox_publish: false,
        photo_serve: false,
        ctrl_tuning: None,
    }
}

/// 本机时钟(Unix 毫秒;注入时标用现实值,防 TTL/轮换误触)。
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// IPC 完整登录(ctrl_e2e 同款):login.request_code(dev 回显取码)→
/// login.verify。
async fn ipc_login(client: &IpcClient, server: &str, email: &str, name: &str) -> Value {
    let code = call(client, "login.request_code", json!({ "server": server, "email": email }))
        .await
        .expect("login.request_code 应成功");
    let code = code["code"].as_str().expect("result 必含 code 字符串");
    call(
        client,
        "login.verify",
        json!({ "email": email, "code": code, "name": name }),
    )
    .await
    .expect("login.verify 应成功")
}

/// 限时 IPC 调用;超时视为测试失败(暴露悬挂)。
async fn call_bounded(
    client: &IpcClient,
    method: &str,
    params: Value,
    t: Duration,
) -> Result<Value, RpcError> {
    match tokio::time::timeout(t, client.call(method, params)).await {
        Ok(r) => r,
        Err(_) => panic!("call {method} 超时({t:?})"),
    }
}

/// 常规限时调用。
async fn call(client: &IpcClient, method: &str, params: Value) -> Result<Value, RpcError> {
    call_bounded(client, method, params, CALL_TIMEOUT).await
}

/// 轮询 status.online 直到等于 want(在线循环异步起连,不能同步断言)。
async fn wait_online(client: &IpcClient, want: bool, secs: u64) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let s = call(client, "status", json!({})).await.unwrap();
        if s["online"].as_bool() == Some(want) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "status.online 未在 {secs}s 内到 {want}: {s}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 轮询 devices 快照直到 peer 的 online 等于 want(presence 增量维护缓存;
/// B 侧发起请求前的离线预检以 B 的快照为准)。
async fn wait_peer_online(client: &IpcClient, dev: &str, want: bool, secs: u64) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let devs = call(client, "devices", json!({})).await.unwrap();
        let hit = devs["devices"]
            .as_array()
            .map(|l| {
                l.iter()
                    .any(|d| d["device_id"].as_str() == Some(dev) && d["online"].as_bool() == Some(want))
            })
            .unwrap_or(false);
        if hit {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "devices 快照未在 {secs}s 内看到 {dev} online={want}: {devs}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// V3-1 审批状态机(ctrl_e2e 同款):任何上线发生前 REST 预置一台设备行
/// (预生成身份落 seed,daemon IPC 登录幂等收敛同一 device_id)。
async fn preregister_identity(addr: std::net::SocketAddr, home: &Path, email: &str, name: &str) {
    let id = DeviceIdentity::generate();
    id.save_seed(&home.join("identity.seed")).unwrap();
    let http = reqwest::Client::new();
    let c: Value = http
        .post(format!("http://{addr}/auth/request-code"))
        .json(&json!({ "email": email }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let v: Value = http
        .post(format!("http://{addr}/auth/verify"))
        .json(&json!({
            "email": email,
            "code": c["code"].as_str().unwrap(),
            "pubkey": hex::encode(id.public_key().as_bytes()),
            "name": name,
            "platform": "test"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["status"], "ok", "预置注册必须直入 ok: {v}");
}

/// 进程内双 daemon 测试台(ctrl_e2e::Pair 同构,裁掉调优/暖禁变体;IPC
/// 客户端只用于登录装配,不进结构体——断言面全走 doc(hidden) 直驱与真
/// ctrl 连接)。
struct Pair {
    _home_a: tempfile::TempDir,
    _home_b: tempfile::TempDir,
    _state: Arc<signaling::AppState>,
    daemon_a: Daemon,
    daemon_b: Daemon,
    dev_a: String,
}

impl Pair {
    async fn new(email: &str) -> Self {
        static LOG_INIT: std::sync::Once = std::sync::Once::new();
        LOG_INIT.call_once(|| {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(tracing_subscriber::EnvFilter::new("info"))
                .with_test_writer()
                .try_init();
        });
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), email).unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        preregister_identity(addr, home_a.path(), email, "A").await;
        preregister_identity(addr, home_b.path(), email, "B").await;
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        let ra = ipc_login(&ca, &server, email, "A").await;
        let rb = ipc_login(&cb, &server, email, "B").await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        let dev_a = ra["device_id"].as_str().unwrap().to_string();
        let dev_b = rb["device_id"].as_str().unwrap().to_string();
        // 双向快照都在线(A 的注入不请求,B 的发起端预检以 B 的快照为准)
        wait_peer_online(&ca, &dev_b, true, 30).await;
        wait_peer_online(&cb, &dev_a, true, 30).await;
        Self {
            _home_a: home_a,
            _home_b: home_b,
            _state: state,
            daemon_a,
            daemon_b,
            dev_a,
        }
    }

    async fn shutdown(self) {
        let _ = self.daemon_b.shutdown().await;
        let _ = self.daemon_a.shutdown().await;
    }
}

/// ctrl 请求速构(version 恒本端,体由调用方给)。
fn creq(body: ctrl_request::Body) -> CtrlRequest {
    CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(body),
    }
}

/// 流式重组收批(T5 评审 Ruling 契约):收齐全量 DataChunk 拼接字节至
/// DataEnd,再按 `[u32 LE len][ClipboardBatch]` 长度前缀切帧逐批解码
/// ——泵可按 STREAM_CHUNK_CAP 拆帧,拆帧不破批(拼接无损);帧残缺/
/// 批不可解码即显形。
async fn collect_batches(s: &mut CtrlStreamResponse) -> Vec<ClipboardBatch> {
    let mut bytes = Vec::new();
    while let Some(item) = s.next_chunk().await {
        match item {
            Ok(c) => bytes.extend_from_slice(&c),
            Err(e) => panic!("流中失败(用例未预期): {e:?}"),
        }
    }
    let mut out = Vec::new();
    let mut rest: &[u8] = &bytes;
    while !rest.is_empty() {
        assert!(rest.len() >= 4, "帧长前缀残缺(剩 {}B)", rest.len());
        let len =
            u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        rest = &rest[4..];
        assert!(rest.len() >= len, "帧体残缺: 需 {len}B 剩 {}B", rest.len());
        out.push(ClipboardBatch::decode(&rest[..len]).expect("按前缀切出的批必可解码"));
        rest = &rest[len..];
    }
    out
}

/// 单帧响应体投影(ok=true 的 ClipboardDigestResp / ClipboardPushResp;
/// 其余形态 panic 带现场)。
fn frame_body(resp: mtdss_proto::ctrl::CtrlResponse) -> ctrl_response::Body {
    assert!(resp.ok, "单帧响应必须 ok=true: {resp:?}");
    resp.body.expect("单帧响应必带 body")
}

/// 收事件广播:跳过无关方法帧,等目标方法第一帧(超时 None = 未达)。
async fn wait_event(
    rx: &mut tokio::sync::broadcast::Receiver<EventFrame>,
    method: &str,
    t: Duration,
) -> Option<Value> {
    let deadline = Instant::now() + t;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match tokio::time::timeout(remaining, rx.recv()).await {
            Err(_) => return None,
            Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => return None,
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
            Ok(Ok(frame)) if frame.method == method => return Some(frame.params),
            Ok(Ok(_)) => continue, // 无关帧(method.online 等)跳过
        }
    }
}

/// 主往返:空仓 fetch 良构流 → 注入 → digest 全等 → fetch 全条目 →
/// push applied/可见/事件 → 幂等重推无事件 → 墓碑臂删除。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clipboard_serve_digest_fetch_push_over_real_ctrl() {
    let _gate = case_gate().await;
    let p = Pair::new("v4p2-clip-serve@example.com").await;

    // ① 空仓 fetch:B 先拉 A 的空剪切板 → 良构流 begin+end 零批(空批
    // 编码 0 字节,泵的 chunks 拆帧不产生帧——空段零帧纪律,preview 缝
    // 同款;发起端见正常收尾即知空仓)
    {
        let outcome = tokio::time::timeout(
            CALL_TIMEOUT,
            p.daemon_b.clipboard_ctrl_stream(&p.dev_a, creq(ctrl_request::Body::ClipboardFetch(
                ClipboardFetch {},
            ))),
        )
        .await
        .expect("fetch 整体超时(悬挂面)")
        .expect("fetch 发起应成功");
        let mut s = match outcome {
            CtrlStreamOutcome::Stream(s) => s,
            CtrlStreamOutcome::Frame(r) => panic!("fetch 必须进流式面,得单帧: {r:?}"),
        };
        let batches = collect_batches(&mut s).await;
        assert!(batches.is_empty(), "空仓 = 零批(begin+end): {}", batches.len());
    }

    // ② A 侧注入 2 条(doc(hidden) 直驱 store;import RPC 归 Task 7)
    let base = now_ms();
    let id1 = p.daemon_a.clipboard_upsert_text("clip-alpha", base, "dev-a");
    let id2 = p.daemon_a.clipboard_upsert_text("clip-beta", base + 1, "dev-a");
    assert_ne!(id1, id2, "异文异 id");
    let local = p.daemon_a.clipboard_digest();
    assert_eq!(local.count, 2, "注入侧本地面: {local:?}");

    // ③ digest 过真连接:count/fold/max 与注入侧本地 digest 全等
    let resp = tokio::time::timeout(
        CALL_TIMEOUT,
        p.daemon_b.clipboard_ctrl(&p.dev_a, creq(ctrl_request::Body::ClipboardDigest(
            ClipboardDigest {},
        ))),
    )
    .await
    .expect("digest 整体超时(悬挂面)")
    .expect("digest 发起应成功");
    let got = match frame_body(resp) {
        ctrl_response::Body::ClipboardDigestResp(d) => d,
        other => panic!("digest 必须回 digest 帧得: {other:?}"),
    };
    assert_eq!(got, local, "线上 digest 与注入侧本地全等(count/fold/max)");

    // ④ fetch:批内两全条目(逐帧可解码,容忍多批)
    let outcome = tokio::time::timeout(
        CALL_TIMEOUT,
        p.daemon_b.clipboard_ctrl_stream(&p.dev_a, creq(ctrl_request::Body::ClipboardFetch(
            ClipboardFetch {},
        ))),
    )
    .await
    .expect("fetch 整体超时(悬挂面)")
    .expect("fetch 发起应成功");
    let mut s = match outcome {
        CtrlStreamOutcome::Stream(s) => s,
        CtrlStreamOutcome::Frame(r) => panic!("fetch 必须进流式面,得单帧: {r:?}"),
    };
    assert!(s.stream_id() > 0, "流式面必须有登记 id");
    let batches = collect_batches(&mut s).await;
    assert!(!batches.is_empty(), "至少一批");
    let mut ids: HashSet<String> = HashSet::new();
    for b in &batches {
        for e in &b.entries {
            ids.insert(e.id.clone());
            assert_eq!(e.text, if e.id == id1 { "clip-alpha" } else { "clip-beta" });
        }
        assert!(b.tombstones.is_empty(), "注入面无墓碑");
    }
    assert_eq!(ids, HashSet::from([id1.clone(), id2.clone()]), "fetch 全条目");

    // ⑤ 事件订阅(push 前挂;变更广播观察面)
    let mut ev_a = p.daemon_a.events.subscribe();

    // ⑥ push:B 推 1 条新条目 → applied=1,A 的 store 可见 + 事件广播
    let gamma = ClipboardEntry {
        id: "v4p2-t5-gamma".into(),
        is_files: false,
        text: "clip-gamma".into(),
        chars: 10,
        origin_device: "dev-b".into(),
        last_device: "dev-b".into(),
        last_copied_ms: base + 2,
        origin_ms: base + 2,
        ..Default::default()
    };
    let push_req = creq(ctrl_request::Body::ClipboardPush(ClipboardPush {
        entries: vec![gamma],
        tombstones: Vec::new(),
    }));
    let resp = tokio::time::timeout(
        CALL_TIMEOUT,
        p.daemon_b.clipboard_ctrl(&p.dev_a, push_req),
    )
    .await
    .expect("push 整体超时(悬挂面)")
    .expect("push 发起应成功");
    let applied = match frame_body(resp) {
        ctrl_response::Body::ClipboardPushResp(r) => r.applied,
        other => panic!("push 必须回 push 帧得: {other:?}"),
    };
    assert_eq!(applied, 1, "1 条新条目 applied=1");
    assert!(
        p.daemon_a.clipboard_entry_ids().contains(&"v4p2-t5-gamma".into()),
        "push 后 A 的 store 可见: {:?}",
        p.daemon_a.clipboard_entry_ids()
    );
    let ev = wait_event(&mut ev_a, "event.clipboard_changed", Duration::from_secs(5))
        .await
        .expect("变更事件必达");
    assert_eq!(ev["ids"], json!(["v4p2-t5-gamma"]), "事件 ids=applied 集: {ev}");

    // ⑦ 幂等重推(同条目同形态)→ applied=0 且无新事件(变更才广播)
    let dup = ClipboardEntry {
        id: "v4p2-t5-gamma".into(),
        is_files: false,
        text: "clip-gamma".into(),
        chars: 10,
        origin_device: "dev-b".into(),
        last_device: "dev-b".into(),
        last_copied_ms: base + 2,
        origin_ms: base + 2,
        ..Default::default()
    };
    let resp = tokio::time::timeout(
        CALL_TIMEOUT,
        p.daemon_b.clipboard_ctrl(&p.dev_a, creq(ctrl_request::Body::ClipboardPush(
            ClipboardPush { entries: vec![dup], tombstones: Vec::new() },
        ))),
    )
    .await
    .expect("重推整体超时(悬挂面)")
    .expect("重推发起应成功");
    let applied = match frame_body(resp) {
        ctrl_response::Body::ClipboardPushResp(r) => r.applied,
        other => panic!("重推必须回 push 帧得: {other:?}"),
    };
    assert_eq!(applied, 0, "同条目重推无变更 applied=0");
    assert!(
        wait_event(&mut ev_a, "event.clipboard_changed", Duration::from_millis(600)).await.is_none(),
        "无变更不得广播"
    );

    // ⑧ 墓碑臂:B 推墓碑删 gamma → applied=1,条目消失 + 事件广播
    let resp = tokio::time::timeout(
        CALL_TIMEOUT,
        p.daemon_b.clipboard_ctrl(&p.dev_a, creq(ctrl_request::Body::ClipboardPush(
            ClipboardPush {
                entries: Vec::new(),
                tombstones: vec![ClipboardTombstone {
                    id: "v4p2-t5-gamma".into(),
                    deleted_ms: base + 3,
                    deleted_by: "dev-b".into(),
                }],
            },
        ))),
    )
    .await
    .expect("墓碑 push 整体超时(悬挂面)")
    .expect("墓碑 push 发起应成功");
    let applied = match frame_body(resp) {
        ctrl_response::Body::ClipboardPushResp(r) => r.applied,
        other => panic!("墓碑 push 必须回 push 帧得: {other:?}"),
    };
    assert_eq!(applied, 1, "墓碑应用 = 变更");
    assert!(
        !p.daemon_a.clipboard_entry_ids().contains(&"v4p2-t5-gamma".into()),
        "墓碑后条目消失"
    );
    let ev = wait_event(&mut ev_a, "event.clipboard_changed", Duration::from_secs(5))
        .await
        .expect("墓碑变更事件必达");
    assert_eq!(ev["ids"], json!(["v4p2-t5-gamma"]), "墓碑事件 ids: {ev}");

    // ⑨ digest 收口:2 条( gamma 已删),fold 与本地一致(墓碑入 fold)
    let resp = tokio::time::timeout(
        CALL_TIMEOUT,
        p.daemon_b.clipboard_ctrl(&p.dev_a, creq(ctrl_request::Body::ClipboardDigest(
            ClipboardDigest {},
        ))),
    )
    .await
    .expect("收口 digest 超时")
    .expect("收口 digest 发起应成功");
    let got = match frame_body(resp) {
        ctrl_response::Body::ClipboardDigestResp(d) => d,
        other => panic!("digest 必须回 digest 帧得: {other:?}"),
    };
    assert_eq!(got, p.daemon_a.clipboard_digest(), "删后对账仍全等");

    // ⑩ 大条目 tripwire + 多批解码(T5 评审 Ruling 钉面):3 条 ~700KiB
    // 文字——单条远超 256KiB 泵拆帧帽(泵必拆帧,重组面必须无损还原),
    // 两条打包 ≤2MiB 目标、第三条落第二批(恰两批,多批解码同证);
    // 重组后逐批解码,大条目字节原样。
    let big = "a".repeat(700_000);
    let big2 = format!("{big}b");
    let big3 = format!("{big}c");
    let b1 = p.daemon_a.clipboard_upsert_text(&big, base + 10, "dev-a");
    let b2 = p.daemon_a.clipboard_upsert_text(&big2, base + 11, "dev-a");
    let b3 = p.daemon_a.clipboard_upsert_text(&big3, base + 12, "dev-a");
    let outcome = tokio::time::timeout(
        CALL_TIMEOUT,
        p.daemon_b.clipboard_ctrl_stream(&p.dev_a, creq(ctrl_request::Body::ClipboardFetch(
            ClipboardFetch {},
        ))),
    )
    .await
    .expect("大条目 fetch 整体超时(悬挂面)")
    .expect("大条目 fetch 发起应成功");
    let mut s = match outcome {
        CtrlStreamOutcome::Stream(s) => s,
        CtrlStreamOutcome::Frame(r) => panic!("大条目 fetch 必须进流式面: {r:?}"),
    };
    let batches = collect_batches(&mut s).await;
    assert!(
        batches.len() >= 2,
        "3×~700KiB 打包目标 2MiB 必 ≥2 批(多批解码面): {}",
        batches.len()
    );
    // 重组后全仓可见:3 条大条目字节原样(拆帧不破批),小条目随行不缺
    let mut got: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for b in &batches {
        for e in &b.entries {
            assert!(got.insert(e.id.clone(), e.text.clone()).is_none(), "条目不重复");
        }
    }
    assert_eq!(got.len(), 5, "全仓 5 条(2 小 + 3 大): {}", got.len());
    for (id, want) in [(&b1, &big), (&b2, &big2), (&b3, &big3)] {
        assert_eq!(
            got.get(id).map(String::as_str),
            Some(want.as_str()),
            "大条目字节原样(拆帧不破批): {id}"
        );
    }
    for id in [&id1, &id2] {
        assert!(got.contains_key(id), "小条目随行不缺: {id}");
    }

    p.shutdown().await;
}
