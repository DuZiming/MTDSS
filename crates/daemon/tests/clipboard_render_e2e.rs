//! 延迟渲染拉取链端到端(V4-2 T10):进程内双 daemon(spawn_test_server
//! 同 clipboard_sync_e2e 模板),A 持真件,B 经 `clipboard.note_copy` 显式
//! 记条挂壳后**直驱渲染执行核心**(`Daemon::clipboard_render_execute`
//! doc(hidden) 缝——与 clipwin 泵臂同体:block_on 驱动同一 render::
//! execute_pull;不经消息窗/Explorer,「决策与拉取核心窗口无关」的钉死
//! 形态由本文件成立)。钉面:
//! - ①note_copy 建条:远端源条目 origin_device = A(路径坐标系设备,
//!   spec §1#10 不可变);非图片路径零缩略图请求(remote_thumbs 的 T8
//!   评审携带过滤由此钉面);
//! - ②拉取落盘:clip-cache/<id>/ 下文件名字节相等(下载引擎 rel=文件名
//!   落盘形态);
//! - ③源离线:幽灵设备条目 → 执行 Err 携「设备离线」文案(ctrl 离线
//!   预检快错,不打洞不悬挂);
//! - ④幂等重贴:二次执行走缓存快路径——文件仍字节相等,且**零新下载
//!   作业**(transfer.list 的 clip-cache 下载卡计数不变,render::
//!   cache_hit 全量判定的行为面);
//! - ⑤本机源 note_copy:device == 自己 → build_files_entry 本机臂(存在
//!   性过滤+本机缩略图),渲染 Local 臂返回原路径(零下载);
//! - ⑥HDROP 字节装配/解析往返:归 render.rs 内联测试(crate 内缝,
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

/// 常规调用超时(登录装配面)。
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
/// false——e2e 不长消息窗,渲染体经直驱缝覆盖)。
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

    /// B 的 home(clip-cache 断言面)。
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

    /// B 侧 transfer.list 上「dst 落 clip-cache 的 download 卡」计数(④
    /// 的零新作业断言面)。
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

/// ①~⑤(同一对端顺序演进;⑥见 render.rs 内联测试)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn render_pull_chain_note_copy_execute_offline_idempotent() {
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

        // ②拉取落盘:直驱执行核心 → clip-cache/<id>/ 文件名字节相等。
        let dest = p.home_b().join("clip-cache").join(&id);
        let got = p
            .daemon_b
            .clipboard_render_execute(&id)
            .await
            .expect("首次拉取应成功");
        let want = [
            ("数据.bin", vec![0x5Au8, 0x6B, 0x7C, 0x11, 0x22, 0x33]),
            ("报告 最终.txt", b"alpha-content-v4p2".to_vec()),
        ];
        for (name, content) in &want {
            let landed = dest.join(name);
            assert!(got.contains(&landed), "返回路径表含 {name}: {got:?}");
            assert_eq!(
                std::fs::read(&landed).unwrap_or_else(|err| panic!("读 {landed:?}: {err}")),
                *content,
                "{name} 字节相等"
            );
        }
        let jobs_after_pull = p.clip_cache_download_jobs().await;
        assert!(
            jobs_after_pull >= 1,
            "拉取走 download 作业(任务卡可见): {jobs_after_pull}"
        );

        // ③源离线:幽灵设备(目录快照无此条)→ 快错 Err 携「设备离线」。
        let ghost = format!("{0}-ghost", p.dev_a);
        call(
            &p.ipc_b,
            "clipboard.note_copy",
            json!({ "device": ghost, "paths": ["/远端/不存在.txt"] }),
        )
        .await;
        let ghost_id = p.find_entry(&ghost)["id"].as_str().unwrap().to_string();
        let err = p
            .daemon_b
            .clipboard_render_execute(&ghost_id)
            .await
            .expect_err("幽灵源必须失败");
        assert!(err.contains("设备离线"), "离线快错文案: {err}");
        // ③的幽灵拉取也建过一张 clip-cache 落点的失败卡——④的零新作业
        // 断言以「此刻」为基线(失败卡同在计数面,比较前后不变即证)。
        let jobs_before_repull = p.clip_cache_download_jobs().await;

        // ④幂等重贴:二次执行走缓存快路径——文件仍字节相等,零新下载卡。
        let got2 = p
            .daemon_b
            .clipboard_render_execute(&id)
            .await
            .expect("重贴应成功(缓存快路径)");
        assert_eq!(got2, got, "快路径返回同一路径表");
        for (name, content) in &want {
            assert_eq!(
                std::fs::read(dest.join(name)).unwrap(),
                *content,
                "重贴后 {name} 字节仍相等"
            );
        }
        let jobs_after_repull = p.clip_cache_download_jobs().await;
        assert_eq!(
            jobs_after_repull, jobs_before_repull,
            "重贴零新下载作业(缓存快路径)"
        );

        // ⑤本机源 note_copy:B 记自己盘上的真件 → Local 臂渲染(零下载,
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
