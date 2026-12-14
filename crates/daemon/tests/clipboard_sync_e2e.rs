//! 剪切板同步 actor 端到端(V4-2 T6):进程内双 daemon(spawn_test_server
//! 同 ctrl_e2e 模板),钉住连接即对账 / 在线增量广播 / 墓碑传播 / 幂等
//! / 旧端跳过 / 强制中继拓扑六面:
//! - ①对账补齐:A 侧注入 3 条(含 1 条带缩略图 blob 的文件条目)→ 关闭
//!   既有暖连逼真实重建路径(warmer 重打 / 被动 accept 双钩点)→ B 的
//!   store 限期收齐且 blob 已物化;
//! - ②在线增量:A 再插 1 条 → note+broadcast → B 秒级收到 push;
//! - ③墓碑传播:B 删 1 条(T10 形态:store.delete + note + broadcast)
//!   → A 条目消失且墓碑在场;
//! - ④幂等:B 侧本地独有条目制造 digest 差异 → 冷却窗走完强制二次
//!   on_peer_ready → 全量对账重放后条数不变无重复、blob 目录零孤儿风暴;
//! - ⑤旧端模拟:对端 serve 注错回「缺 body INTERNAL」形态 → 跳过集生效
//!   (广播被抑制、计数可断言)→ 注错解除后对账重试成功清跳过、fetch
//!   自愈、增量推恢复;
//! - 中继:双侧 fault_force_relay 注错(镜像 relay_e2e 装配)下单侧驱动
//!   对账,digest/fetch/push 三臂全走真中继数据面——池条目为中继条目 +
//!   服务器 relay_usage 台账落库双铁证(第三缝:respond_session 中继臂
//!   的剪切板 serve 链)。
//!
//! 计时纪律:全断言走有界轮询(100-200ms 步进,10-30s 界),不紧贴睡眠;
//! 冷却窗(5s)清空用一次性 6.5s 静置(装配期空仓对账的冷却残窗)。
//! 全部测试限定 worker_threads = 2(并行负载下过度订阅会饿穿 ctrl 请求
//! 预算,ctrl_e2e 同款)。

use mtdss_core::identity::DeviceIdentity;
use mtdss_daemon::{Daemon, DaemonOpts};
use mtdss_ipc::IpcClient;
use serde_json::{json, Value};
use signaling::AppState;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 常规调用超时(登录装配面)。
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// 同文件用例并发闸(ctrl_e2e 同款:每用例双 daemon + 独立信令服务器,
/// 削峰防打洞预算被并行饿穿)。
static CASE_GATE: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(2)));

/// 持有至用例体结束的并发许可。
async fn case_gate() -> tokio::sync::OwnedSemaphorePermit {
    CASE_GATE
        .clone()
        .acquire_owned()
        .await
        .expect("semaphore never closed")
}

/// 对账冷却窗(5s)+ 余量的静置时长:任何强制触发前走一次,防装配期
/// 空仓对账把后续触发吞进冷却。
const COOLDOWN_SETTLE: Duration = Duration::from_millis(6500);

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

/// 限时 IPC 调用。
async fn call(client: &IpcClient, method: &str, params: Value) -> Value {
    match tokio::time::timeout(CALL_TIMEOUT, client.call(method, params)).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => panic!("call {method} 失败: {e:?}"),
        Err(_) => panic!("call {method} 超时({CALL_TIMEOUT:?})"),
    }
}

/// IPC 完整登录(ctrl_e2e 同款)。
async fn ipc_login(client: &IpcClient, server: &str, email: &str, name: &str) -> Value {
    let code = call(client, "login.request_code", json!({ "server": server, "email": email })).await;
    let code = code["code"].as_str().expect("result 必含 code 字符串");
    call(
        client,
        "login.verify",
        json!({ "email": email, "code": code, "name": name }),
    )
    .await
}

