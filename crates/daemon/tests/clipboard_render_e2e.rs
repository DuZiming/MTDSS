//! 粘贴传输窗口链端到端(V4-2 T10;R3 粘贴传输窗口模型重写):进程内双
//! daemon(spawn_test_server 同 clipboard_sync_e2e 模板),A 持真件,B 经
//! `clipboard.note_copy` 显式记条挂壳后走**窗口驱动下载 RPC 面**(R3:
//! 渲染面零下载零落盘——真件下载归传输窗口的
//! `clipboard.transfer_start`,经既有 download 作业直落目标目录)。钉面:
//! - ①note_copy 建条:远端源条目 origin_device = A(路径坐标系设备,
//!   spec §1#10 不可变);非图片路径零缩略图请求(remote_thumbs 的 T8
//!   评审携带过滤由此钉面);
//! - ②渲染决策拒绝:直驱决策/装配核心(`Daemon::clipboard_render_execute`
//!   doc(hidden) 缝——与 clipwin 泵臂同体)对远端条目恒 Err「窗口接管」;
//!   **clip-cache 目录零创建、transfer.list 零 clip-cache 落点下载卡**——
//!   渲染面零下载零落盘的行为证明(R3 退役面);
//! - ③claim:窗口清单面——files[{name,size}]/total_size/origin_device/
//!   origin_name(设备目录缺席 → id 回退);文字条目/未知 id 业务错;
//! - ④窗口驱动下载:transfer_start {target_dir} → 既有 download 作业 →
//!   transfer.wait 终态 done → 目标目录文件名字节相等(直落目标目录);
//!   ack 臂 `{ok:true}` 冒烟(泵臂缺席时无观察面,恒 ok);
//! - ⑤源离线:幽灵设备条目 → transfer_start 建卡 → wait failed 携
//!   「设备离线」(错误面归窗口轮询的作业状态,渲染面不参与);
//! - ⑥本机源 note_copy:device == 自己 → build_files_entry 本机臂(存在
//!   性过滤+本机缩略图),渲染 Local 臂返回原路径(零下载);
//! - ⑦HDROP 字节装配/解析往返:归 render.rs 内联测试(crate 内缝,
//!   clipwin::parse_hdrop_wide 为 pub(crate) 不出 lib,集成测试侧无消
//!   费面;本文件不重复该面,见该测试注)。
//!
//! 计时纪律:整测 240s 有界包装,不紧贴睡眠。

use mtdss_core::identity::DeviceIdentity;
use mtdss_daemon::{Daemon, DaemonOpts};
use mtdss_ipc::IpcClient;
use serde_json::{json, Value};
use signaling::AppState;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 常规调用超时(登录装配面/作业终态轮询)。
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// 同文件用例并发闸(clipboard_sync_e2e 同款:削峰防打洞预算被并行饿穿)。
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

/// 临时 home + 显式 recv_dir 的启动选项(不碰真实 mtdss_home;tray 恒
/// false——e2e 不长消息窗,渲染决策/装配经直驱缝覆盖)。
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

/// 限时 IPC 调用。
async fn call(client: &IpcClient, method: &str, params: Value) -> Value {
    match tokio::time::timeout(CALL_TIMEOUT, client.call(method, params)).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => panic!("call {method} 失败: {e:?}"),
        Err(_) => panic!("call {method} 超时({CALL_TIMEOUT:?})"),
    }
}

/// 限时 IPC 调用(容错面):业务错误原样返回(错误文案断言用)。
async fn call_any(
    client: &IpcClient,
    method: &str,
    params: Value,
) -> Result<Value, mtdss_ipc::RpcError> {
    tokio::time::timeout(CALL_TIMEOUT, client.call(method, params))
        .await
        .expect("call_any 超时")
}

/// 本机时钟(Unix 毫秒;注入时标用现实值,防 TTL/轮换误触——store 每次
/// upsert 都过 90 天 TTL 轮换,旧时标注入即刻退役,api e2e 同款纪律)。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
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