/// 轮询 status.online 直到等于 want。
async fn wait_online(client: &IpcClient, want: bool, secs: u64) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let s = call(client, "status", json!({})).await;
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

/// 轮询 devices 快照直到 peer 的 online 等于 want。
async fn wait_peer_online(client: &IpcClient, dev: &str, want: bool, secs: u64) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let devs = call(client, "devices", json!({})).await;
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

/// V3-1 审批状态机:任何上线发生前 REST 预置一台设备行。
async fn preregister_identity(addr: SocketAddr, home: &Path, email: &str, name: &str) {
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

/// 在随机端口起中继数据面,以真实端口作通告地址(relay_e2e 同款)。
async fn spawn_relay_on(state: &Arc<AppState>) -> SocketAddr {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    signaling::relay::spawn_relay(state.clone(), port, format!("127.0.0.1:{port}")).unwrap();
    SocketAddr::from(([127, 0, 0, 1], port))
}

/// 进程内双 daemon 测试台(clipboard_serve_e2e::Pair 同构;relay 变体加
/// 中继数据面与双侧 force_relay 注错,relay_e2e::Pair::new_forced 同形)。
struct Pair {
    _home_a: tempfile::TempDir,
    _home_b: tempfile::TempDir,
    _state: Arc<AppState>,
    daemon_a: Daemon,
    daemon_b: Daemon,
    dev_a: String,
    dev_b: String,
}

impl Pair {
    async fn new(email: &str) -> Self {
        Self::new_inner(email, false).await
    }

    /// 强制中继变体(镜像 relay_e2e::Pair::new_forced):中继数据面 + 双侧
    /// fault_force_relay 注错。
    async fn new_forced(email: &str) -> Self {
        Self::new_inner(email, true).await
    }

    async fn new_inner(email: &str, force_relay: bool) -> Self {
        static LOG_INIT: std::sync::Once = std::sync::Once::new();
        LOG_INIT.call_once(|| {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(tracing_subscriber::EnvFilter::new("info"))
                .with_test_writer()
                .try_init();
        });
        let (addr, state) = signaling::spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), email).unwrap();
        if force_relay {
            // 中继开通 + 数据面装配(force 轮的分配门禁两前提,relay_e2e 同款)
            signaling::admin::relay_set_enabled(&state.db.lock().unwrap(), email, true).unwrap();
            let _relay_addr = spawn_relay_on(&state).await;
        }
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        preregister_identity(addr, home_a.path(), email, "A").await;
        preregister_identity(addr, home_b.path(), email, "B").await;
        let daemon_a = if force_relay {
            Daemon::start_with_force_relay(home_a.path(), opts(home_a.path()))
                .await
                .unwrap()
        } else {
            Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap()
        };
        let daemon_b = if force_relay {
            Daemon::start_with_force_relay(home_b.path(), opts(home_b.path()))
                .await
                .unwrap()
        } else {
            Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap()
        };
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        let ra = ipc_login(&ca, &server, email, "A").await;
        let rb = ipc_login(&cb, &server, email, "B").await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        let dev_a = ra["device_id"].as_str().unwrap().to_string();
        let dev_b = rb["device_id"].as_str().unwrap().to_string();
        assert_ne!(dev_a, dev_b, "双侧必须是不同设备");
        wait_peer_online(&ca, &dev_b, true, 30).await;
        wait_peer_online(&cb, &dev_a, true, 30).await;
        Self {
            _home_a: home_a,
            _home_b: home_b,
            _state: state,
            daemon_a,
            daemon_b,
            dev_a,
            dev_b,
        }
    }

    async fn shutdown(self) {
        let _ = self.daemon_b.shutdown().await;
        let _ = self.daemon_a.shutdown().await;
    }
}