/// 进程内双 daemon 测试台(clipboard_sync_e2e::Pair 同构;B 侧另持一条
/// IPC 连接供用例调用面)。
struct Pair {
    _home_a: tempfile::TempDir,
    _home_b: tempfile::TempDir,
    _state: Arc<AppState>,
    daemon_a: Daemon,
    daemon_b: Daemon,
    ipc_b: IpcClient,
    dev_a: String,
    dev_b: String,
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
        let (addr, state) = signaling::spawn_test_server().await;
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
        assert_ne!(dev_a, dev_b, "双侧必须是不同设备");
        wait_peer_online(&ca, &dev_b, true, 30).await;
        wait_peer_online(&cb, &dev_a, true, 30).await;
        Self {
            _home_a: home_a,
            _home_b: home_b,
            _state: state,
            daemon_a,
            daemon_b,
            ipc_b: cb,
            dev_a,
            dev_b,
        }
    }

    /// B 的 home(clip-cache 零创建断言面)。
    fn home_b(&self) -> PathBuf {
        self._home_b.path().to_path_buf()
    }

    /// B 侧 store 里找 originDevice 匹配的文件条目(测试缝快照投影;
    /// camelCase 键面,见 lib.rs clipboard_entries_snapshot 注)。
    fn find_entry(&self, origin: &str) -> Value {
        self.daemon_b
            .clipboard_entries_snapshot()
            .into_iter()
            .find(|e| e["isFiles"] == json!(true) && e["originDevice"] == json!(origin))
            .unwrap_or_else(|| panic!("B store 无 origin={origin} 的文件条目"))
    }

    /// B 侧 transfer.list 上「dst 落 clip-cache 的 download 卡」计数(②
    /// 的零下载断言面:R3 后渲染面恒零,全链计数不动)。
    async fn clip_cache_download_jobs(&self) -> usize {
        let list = call(&self.ipc_b, "transfer.list", json!({})).await;
        list["jobs"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter(|j| {
                        j["kind"] == json!("download")
                            && j["dst"]
                                .as_str()
                                .map(|d| d.contains("clip-cache"))
                                .unwrap_or(false)
                    })
                    .count()
            })
            .unwrap_or_else(|| panic!("transfer.list 缺 jobs: {list}"))
    }

    async fn shutdown(self) {
        let _ = self.daemon_b.shutdown().await;
        let _ = self.daemon_a.shutdown().await;
    }
}