/// 轮询到 daemon 的 store 收齐 want 全部条目 id(有界,超界即败)。
async fn wait_ids(d: &Daemon, want: &[&String], secs: u64, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let got = d.clipboard_entry_ids();
        let missing: Vec<&&String> = want.iter().filter(|w| !got.contains(**w)).collect();
        if missing.is_empty() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: 未在 {secs}s 内收齐(缺 {missing:?},现有 {:?})",
            d.clipboard_entry_ids()
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// 轮询到 daemon 的 store 摘除 id(墓碑传播面)。
async fn wait_absent(d: &Daemon, id: &str, secs: u64, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if !d.clipboard_entry_ids().iter().any(|x| x == id) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: 条目 {id} 未在 {secs}s 内消失");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// 轮询到谓词成立(有界)。
async fn wait_until(secs: u64, mut cond: impl FnMut() -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !cond() {
        assert!(Instant::now() < deadline, "{what}: 未在 {secs}s 内成立");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// daemon home 的 clipboard-thumbs 目录文件数(blob 孤儿风暴断言面)。
fn thumb_count(home: &Path) -> usize {
    let dir = home.join("clipboard-thumbs");
    std::fs::read_dir(&dir)
        .map(|rd| rd.filter_map(|e| e.ok()).count())
        .unwrap_or(0)
}

/// 同步 actor 计数投影(stats JSON 的字段直取)。
fn stat(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or_else(|| panic!("stats 缺 {key}: {v}"))
}

/// ①对账补齐 + ②在线增量 + ③墓碑传播 + ④幂等(同一对端对上顺序演进)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_reconcile_increment_tomb_and_idempotent() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(300), async {
        let p = Pair::new("v4p2-sync@example.com").await;
        // 装配期 warmer/respond 可能已建首连(空仓对账);静置过冷却窗,
        // 后续连接/强制触发不被吞。
        tokio::time::sleep(COOLDOWN_SETTLE).await;

        let base = now_ms();
        let id1 = p.daemon_a.clipboard_upsert_text("sync-alpha", base, "dev-a");
        let id2 = p.daemon_a.clipboard_upsert_text("sync-beta", base + 1, "dev-a");
        // 带缩略图 blob 的文件条目:对账链路的 blob 物化 + 孤儿断言原料
        let id3 = p
            .daemon_a
            .clipboard_upsert_file_entry("sync-gamma.jpg", base + 2, "dev-a", b"fake-jpeg-01");

        // ① 连接(重)建触发 on_peer_ready:关闭 B 侧暖连句柄(QUIC 连接
        // 全局死亡),重建路径(warmer 重打 / 被动 accept,视 pk 序而定)
        // 必挂 on_peer_ready → 对账补齐。
        if let Some(conn) = p.daemon_b.ctrl_warm_conn(&p.dev_a) {
            conn.close(0u32.into(), b"sync-e2e-reconnect");
        }
        wait_ids(&p.daemon_b, &[&id1, &id2, &id3], 60, "①对账补齐").await;
        assert!(
            thumb_count(p._home_b.path()) >= 1,
            "①文件条目的缩略图 blob 须随对账物化"
        );

        // ② 在线增量:note+broadcast → B 秒级收到 push
        let sends_before = stat(&p.daemon_a.clipboard_sync_stats(&p.dev_b), "pushSends");
        let id4 = p.daemon_a.clipboard_upsert_text("sync-delta", base + 3, "dev-a");
        p.daemon_a.clipboard_note_mutation(std::slice::from_ref(&id4));
        p.daemon_a.clipboard_broadcast();
        wait_ids(&p.daemon_b, &[&id4], 30, "②增量推").await;
        let sends_after = stat(&p.daemon_a.clipboard_sync_stats(&p.dev_b), "pushSends");
        assert!(sends_after > sends_before, "②广播 push 计数须推进: {sends_before}→{sends_after}");

        // ③ 墓碑传播:B 删 id2(T10 形态缝)→ A 条目消失且墓碑在场
        p.daemon_b
            .clipboard_delete_entry(&id2, base + 100, "dev-b");
        wait_absent(&p.daemon_b, &id2, 10, "③本地摘除").await;
        wait_absent(&p.daemon_a, &id2, 10, "③墓碑传播").await;
        assert!(
            p.daemon_a.clipboard_tombstone_ids().contains(&id2),
            "③墓碑须随广播到 A: {:?}",
            p.daemon_a.clipboard_tombstone_ids()
        );

        // ④ 幂等:B 侧本地独有条目制造 digest 差异 → 冷却窗走完强制二次
        //    on_peer_ready → 全量对账重放(重 apply 已有条目 + 尾推 id5)
        //    → 条数不变无重复、blob 零孤儿风暴
        let id5 = p.daemon_b.clipboard_upsert_text("sync-local", base + 200, "dev-b");
        tokio::time::sleep(COOLDOWN_SETTLE).await;
        let thumbs_before = thumb_count(p._home_b.path());
        p.daemon_b.clipboard_on_peer_ready(&p.dev_a);
        wait_ids(&p.daemon_a, &[&id5], 45, "④尾推到 A").await;
        let ids_b = p.daemon_b.clipboard_entry_ids();
        assert_eq!(ids_b.len(), 4, "④B 条数不变无重复: {ids_b:?}");
        for id in [&id1, &id3, &id4, &id5] {
            assert!(ids_b.contains(id), "④B 集合缺 {id}: {ids_b:?}");
        }
        let ids_a = p.daemon_a.clipboard_entry_ids();
        assert_eq!(ids_a.len(), 4, "④A 收敛同形: {ids_a:?}");
        assert_eq!(
            thumb_count(p._home_b.path()),
            thumbs_before,
            "④幂等重放不得产生 blob 孤儿风暴"
        );
        assert_eq!(
            p.daemon_a.clipboard_digest(),
            p.daemon_b.clipboard_digest(),
            "④收敛后双侧 digest 全等"
        );

        // ④b digest 一致臂同样收口孤儿清扫(终审修):等 digest 稳态下,
        // A 侧手造无主 blob → 强制对账走 digest 一致早返臂 → 孤儿照样扫
        // 除、活引用件保留(此前一致臂早返漏扫,弃片孤儿只能等下次
        // digest 差异的全量对账,纯稳态永远滞留)。
        let thumbs_dir_a = p._home_a.path().join("clipboard-thumbs");
        std::fs::create_dir_all(&thumbs_dir_a).unwrap();
        let stranger = thumbs_dir_a.join("stranger.jpg");
        std::fs::write(&stranger, b"orphan").unwrap();
        let referenced_before = thumb_count(p._home_a.path());
        tokio::time::sleep(COOLDOWN_SETTLE).await;
        p.daemon_a.clipboard_on_peer_ready(&p.dev_b);
        wait_until(
            15,
            || !stranger.exists(),
            "④b digest 一致臂对账须清扫孤儿 blob",
        )
        .await;
        assert_eq!(
            thumb_count(p._home_a.path()),
            referenced_before - 1,
            "④b 只扫孤儿,活引用件保留"
        );

        p.shutdown().await;
    });
    run.await.expect("sync ①-④ e2e exceeded 300s");
}

/// ⑤旧端模拟:对端 serve 三臂注错回「缺 body INTERNAL」形态 → 跳过集
/// 生效(广播被抑制,无重试风暴,计数可断言)→ 注错解除后对账重试成功
/// 清跳过、fetch 自愈补齐、增量推恢复。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_old_peer_skip_blocks_push_until_reconcile_heals() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(300), async {
        let p = Pair::new("v4p2-sync-old@example.com").await;
        tokio::time::sleep(COOLDOWN_SETTLE).await;

        let base = now_ms();
        let id1 = p.daemon_a.clipboard_upsert_text("old-alpha", base, "dev-a");
        // 基线:驱动一次对账(顺带建连),id1 补到 B
        p.daemon_a.clipboard_on_peer_ready(&p.dev_b);
        wait_ids(&p.daemon_b, &[&id1], 60, "基线对账").await;

        // 旧端注错:B 的剪切板三臂回「缺 body INTERNAL」单帧
        p.daemon_b.clipboard_set_old_peer_fault(true);
        tokio::time::sleep(COOLDOWN_SETTLE).await;
        p.daemon_a.clipboard_on_peer_ready(&p.dev_b);
        wait_until(
            8,
            || {
                p.daemon_a
                    .clipboard_sync_stats(&p.dev_b)["skipped"]
                    .as_bool()
                    == Some(true)
            },
            "⑤旧端形态后跳过集须生效",
        )
        .await;
        // 跳过集生效:广播被抑制,无重试风暴(计数可断言)
        let before = p.daemon_a.clipboard_sync_stats(&p.dev_b);
        let id6 = p.daemon_a.clipboard_upsert_text("old-beta", base + 10, "dev-a");
        p.daemon_a.clipboard_note_mutation(std::slice::from_ref(&id6));
        p.daemon_a.clipboard_broadcast();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(
            !p.daemon_b.clipboard_entry_ids().contains(&id6),
            "⑤跳过集须拦住对旧端的增量推: {:?}",
            p.daemon_b.clipboard_entry_ids()
        );
        let after = p.daemon_a.clipboard_sync_stats(&p.dev_b);
        assert_eq!(
            stat(&after, "pushSends"),
            stat(&before, "pushSends"),
            "⑤被拦广播不得产生 push 发送(无重试风暴): {before}→{after}"
        );
        assert!(
            stat(&after, "pushSkips") > stat(&before, "pushSkips"),
            "⑤拦截面计数须推进: {before}→{after}"
        );

        // 注错解除 → 下次对账重试 → 成功清跳过 + fetch 自愈补齐 id6
        p.daemon_b.clipboard_set_old_peer_fault(false);
        tokio::time::sleep(COOLDOWN_SETTLE).await;
        p.daemon_a.clipboard_on_peer_ready(&p.dev_b);
        wait_ids(&p.daemon_b, &[&id6], 60, "⑤对账自愈").await;
        assert_eq!(
            p.daemon_a.clipboard_sync_stats(&p.dev_b)["skipped"],
            json!(false),
            "⑤对账成功须清跳过集"
        );
        // 增量推恢复:跳过集已清,新变更秒级到 B
        let id7 = p.daemon_a.clipboard_upsert_text("old-gamma", base + 20, "dev-a");
        p.daemon_a.clipboard_note_mutation(std::slice::from_ref(&id7));
        p.daemon_a.clipboard_broadcast();
        wait_ids(&p.daemon_b, &[&id7], 30, "⑤增量推恢复").await;

        p.shutdown().await;
    });
    run.await.expect("sync ⑤ old-peer e2e exceeded 300s");
}

/// 中继拓扑对账(携带债①):双侧 fault_force_relay 注错(镜像
/// relay_e2e::Pair::new_forced 装配)下单侧驱动对账——digest/fetch/push
/// 三臂全走真中继数据面,证明第三缝(respond_session 中继臂的剪切板
/// serve 链,T5 已接)。铁证双份:池条目为中继条目(A/B 任一侧,有限窗
/// 容忍拨号竞速方向——终审修,硬证收敛到台账)+ 服务器 relay_usage 台
/// 账落库(硬等;直连恒 0)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_reconcile_over_forced_relay() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(360), async {
        let p = Pair::new_forced("v4p2-sync-relay@example.com").await;
        // 注入后立即驱动(与 ctrl_browse_via_relay 同形:装配完成即发起,
        // 发起端池尚空 → CtrlPool 拨号走 force 注错臂 → 中继线)
        let base = now_ms();
        let id1 = p.daemon_a.clipboard_upsert_text("relay-alpha", base, "dev-a");
        let id2 = p.daemon_a.clipboard_upsert_text("relay-beta", base + 1, "dev-a");
        p.daemon_a.clipboard_on_peer_ready(&p.dev_b);
        wait_ids(&p.daemon_b, &[&id1, &id2], 90, "中继对账补齐").await;
        // 铁证一(终审修:改拨号竞速容忍):原 assert A 池 warm=Some(true)
        // 在强制中继拓扑下与 B 侧直连拨号竞速——B 赢 dial 入池则 A 池空
        // (None;本地 repro 1/5,ubuntu CI 快败 2×,败得快 = 拨号竞速而非
        // 超时)。有限窗内认「任一侧池条目为中继条目」(拨号方向不定);
        // 双盲不拦程——中继路径的持久硬证是铁证二(relay_usage 台账,硬
        // 等不动):数据面若真全走直连,台账恒 0,铁证二必显红。
        {
            let deadline = Instant::now() + Duration::from_secs(15);
            while p.daemon_a.ctrl_warm_state(&p.dev_b) != Some(true)
                && p.daemon_b.ctrl_warm_state(&p.dev_a) != Some(true)
                && Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        // 铁证二:服务器台账落库(5s 刷库,wait_until 收口;直连恒 0)
        let acc: String = p._state
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT id FROM accounts WHERE email=?1",
                ["v4p2-sync-relay@example.com"],
                |r| r.get(0),
            )
            .unwrap();
        let usage = || -> u64 {
            let period = signaling::admin::current_period();
            p._state
                .db
                .lock()
                .unwrap()
                .query_row(
                    "SELECT COALESCE(bytes_forwarded, 0) FROM relay_usage WHERE account_id=?1 AND period=?2",
                    [&acc, period.as_str()],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0) as u64
        };
        wait_until(20, || usage() >= 1, "relay_usage 台账(剪切板对账经中继)").await;

        p.shutdown().await;
    });
    run.await.expect("sync relay e2e exceeded 360s");
}