/// ①~⑥(同一对端顺序演进;⑦见 render.rs 内联测试)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn transfer_window_chain_note_copy_claim_start_offline_local() {
    let _gate = case_gate().await;
    tokio::time::timeout(Duration::from_secs(240), async {
        let p = Pair::new("v4p2-render@example.com").await;

        // A 放真件(源坐标 = A 的临时盘;非图片扩展名——remote_thumbs 的
        // 扩展名过滤使缩略图请求零发,①的 thumbs 断言由此钉面)。
        let src = tempfile::tempdir().unwrap();
        let f1 = src.path().join("报告 最终.txt");
        let f2 = src.path().join("数据.bin");
        std::fs::write(&f1, b"alpha-content-v4p2").unwrap();
        std::fs::write(&f2, [0x5Au8, 0x6B, 0x7C, 0x11, 0x22, 0x33]).unwrap();

        // ①note_copy 建条:B 记一条 origin=A 的远端条目(SetDeferred 壳
        // 命令在通道缓冲——e2e 无 clipwin,无害空转)。
        let r = call(
            &p.ipc_b,
            "clipboard.note_copy",
            json!({
                "device": p.dev_a,
                "paths": [f1.to_string_lossy(), f2.to_string_lossy()],
            }),
        )
        .await;
        assert_eq!(r["ok"], json!(true), "note_copy 应 ok: {r}");
        let e = p.find_entry(&p.dev_a);
        let id = e["id"].as_str().unwrap().to_string();
        assert_eq!(e["originDevice"], json!(p.dev_a), "origin=坐标设备");
        let names: Vec<&str> = e["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["报告 最终.txt", "数据.bin"], "排序规范化(path 码点序)");
        assert!(
            e["thumbs"].as_array().unwrap().is_empty(),
            "非图片零缩略图(T8 携带过滤): {e}"
        );

        // ②渲染决策拒绝(直驱缝,泵臂同体):远端条目恒 Err「窗口接管」;
        // clip-cache 零创建 + 零 clip-cache 下载卡(渲染面零下载零落盘)。
        let err = p
            .daemon_b
            .clipboard_render_execute(&id)
            .await
            .expect_err("远端条目渲染必须拒绝(窗口接管)");
        assert!(err.contains("窗口"), "拒绝文案点名窗口接管: {err}");
        assert!(
            !p.home_b().join("clip-cache").exists(),
            "clip-cache 零创建(渲染面零落盘)"
        );
        assert_eq!(p.clip_cache_download_jobs().await, 0, "渲染零下载作业");

        // ③claim:窗口清单面——files/total/origin 三面;文字条目业务错;
        // ack 臂冒烟(恒 ok)。
        let claim = call(
            &p.ipc_b,
            "clipboard.transfer_claim",
            json!({ "entry_id": id }),
        )
        .await;
        let claim_files: Vec<serde_json::Value> = claim["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| json!({ "name": f["name"], "size": f["size"], "is_dir": f["is_dir"] }))
            .collect();
        assert_eq!(
            claim_files,
            vec![
                json!({ "name": "报告 最终.txt", "size": 0, "is_dir": false }),
                json!({ "name": "数据.bin", "size": 0, "is_dir": false }),
            ],
            "远端源 meta 不可得 = size 恒 0(note_copy 远端臂口径;R4n 投影含 path/is_dir): {claim}"
        );
        let claim_paths: Vec<String> = claim["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            claim_paths,
            vec![
                f1.to_string_lossy().to_string(),
                f2.to_string_lossy().to_string(),
            ],
            "path = 源坐标透传(码点序)"
        );
        assert_eq!(claim["origin_device"], json!(p.dev_a));
        assert_eq!(
            claim["origin_name"],
            json!("A"),
            "origin_name = 设备目录显示名(Pair::new 注册名「A」;目录缺席时回退 id——离线稳态臂另钉)"
        );
        assert_eq!(claim["thumbs_n"], json!(0));
        let text_id = p.daemon_b.clipboard_upsert_text("契约文字", now_ms(), &p.dev_b);
        let err = call_any(
            &p.ipc_b,
            "clipboard.transfer_claim",
            json!({ "entry_id": text_id }),
        )
        .await
        .expect_err("文字条目 claim 必业务错");
        assert!(
            err.message.contains("不是文件类型"),
            "错误文案点名非文件条目: {}",
            err.message
        );
        let ack = call(
            &p.ipc_b,
            "clipboard.transfer_window_ack",
            json!({ "entry_id": id }),
        )
        .await;
        assert_eq!(ack, json!({ "ok": true }), "ack 臂恒 ok(泵臂缺席=无观察面)");

        // ④窗口驱动下载:transfer_start 直落目标目录(既有 download 作业
        // 链)→ wait 终态 done → 文件名字节相等;clip-cache 仍零创建。
        let dest = tempfile::tempdir().unwrap();
        let start = call(
            &p.ipc_b,
            "clipboard.transfer_start",
            json!({
                "entry_id": id,
                "target_dir": dest.path().to_string_lossy(),
            }),
        )
        .await;
        assert!(
            start.get("job_id").is_some(),
            "transfer_start 应建作业: {start}"
        );
        let job_id = start["job_id"].as_str().unwrap().to_string();
        let done = call(&p.ipc_b, "transfer.wait", json!({ "id": job_id })).await;
        assert_eq!(done["state"], json!("done"), "作业须终态 done: {done}");
        assert_eq!(done["files_done"], json!(2), "两文件全到: {done}");
        let want = [
            ("数据.bin", vec![0x5Au8, 0x6B, 0x7C, 0x11, 0x22, 0x33]),
            ("报告 最终.txt", b"alpha-content-v4p2".to_vec()),
        ];
        for (name, content) in &want {
            let landed = dest.path().join(name);
            assert_eq!(
                std::fs::read(&landed).unwrap_or_else(|err| panic!("读 {landed:?}: {err}")),
                *content,
                "{name} 直落目标目录,字节相等"
            );
        }
        assert!(
            !p.home_b().join("clip-cache").exists(),
            "下载直落目标目录,clip-cache 仍零创建"
        );
        assert_eq!(p.clip_cache_download_jobs().await, 0, "零 clip-cache 落点作业");

        // ⑤源离线:幽灵设备条目 → transfer_start 建卡 → wait failed 携
        // 「设备离线」(错误面归窗口轮询的作业状态)。
        let ghost = format!("{0}-ghost", p.dev_a);
        call(
            &p.ipc_b,
            "clipboard.note_copy",
            json!({ "device": ghost, "paths": ["/远端/不存在.txt"] }),
        )
        .await;
        let ghost_id = p.find_entry(&ghost)["id"].as_str().unwrap().to_string();
        let ghost_dest = tempfile::tempdir().unwrap();
        let start = call(
            &p.ipc_b,
            "clipboard.transfer_start",
            json!({
                "entry_id": ghost_id,
                "target_dir": ghost_dest.path().to_string_lossy(),
            }),
        )
        .await;
        let ghost_job = start["job_id"].as_str().unwrap().to_string();
        let failed = call(&p.ipc_b, "transfer.wait", json!({ "id": ghost_job })).await;
        assert_eq!(failed["state"], json!("failed"), "幽灵源作业须 failed: {failed}");
        let err_text = failed["error"].as_str().unwrap_or_default();
        assert!(err_text.contains("设备离线"), "离线错误文案: {failed}");

        // ⑥本机源 note_copy:B 记自己盘上的真件 → Local 臂渲染(零下载,
        // 返回原路径);缺席路径被存在性过滤剔除。
        let local_dir = tempfile::tempdir().unwrap();
        let local1 = local_dir.path().join("本机文件.txt");
        std::fs::write(&local1, b"local-bytes").unwrap();
        let ghost_path = local_dir.path().join("缺席.txt");
        call(
            &p.ipc_b,
            "clipboard.note_copy",
            json!({
                "device": p.dev_b,
                "paths": [local1.to_string_lossy(), ghost_path.to_string_lossy()],
            }),
        )
        .await;
        let local_entry = p.find_entry(&p.dev_b);
        let local_id = local_entry["id"].as_str().unwrap().to_string();
        assert_eq!(
            local_entry["files"].as_array().unwrap().len(),
            1,
            "缺席路径被本机臂剔除: {local_entry}"
        );
        let got_local = p
            .daemon_b
            .clipboard_render_execute(&local_id)
            .await
            .expect("本机源渲染应成功");
        assert_eq!(got_local, vec![local1.clone()], "Local 臂返回原路径(零下载)");

        p.shutdown().await;
    })
    .await
    .expect("render e2e exceeded 240s");
}