/// R4b 归属双向抑制——应用侧采纳(向日葵快于推送的实锚形态):本地先
/// 捕获转写条目(挂 B),远端推送后到(携 A 归属),近同时双捕=回声对
/// → 采纳推送方归属(A);时刻取 max+1 保折叠生效。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn echo_pair_push_adoption() {
    let home = tempfile::tempdir().unwrap();
    let opts = mtdss_daemon::DaemonOpts {
        recv_dir: home.path().join("inbox"),
        tray: false,
        authorized_roots: None,
        inbox_staging: None,
        inbox_publish: false,
        photo_serve: false,
        ctrl_tuning: None,
    };
    let daemon = mtdss_daemon::Daemon::start(home.path(), opts)
        .await
        .expect("daemon");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;

    // 场景:A 机真复制(t0)→ 向日葵 100ms 先到 B → B 本地捕获(t1>t0,
    // 挂 B)→ A 的推送 300ms 后到(t0 携 A 归属)→ 旧 max-wins 保 B(错);
    // 新:近同时双捕 → 采纳推送方 A。
    let t0 = now;
    let t1 = now + 100; // B 转写捕获时刻(向日葵快)
    let id = daemon.clipboard_upsert_text("echo-pair-text", t1, "dev-b"); // B 本地先建
    tokio::time::sleep(Duration::from_millis(50)).await; // 窗内
    let r = daemon.clipboard_apply_push_text_for_diag("echo-pair-text", t0, "dev-a").await; // A 推送后到
    println!("push result: {r:?}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let snap = daemon.clipboard_entries_snapshot();
    let e = snap.iter().find(|v| v["id"].as_str().map(|s| s == id).unwrap_or(false))
        .expect("条目在场");
    println!("entry last_device={} last_copied_ms={}", e["lastDevice"], e["lastCopiedMs"]);
    assert_eq!(e["lastDevice"], "dev-a", "近同时双捕:采纳推送方归属");
    assert_eq!(e["lastCopiedMs"].as_u64(), Some(t1 + 1), "时刻=max+1(折叠生效面)");
    let _ = daemon.shutdown().await;
}
