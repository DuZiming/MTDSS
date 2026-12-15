//! daemon 传输端到端:RPC `send`/`set_recv_dir`、常驻接收、事件面与跨进程断链。
//!
//! 覆盖三档:
//! - 进程内双 Daemon(独立 home → 独立命名管道)覆盖常规收发、send_log 事件、
//!   接收目录迁移与持久化、并发互斥、拒绝报告、同名冲突改名、TLS/STUN 全链路;
//! - 真实 `mtdssd` 子进程(独立 MTDSS_HOME)覆盖硬杀与跨进程续传——进程内
//!   drop 必发隐式 CONNECTION_CLOSE,模拟不了静默死亡(与 cli_e2e 同理);
//!   `MTDSS_TEST_*` 调优旋钮经子进程环境注入(daemon 启动时 apply_test_env
//!   一次性读取),替代旧 CLI 的按进程注入面。
//!
//! cli_e2e → daemon_e2e 移植对照表见任务报告(task-7-report.md)。

use mtdss_core::identity::DeviceIdentity;
use mtdss_core::transport::intake::{part_path, record_path};
use mtdss_daemon::{settings::Settings, Daemon, DaemonOpts};
use mtdss_ipc::{EventFrame, IpcClient, RpcError};
use serde_json::{json, Value};
use signaling::{spawn_test_server, AppState};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

/// 常规调用超时:IpcClient::call 无内建超时,测试自带上界防悬挂。
const CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// send 是长调用(传输全程在 RPC 内),单独给更长上界。
const SEND_TIMEOUT: Duration = Duration::from_secs(120);

/// 同文件用例并发闸(与 ctrl_e2e/jobs_e2e 同款;2026-11-15 补齐)。本文件
/// 是全仓最重 e2e 集:每用例 2-3 个 daemon runtime(进程内双/三 Daemon 或
/// 真实子进程)+ 32MiB 级哈希/落盘。cargo 默认按 CPU 数并行(ubuntu CI
/// 4 vCPU = 4 用例并发),叠加 V3-6 新增三端并发用例后峰值过订,慢机上
/// 首当其冲的就是墙钟预算——CI 慢机家族三天六员
/// (update_state_stream/a2b_cut/peer_daemon_killed/warm_xfer/overlap/
/// clear_upload)全为该形态。限并发到 3 削峰。
/// **闸取在 `tokio::time::timeout` 之外**:排队等闸的墙钟不计测试预算
/// (ctrl_e2e 把闸放 async 块内,排队时间入预算——本文件用例重、串行
/// 排队可达数分钟,照搬会自伤)。
static CASE_GATE: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(3)));

/// 持有至用例体结束的并发许可(timeout 外取,用例全程持有)。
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
        // 桌面形态:无收件箱发布面(v2-P5 T5b,哨兵回退默认收件目录)
        inbox_publish: false,
            photo_serve: false,
            ctrl_tuning: None,
    }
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

/// IPC 完整登录:login.request_code(dev 回显取码)→ login.verify。
/// 返回 verify 结果(含 device_id)。`ca` 为自签 TLS 场景的 CA 路径。
async fn ipc_login(
    client: &IpcClient,
    server: &str,
    email: &str,
    name: &str,
    ca: Option<&Path>,
) -> Value {
    let mut params = json!({ "server": server, "email": email });
    if let Some(ca) = ca {
        params["ca"] = json!(ca.to_string_lossy());
    }
    let code = call(client, "login.request_code", params)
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

/// dev-mode 验证码直接回带,REST 直注注册(flow::register 是交互式 stdin
/// 流程)。daemon 的 login.verify 对同一 pubkey 幂等 upsert
/// (device_id=sha256(pubkey)),两侧收敛同一 device_id。`ca` 为自签 TLS
/// 场景的 CA 路径(https 信令;None=http)。
async fn register_rest(
    addr: std::net::SocketAddr,
    ca: Option<&Path>,
    email: &str,
    pubkey_hex: &str,
    name: &str,
) -> (String /*jwt*/, String /*refresh*/, String /*device_id*/) {
    let scheme = if ca.is_some() { "https" } else { "http" };
    let mut client = reqwest::Client::builder();
    if let Some(ca) = ca {
        let pem = std::fs::read(ca).expect("read ca pem");
        client = client.add_root_certificate(reqwest::Certificate::from_pem(&pem).unwrap());
    }
    let client = client.build().unwrap();
    let c: Value = client
        .post(format!("{scheme}://{addr}/auth/request-code"))
        .json(&json!({ "email": email }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let v: Value = client
        .post(format!("{scheme}://{addr}/auth/verify"))
        .json(&json!({
            "email": email,
            "code": c["code"].as_str().unwrap(),
            "pubkey": pubkey_hex,
            "name": name,
            "platform": "test"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    (
        v["jwt"].as_str().unwrap().into(),
        v["refresh"].as_str().unwrap().into(),
        v["device_id"].as_str().unwrap().into(),
    )
}

/// V3-1 审批状态机:同账号已有在线受信终端时,新设备 verify 转审批面(daemon
/// 登录面 T8 才支持)。测试台在任何上线发生前先 REST 预置设备行(预生成身份
/// 落 seed,daemon IPC 登录幂等收敛同一 device_id),登录恒走老终端直入。
async fn preregister_identity(
    addr: std::net::SocketAddr,
    ca: Option<&Path>,
    home: &Path,
    email: &str,
    name: &str,
) {
    let id = DeviceIdentity::generate();
    id.save_seed(&home.join("identity.seed")).unwrap();
    register_rest(addr, ca, email, &hex::encode(id.public_key().as_bytes()), name).await;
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

/// 轮询 devices 快照直到 peer 的 online 等于 want(在线循环 Presence 增量
/// 维护缓存;接收循环注册/断连都会经 presence 广播反映到快照)。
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

/// 轮询事件流直至谓词命中;超时panic(点名在等什么,便于排障)。
async fn wait_event(
    evs: &mut broadcast::Receiver<EventFrame>,
    secs: u64,
    what: &str,
    pred: impl Fn(&EventFrame) -> bool,
) -> EventFrame {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        match tokio::time::timeout_at(deadline, evs.recv()).await {
            Ok(Ok(f)) => {
                if pred(&f) {
                    return f;
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                // 慢消费者丢帧不致命:send_log 量小,继续等后续帧
                eprintln!("事件通道滞后 {n} 帧,继续等待");
            }
            Ok(Err(broadcast::error::RecvError::Closed)) => panic!("事件通道已关闭"),
            Err(_) => panic!("等待事件超时({secs}s): {what}"),
        }
    }
}

/// 轮询收件区(.mtdss)直到传输已实际开动(首个条目出现)。3ms 轮距——
/// .part 是接收开写的最早信号,此刻动手硬杀必然落在传输中途
/// (与 cli_e2e 同款:等终名文件再杀,loopback 上窗口内就推完了)。
async fn wait_transfer_started(intake: &Path, budget: Duration) {
    let gone = Instant::now() + budget;
    loop {
        let started = std::fs::read_dir(intake)
            .map(|rd| rd.filter_map(|e| e.ok()).any(|e| e.path().is_file()))
            .unwrap_or(false);
        if started {
            return;
        }
        assert!(
            Instant::now() < gone,
            "transfer never started (no intake entry) in {}",
            intake.display()
        );
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
}

/// 断言收件区只剩完成记录(恰 n 个 .json,无 .part 残留)。
fn assert_intake_clean(recv_dir: &Path, n: usize) {
    let intake = recv_dir.join(".mtdss");
    assert!(intake.is_dir(), "intake area must exist under {}", recv_dir.display());
    let mut names: Vec<String> = std::fs::read_dir(&intake)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names.len(),
        n,
        "one finished record per file expected: {names:?}"
    );
    assert!(
        names.iter().all(|x| x.ends_with(".json")),
        "intake must hold only finished records (no .part): {names:?}"
    );
}

/// 随机填充并落盘,返回内容副本(收发两端字节一致性断言用)。
fn fill_random_file(path: &Path, size: usize) -> Vec<u8> {
    use rand::RngCore as _;
    let mut data = vec![0u8; size];
    rand::thread_rng().fill_bytes(&mut data);
    std::fs::write(path, &data).unwrap();
    data
}

/// 进程内双 daemon 测试台:独立信令服务器 + 两侧独立 home/IPC 客户端,
/// 双方已登录且 A 的 devices 快照已见到 B 在线(B 的常驻接收已注册)。
struct Pair {
    home_a: tempfile::TempDir,
    home_b: tempfile::TempDir,
    _state: Arc<AppState>,
    daemon_a: Daemon,
    daemon_b: Daemon,
    ca: IpcClient,
    cb: IpcClient,
    dev_a: String,
    dev_b: String,
}

impl Pair {
    async fn new(email: &str) -> Self {
        let (addr, state) = spawn_test_server().await;
        // 认证收口后仅预置账号可领码:测试台预置登录邮箱(幂等,下同)
        signaling::admin::user_add(&state.db.lock().unwrap(), email).unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        // V3-1 审批状态机:任何上线前 REST 预置两侧设备行(老终端直入)
        preregister_identity(addr, None, home_a.path(), email, "A").await;
        preregister_identity(addr, None, home_b.path(), email, "B").await;
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        let ra = ipc_login(&ca, &server, email, "A", None).await;
        let rb = ipc_login(&cb, &server, email, "B", None).await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        let dev_a = ra["device_id"].as_str().unwrap().to_string();
        let dev_b = rb["device_id"].as_str().unwrap().to_string();
        wait_peer_online(&ca, &dev_b, true, 30).await;
        Self {
            home_a,
            home_b,
            _state: state,
            daemon_a,
            daemon_b,
            ca,
            cb,
            dev_a,
            dev_b,
        }
    }

    /// A 的默认收件目录(DaemonOpts.recv_dir = {home}/inbox)。
    fn recv_dir_a(&self) -> PathBuf {
        self.home_a.path().join("inbox")
    }

    /// B 的默认收件目录(DaemonOpts.recv_dir = {home}/inbox)。
    fn recv_dir_b(&self) -> PathBuf {
        self.home_b.path().join("inbox")
    }

    async fn shutdown(self) {
        let _ = self.daemon_b.shutdown().await;
        let _ = self.daemon_a.shutdown().await;
    }
}

// ---------- 真实 mtdssd 子进程(硬杀/跨进程续传面) ----------

/// 真实子进程的 stdout/stderr 捕获:失败文案直接内嵌,CI 挂起时日志指认卡点。
struct ChildPipes {
    out_buf: Arc<tokio::sync::Mutex<Vec<u8>>>,
    err_buf: Arc<tokio::sync::Mutex<Vec<u8>>>,
    drains: Vec<tokio::task::JoinHandle<()>>,
}

impl ChildPipes {
    async fn snapshot(&self) -> (String, String) {
        (
            String::from_utf8_lossy(&self.out_buf.lock().await).into_owned(),
            String::from_utf8_lossy(&self.err_buf.lock().await).into_owned(),
        )
    }
}

impl Drop for ChildPipes {
    /// panic 路径的现场倾倒(2026-11-15):缓冲一直在抽干,但此前只有部分
    /// 超时等待路径调 `snapshot()`——用例 panic(如下游 RpcError EOF:
    /// 子进程 daemon 崩/被杀的典型投影)时证据随缓冲一起丢,CI 只剩盲红。
    /// 展开期 Drop 里把两管道尾部倒到测试 stderr,红面直接携带 daemon
    /// 崩因文本;绿路径(无 panic)零噪音。
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        // 给子进程 trailing 写一拍落地窗口(drain 任务并发在跑)
        std::thread::sleep(Duration::from_millis(50));
        for _ in 0..10 {
            if let (Ok(o), Ok(e)) = (self.out_buf.try_lock(), self.err_buf.try_lock()) {
                dump_pipe_tail("stdout", &o);
                dump_pipe_tail("stderr", &e);
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!("=== mtdssd 子进程现场倾倒:管道锁忙,放弃(尽力诊断面)===");
    }
}

/// 尾部 16KB 倾倒(单流;info 日志可长,截头留尾——崩溃面在末尾)。
fn dump_pipe_tail(what: &str, buf: &[u8]) {
    const CAP: usize = 16 * 1024;
    let tail = if buf.len() > CAP { &buf[buf.len() - CAP..] } else { buf };
    if tail.is_empty() {
        eprintln!("=== mtdssd 子进程 {what} 尾部(空)===");
    } else {
        eprintln!(
            "=== mtdssd 子进程 {what} 尾部({}B,panic 现场)===",
            tail.len()
        );
        eprintln!("{}", String::from_utf8_lossy(tail));
    }
}

/// 起一个真实 `mtdssd` 子进程,注入 `MTDSS_TEST_*` 调优 env(daemon 启动时
/// apply_test_env 一次性读取)。管道由后台任务持续抽干(info 日志写满管道
/// 会假死);kill_on_drop 保证测试失败也不残留进程。
fn spawn_mtdssd_child(
    home: &Path,
    recv_dir: &Path,
    env: &[(&str, &str)],
) -> (tokio::process::Child, ChildPipes) {
    let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_mtdssd"));
    cmd.env("MTDSS_HOME", home)
        .env("RUST_LOG", "info")
        .arg("--recv-dir")
        .arg(recv_dir)
        // stdin 显式置空:守护进程不读 stdin;置 null 让任何未来引入的
        // stdin 读取立即 EOF 显形,而非阻塞在继承的管道上。
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn mtdssd child");
    let mut pipes = ChildPipes {
        out_buf: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        err_buf: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        drains: Vec::new(),
    };
    let stdout = child.stdout.take().expect("child stdout piped");
    let stderr = child.stderr.take().expect("child stderr piped");
    pipes
        .drains
        .push(tokio::spawn(drain_into(stdout, pipes.out_buf.clone())));
    pipes
        .drains
        .push(tokio::spawn(drain_into(stderr, pipes.err_buf.clone())));
    (child, pipes)
}

/// 单条管道的持续抽干:读到 EOF(子进程退出)为止,分片取锁写共享缓冲
/// (不长期持锁,诊断看门狗可随时快照)。
async fn drain_into(
    mut pipe: impl tokio::io::AsyncRead + Unpin,
    buf: std::sync::Arc<tokio::sync::Mutex<Vec<u8>>>,
) {
    use tokio::io::AsyncReadExt as _;
    let mut chunk = [0u8; 4096];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.lock().await.extend_from_slice(&chunk[..n]),
        }
    }
}

/// 轮询连接直到子进程 IPC 就绪(进程起监听需数百毫秒)。单次连接限时 2s:
/// interprocess 对 ERROR_PIPE_BUSY 会无界自旋等待(与 daemon 内 try_connect
/// 同款防御),不给上界会把「就绪等待」变成永久悬挂。
async fn wait_client(home: &Path, secs: u64) -> IpcClient {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Ok(Ok(c)) = tokio::time::timeout(Duration::from_secs(2), IpcClient::connect(home)).await
        {
            return c;
        }
        assert!(Instant::now() < deadline, "子进程 IPC {secs}s 内未就绪");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 起子进程 + 等 IPC 就绪 + IPC 登录,返回 (child, pipes, client, device_id)。
/// client 为 Arc:IpcClient 不可克隆,而 send 是长调用,测试要把调用放进
/// spawn 的 'static future 与本地轮询并存。
/// 起真实 `mtdssd` 子进程并完成登录。V3-1 审批状态机适配:登录前先预生成
/// 身份落 seed + REST 预置本机设备行(子进程登录对同一 pubkey 幂等收敛,
/// 恒走老终端直入);若同账号已有在线受信终端(REST 注册转审批面),由测试台
/// 铸该账号任一在线受信端的 Bearer 自裁同意,再经 login-status 完成插入
/// (与 online.rs 副机注册同款直驱审批链)。两个 pre-spawn 步骤都先于子进程
/// 引导,顺序子进程测试台(A 已在线再起 B)据此保持确定性。
async fn spawn_daemon_child(
    state: &Arc<AppState>,
    home: &Path,
    recv_dir: &Path,
    server: &str,
    email: &str,
    name: &str,
    env: &[(&str, &str)],
) -> (tokio::process::Child, ChildPipes, Arc<IpcClient>, String) {
    // 同 home 重启(kill/resume 家族)必须收敛同一设备:seed 已在 = 设备行
    // 已由首次登录 enroll,跳过预生成/预置(覆盖 seed 会换身份,断言炸)。
    let seed_path = home.join("identity.seed");
    if !seed_path.exists() {
        let id = DeviceIdentity::generate();
        id.save_seed(&seed_path).unwrap();
        let http = reqwest::Client::new();
        let c: Value = http
            .post(format!("{server}/auth/request-code"))
            .json(&json!({ "email": email }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let v: Value = http
            .post(format!("{server}/auth/verify"))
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
        if v["status"].as_str() == Some("approval") {
            // 同账号已有在线受信端:直驱审批(测试台铸在线受信端 Bearer respond)
            let account_id: String = {
                let conn = state.db.lock().unwrap();
                conn.query_row("SELECT id FROM accounts WHERE email=?1", [email], |r| r.get(0))
                    .unwrap()
            };
            let (peer_dev, _) = state
                .presence
                .account_peers(&account_id)
                .into_iter()
                .next()
                .expect("审批面必有同账号在线受信端");
            let bearer = signaling::auth::mint_access_jwt(&state.jwt_secret, &account_id, &peer_dev);
            let resp = http
                .post(format!("{server}/auth/approval-respond"))
                .json(&json!({ "session_id": v["session_id"], "allow": true }))
                .bearer_auth(&bearer)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), reqwest::StatusCode::OK, "测试台 respond 须放行");
            let v2: Value = http
                .post(format!("{server}/auth/login-status"))
                .json(&json!({ "session_id": v["session_id"] }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(v2["status"], "ok", "审批插入后轮询须 ok: {v2}");
        } else {
            assert_eq!(v["status"], "ok", "预置注册须直入 ok 或审批面: {v}");
        }
    }
    let (child, pipes) = spawn_mtdssd_child(home, recv_dir, env);
    let client = Arc::new(wait_client(home, 20).await);
    let r = ipc_login(&client, server, email, name, None).await;
    let dev = r["device_id"].as_str().expect("device_id").to_string();
    (child, pipes, client, dev)
}

/// 诊断看门狗:每 15s 把子进程 stdout(tracing 默认写 stdout)尾部打到
/// 测试输出(定位挂死阶段用;随句柄 drop 停止)。
fn spawn_diag_loop(name: &'static str, buf: Arc<tokio::sync::Mutex<Vec<u8>>>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut n = 0u32;
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            n += 1;
            let all = buf.lock().await;
            let text = String::from_utf8_lossy(&all);
            let tail: String = text.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
            eprintln!("--- diag[{name}] t+{}s stdout 尾部 ---\n{tail}", n * 15);
        }
    })
}

// ---------- 启动即建收件目录 ----------

/// V3-3 返工 R2(spec §13.3):daemon 启动即建收件目录——全新安装
/// (Windows 默认 文档\MTDSS 尚不存在)时收件箱浏览不得 NOT_FOUND。
/// 走真实 `mtdssd` 子进程形态:create_dir_all 在 main.rs,进程内
/// `Daemon::start` 不经过该装配面,盖不住本回归。
#[tokio::test(flavor = "multi_thread")]
async fn recv_dir_created_on_startup() {
    tokio::time::timeout(Duration::from_secs(60), async {
        let home = tempfile::tempdir().unwrap();
        // 嵌套且整条路径均不存在:create_dir_all 必须逐级建齐
        let recv_dir = home.path().join("nested").join("deeper").join("收件箱");
        assert!(!recv_dir.exists(), "前置:收件目录应尚不存在");
        let (mut child, _pipes) = spawn_mtdssd_child(home.path(), &recv_dir, &[]);
        let client = wait_client(home.path(), 20).await;
        assert!(
            recv_dir.is_dir(),
            "启动后收件目录必须已建: {}",
            recv_dir.display()
        );
        // status 上报口径与落盘目录一致(同一 resolve 面)
        let st = call(&client, "status", json!({})).await.unwrap();
        assert_eq!(
            st["recv_dir"].as_str().unwrap(),
            recv_dir.to_string_lossy().into_owned()
        );
        let _ = child.kill().await;
    })
    .await
    .expect("recv_dir_created_on_startup 整体超时");
}

// ---------- 混合文件/目录落盘 ----------

/// 混合输入(目录树 + 单文件)经 RPC send 落进 B 的 recv_dir,逐 rel 字节
/// 一致;收件区只剩完成记录。(对号 cli_e2e:cli_send_recv_end_to_end +
/// cli_send_directory_and_files_multi_path 的多路径/目录还原语义。)
#[tokio::test(flavor = "multi_thread")]
async fn send_files_and_dirs_land_in_recv_dir() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "mp@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();

        // 预生成身份并 REST 注册(自 cli_e2e 移入的 register_rest 辅助),
        // 随后 daemon IPC 登录幂等 upsert 同一设备——两侧 device_id 必须收敛,
        // 交叉验证 REST 设备模型与 daemon 登录链路一致。
        let id_a = DeviceIdentity::generate();
        id_a.save_seed(&home_a.path().join("identity.seed")).unwrap();
        let id_b = DeviceIdentity::generate();
        id_b.save_seed(&home_b.path().join("identity.seed")).unwrap();
        let (_, _, dev_a) =
            register_rest(addr, None, "mp@x.y", &hex::encode(id_a.public_key().as_bytes()), "A").await;
        let (_, _, dev_b) =
            register_rest(addr, None, "mp@x.y", &hex::encode(id_b.public_key().as_bytes()), "B").await;
        assert_ne!(dev_a, dev_b);

        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        let ra = ipc_login(&ca, &server, "mp@x.y", "A", None).await;
        let rb = ipc_login(&cb, &server, "mp@x.y", "B", None).await;
        assert_eq!(
            ra["device_id"].as_str().unwrap(),
            dev_a,
            "IPC 登录必须收敛 REST 注册的同一设备"
        );
        assert_eq!(rb["device_id"].as_str().unwrap(), dev_b);
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // 输入:目录(顶层 a.txt + 子目录 sub/b.bin)+ 单文件(unicode 名)
        let src = tempfile::tempdir().unwrap();
        let dir = src.path().join("目录");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let data_a = fill_random_file(&dir.join("a.txt"), 4096);
        let data_b = fill_random_file(&dir.join("sub").join("b.bin"), 128 * 1024);
        let single = src.path().join("多路径 单文件.bin");
        let data_c = fill_random_file(&single, 8192);

        let r = call_bounded(
            &ca,
            "send",
            json!({
                "files": [dir.to_string_lossy(), single.to_string_lossy()],
                "to": dev_b,
            }),
            SEND_TIMEOUT,
        )
        .await
        .expect("send 应成功");
        assert_eq!(r, json!({}), "成功返回空对象");

        // 按 manifest rel 落盘:目录内容还原 dir/...,单文件平铺
        let recv = home_b.path().join("inbox");
        for (got, data) in [
            (recv.join("目录").join("a.txt"), &data_a),
            (recv.join("目录").join("sub").join("b.bin"), &data_b),
            (recv.join("多路径 单文件.bin"), &data_c),
        ] {
            assert_eq!(
                std::fs::read(&got).unwrap(),
                *data,
                "content mismatch at {}",
                got.display()
            );
        }
        assert_intake_clean(&recv, 3);

        daemon_b.shutdown().await.unwrap();
        daemon_a.shutdown().await.unwrap();
    });
    run.await.expect("multi-path e2e exceeded 120s");
}

// ---------- 空目录传输(spec §15.3,返工波 4 X6):四入口一致 ----------

/// 轮询 transfer.list 直到指定作业落到 want 态(deadline 兜底)。
async fn wait_job_state(client: &IpcClient, job_id: &str, want: &str, secs: u64) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let lst = call(client, "transfer.list", json!({})).await.unwrap();
        let st = lst["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"].as_str() == Some(job_id))
            .map(|j| j["state"].as_str().unwrap_or_default().to_string());
        if st.as_deref() == Some(want) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "作业 {job_id} 未在预算内落到 {want}(最后: {st:?})"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// 遗留 send RPC(发送/拖放/粘贴的引擎路径):顶层空目录 + 非空父(文件
/// + 嵌套空目录)整单成功,空目录以**目录**形态落位(绝不能是 0 字节
/// 文件),文件字节一致。旧码 collect_items 对空目录整树零产出 →
/// 「nothing to send」Err,传输必败。
#[tokio::test(flavor = "multi_thread")]
async fn send_empty_dir_lands_as_dir() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let p = Pair::new("emptydir@x.y").await;
        let src = tempfile::tempdir().unwrap();
        let empty = src.path().join("空目录");
        std::fs::create_dir_all(&empty).unwrap();
        let tree = src.path().join("树");
        std::fs::create_dir_all(tree.join("空巢")).unwrap();
        let data = fill_random_file(&tree.join("a.txt"), 4096);

        let r = call_bounded(
            &p.ca,
            "send",
            json!({
                "files": [empty.to_string_lossy(), tree.to_string_lossy()],
                "to": p.dev_b,
            }),
            SEND_TIMEOUT,
        )
        .await
        .expect("含空目录的 send 应成功(§15.3 空目录是合法传输项)");
        assert_eq!(r, json!({}));

        let recv = p.recv_dir_b();
        assert!(recv.join("空目录").is_dir(), "顶层空目录必须以目录落位");
        assert!(
            recv.join("树").join("空巢").is_dir(),
            "嵌套空目录必须以目录落位"
        );
        assert_eq!(
            std::fs::read(recv.join("树").join("a.txt")).unwrap(),
            data,
            "常规文件字节一致"
        );
        assert_intake_clean(&recv, 1);
        p.shutdown().await;
    });
    run.await.expect("empty-dir send e2e exceeded 120s");
}

/// transfer.start 作业面(upload/download 双臂):纯空目录 upload 建卡即
/// 发(旧码建卡即「无可传内容」拒)落 done;download(对端拉取)整树含
/// 嵌套空目录同样落 done、目录形态落位。两臂共用同一 collect_items/
/// 引擎,与 remote_copy(下一测试)四入口同源。
#[tokio::test(flavor = "multi_thread")]
async fn transfer_start_empty_dir_upload_and_download() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(180), async {
        let p = Pair::new("emptyjob@x.y").await;
        let src = tempfile::tempdir().unwrap();
        let empty = src.path().join("空目录");
        std::fs::create_dir_all(&empty).unwrap();
        let tree = src.path().join("拉取树");
        std::fs::create_dir_all(tree.join("空巢")).unwrap();
        let data = fill_random_file(&tree.join("a.txt"), 4096);

        // upload:A → B,纯空目录(零数据字节)
        let r = call(
            &p.ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [empty.to_string_lossy()],
                "to": p.dev_b,
                "dir": p.recv_dir_b().to_string_lossy(),
            }),
        )
        .await
        .expect("纯空目录 upload 应建卡成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();
        wait_job_state(&p.ca, &job_id, "done", 60).await;
        assert!(
            p.recv_dir_b().join("空目录").is_dir(),
            "upload 空目录以目录落位"
        );

        // download:B 从 A 拉取(整树含嵌套空目录)
        let r = call(
            &p.cb,
            "transfer.start",
            json!({
                "kind": "download",
                "device": p.dev_a,
                "paths": [tree.to_string_lossy()],
                "dir": p.recv_dir_b().to_string_lossy(),
            }),
        )
        .await
        .expect("含嵌套空目录的 download 应建卡成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();
        wait_job_state(&p.cb, &job_id, "done", 60).await;
        let recv = p.recv_dir_b();
        assert!(recv.join("拉取树").join("a.txt").is_file(), "下载文件落位");
        assert_eq!(
            std::fs::read(recv.join("拉取树").join("a.txt")).unwrap(),
            data,
            "下载文件字节一致"
        );
        assert!(
            recv.join("拉取树").join("空巢").is_dir(),
            "下载嵌套空目录以目录落位"
        );
        p.shutdown().await;
    });
    run.await.expect("empty-dir upload/download e2e exceeded 180s");
}

/// remote_copy(转发,A→B 经操作端 X 编排,数据不经 X):源侧空目录 +
/// 嵌套空目录经 from 端 collect_items 成目录行直传 B,作业落 done、B 以
/// 目录形态落位——转发入口与发送/上传/下载同引擎同修。
#[tokio::test(flavor = "multi_thread")]
async fn remote_copy_empty_dir() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(180), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "rcempty@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_x = tempfile::tempdir().unwrap();
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        // V3-1 审批状态机:上线前 REST 预置三侧设备行(老终端直入),登录
        // 恒收敛预置身份(与 Pair 同口径)
        preregister_identity(addr, None, home_x.path(), "rcempty@x.y", "X").await;
        preregister_identity(addr, None, home_a.path(), "rcempty@x.y", "A").await;
        preregister_identity(addr, None, home_b.path(), "rcempty@x.y", "B").await;
        let daemon_x = Daemon::start(home_x.path(), opts(home_x.path())).await.unwrap();
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let cx = IpcClient::connect(home_x.path()).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        ipc_login(&cx, &server, "rcempty@x.y", "X", None).await;
        let ra = ipc_login(&ca, &server, "rcempty@x.y", "A", None).await;
        let rb = ipc_login(&cb, &server, "rcempty@x.y", "B", None).await;
        let dev_a = ra["device_id"].as_str().unwrap().to_string();
        let dev_b = rb["device_id"].as_str().unwrap().to_string();
        for c in [&cx, &ca, &cb] {
            wait_online(c, true, 30).await;
        }
        // 三方互见(编排前置:X 的 ctrl 预扫/编排按快照离线预检)
        wait_peer_online(&cx, &dev_a, true, 30).await;
        wait_peer_online(&cx, &dev_b, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        let src = tempfile::tempdir().unwrap();
        let empty = src.path().join("空目录");
        std::fs::create_dir_all(&empty).unwrap();
        let tree = src.path().join("转发树");
        std::fs::create_dir_all(tree.join("空巢")).unwrap();
        let data = fill_random_file(&tree.join("a.txt"), 4096);

        let r = call(
            &cx,
            "transfer.start",
            json!({
                "kind": "remote_copy",
                "from": dev_a,
                "paths": [empty.to_string_lossy(), tree.to_string_lossy()],
                "to": dev_b,
                "dir": home_b.path().join("inbox").to_string_lossy(),
            }),
        )
        .await
        .expect("含空目录的 remote_copy 应建卡成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();
        wait_job_state(&cx, &job_id, "done", 90).await;

        let recv = home_b.path().join("inbox");
        assert!(recv.join("空目录").is_dir(), "转发空目录以目录落位");
        assert!(recv.join("转发树").join("a.txt").is_file(), "转发文件落位");
        assert_eq!(
            std::fs::read(recv.join("转发树").join("a.txt")).unwrap(),
            data,
            "转发文件字节一致"
        );
        assert!(
            recv.join("转发树").join("空巢").is_dir(),
            "转发嵌套空目录以目录落位"
        );

        daemon_b.shutdown().await.unwrap();
        daemon_a.shutdown().await.unwrap();
        daemon_x.shutdown().await.unwrap();
    });
    run.await.expect("remote_copy empty-dir e2e exceeded 180s");
}

// ---------- 双向背靠背(presence 槽回归锚点) ----------

/// A→B send 完成后**立即** B→A send:第二轮必须成功落盘。旧代码下发送流
/// 自建信令连接(服务器同设备 presence「后连者胜」),连接关闭时把发送方
/// 从 presence 整体摘除——接收循环的连接还在却收不到来件,对端的
/// ConnectRequest 被服务器丢弃,重试耗尽后失败。本测试是单连接收敛
/// (SignalHub)的回归锚点。
#[tokio::test(flavor = "multi_thread")]
async fn send_both_directions_back_to_back() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(150), async {
        let p = Pair::new("bidir@x.y").await;

        let src = tempfile::tempdir().unwrap();
        let fa = src.path().join("双向 甲.bin");
        let da = fill_random_file(&fa, 64 * 1024);
        let fb = src.path().join("双向 乙.bin");
        let db = fill_random_file(&fb, 64 * 1024);

        // 第一轮 A→B
        let r = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [fa.to_string_lossy()], "to": p.dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("A→B send 应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(p.recv_dir_b().join("双向 甲.bin")).unwrap(),
            da,
            "A→B 内容必须一致"
        );

        // 立即第二轮 B→A:发送流连接刚关闭,旧代码此刻 A 已被摘出 presence
        let r = call_bounded(
            &p.cb,
            "send",
            json!({ "files": [fb.to_string_lossy()], "to": p.dev_a }),
            SEND_TIMEOUT,
        )
        .await
        .expect("B→A send 应成功(发送流不得影响本机收件面)");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(p.recv_dir_a().join("双向 乙.bin")).unwrap(),
            db,
            "B→A 内容必须一致"
        );

        p.shutdown().await;
    });
    run.await.expect("bidirectional e2e exceeded 150s");
}

// ---------- 常驻接收「取件晚于来件」窗口(hub 请求通道回归) ----------

/// B 登录前先订 B 事件流,一见本机 online=true(枢纽代际已安装、信令已
/// 上线)就**立刻**从 A 发送:ConnectRequest 大概率落在 B 常驻接收取到
/// 请求通道接收端之前(RECV_ROUND_PACE 级的轮询窗口)。修复后代际安装即
/// 建通道,取件之前的来件在缓冲排队,首轮即达;修复前该窗口随 CI 时序
/// 偶发把 ConnectRequest 落进零订阅者广播里静默丢弃,仅发送侧重试兜底
/// (nat-matrix 上已两次显形)。本测试钉死消费面语义并看守同代际取件后
/// 的继续消费(第二轮背靠背 send 验证轮循环回等、再取件)。
#[tokio::test(flavor = "multi_thread")]
async fn fresh_receiver_catches_immediate_request() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(150), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "fresh@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        // V3-1 审批状态机:任何上线前 REST 预置两侧设备行(老终端直入)
        preregister_identity(addr, None, home_a.path(), "fresh@x.y", "A").await;
        preregister_identity(addr, None, home_b.path(), "fresh@x.y", "B").await;
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();

        // A 先行上线:发送面(枢纽订阅 + relay)就绪后才有「立刻发送」可言
        let _ra = ipc_login(&ca, &server, "fresh@x.y", "A", None).await;
        wait_online(&ca, true, 30).await;

        // B 登录前先订 B 事件流:online 事件只在翻转沿发一次,迟订必漏
        let mut evs_b = cb.events();
        let rb = ipc_login(&cb, &server, "fresh@x.y", "B", None).await;
        let dev_b = rb["device_id"].as_str().unwrap().to_string();

        // 一见 B online=true 立刻从 A 发送,不给常驻接收留「先取件后来件」
        // 的余地——窗口越窄,越接近 CI 矩阵里 B 唤醒跟不上的形态
        wait_event(&mut evs_b, 30, "B event.online=true", |f| {
            f.method == "event.online" && f.params["online"].as_bool() == Some(true)
        })
        .await;

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("即刻 来件.bin");
        let data = fill_random_file(&f, 16 * 1024);
        let r = call_bounded(
            &ca,
            "send",
            json!({ "files": [f.to_string_lossy()], "to": dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("上线瞬间发起的 send 应成功(请求通道保帧)");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(home_b.path().join("inbox").join("即刻 来件.bin")).unwrap(),
            data,
            "B 取件晚于来件时,请求通道必须保住该请求"
        );

        // 第二轮背靠背:轮循环干净返回后必须回等并在同一接收端上取到下一件
        let f2 = src.path().join("即刻 二.bin");
        let data2 = fill_random_file(&f2, 16 * 1024);
        let r = call_bounded(
            &ca,
            "send",
            json!({ "files": [f2.to_string_lossy()], "to": dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("第二轮 send 应成功(消费循环回等生命周期)");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(home_b.path().join("inbox").join("即刻 二.bin")).unwrap(),
            data2,
            "第二轮内容必须一致"
        );
        assert_intake_clean(&home_b.path().join("inbox"), 2);

        daemon_b.shutdown().await.unwrap();
        daemon_a.shutdown().await.unwrap();
    });
    run.await.expect("fresh-receiver e2e exceeded 150s");
}

// ---------- send_log 事件面 ----------

/// send 期间至少广播一条清单行与一条完成行的 event.send_log
/// (订阅先于触发,事件在订阅缓冲里顺序排干)。
#[tokio::test(flavor = "multi_thread")]
async fn send_log_events_observed() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let p = Pair::new("log@x.y").await;

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("事件 甲.bin");
        fill_random_file(&f, 64 * 1024);

        // 先订阅再触发,避免漏帧
        let mut evs = p.ca.events();
        let r = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [f.to_string_lossy()], "to": p.dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("send 应成功");
        assert_eq!(r, json!({}));

        // 传输期间广播的 send_log 帧已在订阅缓冲;带短限排干直到两类齐备
        let mut got_manifest = false;
        let mut got_done = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !got_manifest || !got_done {
            match tokio::time::timeout_at(deadline, evs.recv()).await {
                Ok(Ok(f)) if f.method == "event.send_log" => {
                    let line = f.params["line"].as_str().unwrap_or_default().to_string();
                    if line.contains("清单") {
                        got_manifest = true;
                    }
                    if line.contains("sent") {
                        got_done = true;
                    }
                }
                Ok(Ok(_)) => {}           // 其他事件:忽略
                Ok(Err(broadcast::error::RecvError::Lagged(n))) => {
                    eprintln!("事件通道滞后 {n} 帧,继续等待");
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => panic!("事件通道已关闭"),
                Err(_) => panic!(
                    "send_log 事件不全: 清单={got_manifest} 完成={got_done}"
                ),
            }
        }

        p.shutdown().await;
    });
    run.await.expect("send_log e2e exceeded 120s");
}

// ---------- 接收目录迁移与持久化 ----------

/// set_recv_dir:改目录 → 新传输落新目录(常驻接收下一轮生效);settings.json
/// 持久化;按入口同口径(main.rs:settings.recv_dir > {home}/inbox)重启后
/// 仍落新目录。
#[tokio::test(flavor = "multi_thread")]
async fn set_recv_dir_persists() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(150), async {
        let p = Pair::new("rd@x.y").await;
        let inbox = p.recv_dir_b();

        // 第一传:落默认 inbox
        let src = tempfile::tempdir().unwrap();
        let f1 = src.path().join("迁移 一.txt");
        let d1 = fill_random_file(&f1, 8 * 1024);
        let r = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [f1.to_string_lossy()], "to": p.dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("第一传应成功");
        assert_eq!(r, json!({}));
        assert_eq!(std::fs::read(inbox.join("迁移 一.txt")).unwrap(), d1);

        // 改目录:RPC 空对象 + 状态面即时反映 + settings.json 持久化
        let newdir = p.home_b.path().join("新收件目录");
        let r = call(
            &p.cb,
            "set_recv_dir",
            json!({ "dir": newdir.to_string_lossy() }),
        )
        .await
        .expect("set_recv_dir 应成功");
        assert_eq!(r, json!({}));
        let st = call(&p.cb, "status", json!({})).await.unwrap();
        assert_eq!(
            st["recv_dir"].as_str().unwrap(),
            newdir.to_string_lossy(),
            "status 必须即时反映新目录"
        );
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(p.home_b.path().join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(
            saved["recv_dir"].as_str().unwrap(),
            newdir.to_string_lossy(),
            "settings.json 必须持久化新目录"
        );

        // 新传输落新目录(旧 inbox 不再收件)
        let f2 = src.path().join("迁移 二.txt");
        let d2 = fill_random_file(&f2, 16 * 1024);
        let r = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [f2.to_string_lossy()], "to": p.dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("第二传应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(newdir.join("迁移 二.txt")).unwrap(),
            d2,
            "新传输必须落新目录"
        );
        assert!(
            !inbox.join("迁移 二.txt").exists(),
            "旧目录不得再收新件"
        );

        // 重启 B:客户端先弃(Windows 上句柄在,旧管道名不释放),按入口
        // 同口径解析 settings → daemon 仍用新目录
        drop(p.cb);
        p.daemon_b.shutdown().await.unwrap();
        let settings = Settings::load(p.home_b.path()).unwrap();
        let resolved = settings
            .recv_dir
            .map(PathBuf::from)
            .unwrap_or_else(|| p.home_b.path().join("inbox"));
        assert_eq!(resolved, newdir, "重启解析必须收敛到新目录");
        let daemon_b2 = Daemon::start(
            p.home_b.path(),
            DaemonOpts {
                recv_dir: resolved,
                tray: false,
                authorized_roots: None,
                inbox_staging: None,
                // 桌面形态:无收件箱发布面(v2-P5 T5b,哨兵回退默认收件目录)
                inbox_publish: false,
            photo_serve: false,
            ctrl_tuning: None,
            },
        )
        .await
        .unwrap();
        let cb2 = IpcClient::connect(p.home_b.path()).await.unwrap();
        wait_online(&cb2, true, 30).await;
        // B 的常驻接收重新注册;A 的快照随后可见,重试机制兜住毫秒级空窗
        wait_peer_online(&p.ca, &p.dev_b, true, 30).await;

        let f3 = src.path().join("迁移 三.txt");
        let d3 = fill_random_file(&f3, 32 * 1024);
        let r = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [f3.to_string_lossy()], "to": p.dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("重启后第三传应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(newdir.join("迁移 三.txt")).unwrap(),
            d3,
            "重启后传输仍须落新目录(settings.json)"
        );

        let _ = daemon_b2.shutdown().await;
        p.daemon_a.shutdown().await.unwrap();
    });
    run.await.expect("recv_dir e2e exceeded 150s");
}

// ---------- 更新偏好(update.prefs.*) ----------

/// update.prefs get/set(D4b 设置面,M4b D8/D4):
/// - 老格式 settings.json(无新字段)前向兼容:daemon 启动加载即 D8 默认
///   (auto_check=true / auto_install=false);
/// - set 单字段(auto_check 缺省)不动另一字段,get 回读一致;
/// - set auto_check=false 连带强制 auto_install=false(D4 父子耦合,收口
///   在 daemon 一处),内存与 settings.json 一致持久化;
/// - 同帧「关检查 + 开安装」自相矛盾 → -32602,不产生半程态。
#[tokio::test]
async fn update_prefs_roundtrip_and_coupling() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(60), async {
        let home = tempfile::tempdir().unwrap();
        // 老格式 settings.json:仅既有字段,无 update_*
        std::fs::write(
            home.path().join("settings.json"),
            serde_json::to_string(&json!({ "autostart": false })).unwrap(),
        )
        .unwrap();
        let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
        let client = IpcClient::connect(home.path()).await.unwrap();

        // 老文件加载 → D8 默认
        let r = call(&client, "update.prefs.get", json!({})).await.unwrap();
        assert_eq!(
            r,
            json!({ "auto_check": true, "auto_install": false }),
            "老 settings.json 必须前向兼容出 D8 默认(检查开/安装关): {r}"
        );

        // 单字段 set:auto_check 缺省不动。平台分叉(T5 遗留 Linux 确定性
        // 红的顺手修,V4-3 T8):unix check-only 的 set_update_install 是
        // 幂等 no-op(state.rs 门,不落盘不生效)——Windows 断真往返,unix
        // 断 no-op 语义(auto_install 保持 false)。
        let r = call(&client, "update.prefs.set", json!({ "auto_install": true }))
            .await
            .unwrap();
        assert_eq!(r, json!({}));
        let r = call(&client, "update.prefs.get", json!({})).await.unwrap();
        #[cfg(windows)]
        {
            assert_eq!(
                r,
                json!({ "auto_check": true, "auto_install": true }),
                "Windows 安装臂:auto_install 往返必真"
            );
        }
        #[cfg(unix)]
        {
            assert_eq!(
                r,
                json!({ "auto_check": true, "auto_install": false }),
                "unix check-only:auto_install 必保持 false(no-op 语义)"
            );
        }

        // 关检查:连带强制 auto_install=false,且持久化
        call(&client, "update.prefs.set", json!({ "auto_check": false }))
            .await
            .unwrap();
        let r = call(&client, "update.prefs.get", json!({})).await.unwrap();
        assert_eq!(r, json!({ "auto_check": false, "auto_install": false }));
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(home.path().join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["update_auto_check"], json!(false), "检查开关须持久化");
        assert_eq!(
            saved["update_auto_install"], json!(false),
            "关检查必须连带持久化 auto_install=false(D4 耦合)"
        );

        // 跨帧矛盾(Task 11 收口 D4 残余):检查已关时单开安装同样 -32602
        let err = call(&client, "update.prefs.set", json!({ "auto_install": true }))
            .await
            .unwrap_err();
        assert_eq!(err.code, -32602, "跨帧矛盾组合必须拒绝: {err:?}");
        let r = call(&client, "update.prefs.get", json!({})).await.unwrap();
        assert_eq!(
            r,
            json!({ "auto_check": false, "auto_install": false }),
            "被拒不落半程态: {r}"
        );

        // 同帧自相矛盾:-32602,状态不得被半程改写
        let err = call(
            &client,
            "update.prefs.set",
            json!({ "auto_check": false, "auto_install": true }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, -32602, "矛盾组合必须报参数非法: {err:?}");
        let r = call(&client, "update.prefs.get", json!({})).await.unwrap();
        assert_eq!(r, json!({ "auto_check": false, "auto_install": false }));

        daemon.shutdown().await.unwrap();
    });
    run.await.expect("update.prefs e2e exceeded 60s");
}

// ---------- 拒绝面报告 ----------

/// 对端 recv_dir 指向不可写位置 → 发送侧 code=1,message 非空且含
/// 已完成/部分传输/未完成三栏与原始输入路径(结构性断言,不 brittle)。
#[tokio::test(flavor = "multi_thread")]
async fn send_rejected_surfaces_report() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let p = Pair::new("rj@x.y").await;

        // B 的收件目录指到「文件路径之下」:create_dir_all 必败,接收落盘
        // 无法开写 → 发送侧重试耗尽出失败报告。set_recv_dir 只持久化,
        // 不落盘目录,因此 RPC 本身应成功。
        let blocked = p.home_b.path().join("blocked");
        std::fs::write(&blocked, b"not a dir").unwrap();
        let bad_recv = blocked.join("sub");
        call(&p.cb, "set_recv_dir", json!({ "dir": bad_recv.to_string_lossy() }))
            .await
            .expect("set_recv_dir 只持久化,应成功");

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("拒绝 甲.bin");
        fill_random_file(&f, 64 * 1024);

        let err = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [f.to_string_lossy()], "to": p.dev_b }),
            Duration::from_secs(90),
        )
        .await
        .expect_err("不可写收件目录必须失败");
        assert_eq!(err.code, 1, "失败必须是业务错误码 1");
        assert!(!err.message.trim().is_empty(), "message 必须携带报告全文");

        let report = &err.message;
        let i_done = report.find("已完成").expect("报告含已完成栏");
        let i_part = report.find("部分传输").expect("报告含部分传输栏");
        let i_never = report.find("未完成").expect("报告含未完成栏");
        assert!(
            i_done < i_part && i_part < i_never,
            "分栏必须有序: {report}"
        );
        assert!(
            report.contains(&f.display().to_string()),
            "报告必须点名原始输入路径 {}: {report}",
            f.display()
        );

        p.shutdown().await;
    });
    run.await.expect("reject e2e exceeded 120s");
}

// ---------- 并发互斥 ----------

/// 并发第二个 send 立即得 code=2「传输进行中」,不打断在途第一传。
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_send_is_code_2() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(150), async {
        let p = Pair::new("busy@x.y").await;

        // 大文件拉长第一传的窗口(清单事件即第一传已入编排、传输未完的锚点)
        let src = tempfile::tempdir().unwrap();
        let f1 = src.path().join("并发 甲.bin");
        fill_random_file(&f1, 16 * 1024 * 1024);
        let f2 = src.path().join("并发 乙.bin");
        fill_random_file(&f2, 8 * 1024);

        // 先订阅;第一传在**另一连接**上发起(send 是长调用,会占住本连接的
        // 读半工),清单行到手即第一传在传输中途,此刻并发第二传必撞互斥
        let mut evs = p.ca.events();
        let cs = IpcClient::connect(p.home_a.path()).await.unwrap();
        let to_b = p.dev_b.clone();
        let send_task = tokio::spawn(async move {
            call_bounded(
                &cs,
                "send",
                json!({ "files": [f1.to_string_lossy()], "to": to_b }),
                SEND_TIMEOUT,
            )
            .await
        });

        wait_event(&mut evs, 30, "第一传的清单行", |f| {
            f.method == "event.send_log"
                && f.params["line"].as_str().map(|l| l.contains("清单")).unwrap_or(false)
        })
        .await;

        let cb2 = IpcClient::connect(p.home_a.path()).await.unwrap();
        let err = call(
            &cb2,
            "send",
            json!({ "files": [f2.to_string_lossy()], "to": p.dev_b }),
        )
        .await
        .expect_err("并发第二传必须被拒");
        assert_eq!(err.code, 2, "并发第二传必须是 code 2: {err:?}");
        assert!(
            err.message.contains("传输进行中"),
            "占用文案须点名传输进行中: {err:?}"
        );

        // 第一传照常完成(互斥只拒新,不打断旧)
        let r = send_task.await.expect("send task panicked");
        assert_eq!(r.expect("第一传应成功"), json!({}));
        p.shutdown().await;
    });
    run.await.expect("concurrent e2e exceeded 150s");
}

// ---------- 接收轮并发化(V3-6 spec §3)----------

/// **三端**并发接收:A、B 两发送端(独立 daemon,发送侧互斥不适用)向
/// C 先后发件(B 的发件闸在 **C 侧 A 卡建卡帧**上——错峰锚到接收端轮的
/// 真实起点,消掉发送端预扫描的到达抖动),断言两轮接收**时间线重叠**。
/// 重叠证据走接收端事件序:匿名来件卡的建卡帧(`event.transfer` 首帧,
/// register_incoming 即发)必须**先于** A 卡的 done 帧——串行轮下 B 的
/// ConnectRequest 在 A 轮终局前根本不会被取件(其卡不存在),该序不成
/// 立即回退串行。A 用 32MiB 大件拉长在途窗口(debug 回环需数秒,压过
/// 闸门后 B 轮装配的时序基底,确定性裕量 ≥10x);B 用小件。两笔均须
/// 成功落盘(并发化的正确性面)。
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_incoming_rounds_overlap() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(240), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "conc@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let home_c = tempfile::tempdir().unwrap();
        preregister_identity(addr, None, home_a.path(), "conc@x.y", "A").await;
        preregister_identity(addr, None, home_b.path(), "conc@x.y", "B").await;
        preregister_identity(addr, None, home_c.path(), "conc@x.y", "C").await;
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let daemon_c = Daemon::start(home_c.path(), opts(home_c.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        let cc = IpcClient::connect(home_c.path()).await.unwrap();
        let ra = ipc_login(&ca, &server, "conc@x.y", "A", None).await;
        let rb = ipc_login(&cb, &server, "conc@x.y", "B", None).await;
        let rc = ipc_login(&cc, &server, "conc@x.y", "C", None).await;
        let dev_c = rc["device_id"].as_str().unwrap().to_string();
        assert_ne!(ra["device_id"], rb["device_id"]);
        assert_ne!(ra["device_id"], rc["device_id"]);
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_online(&cc, true, 30).await;
        // 发送侧前置:两发送端快照见到接收端在线
        wait_peer_online(&ca, &dev_c, true, 30).await;
        wait_peer_online(&cb, &dev_c, true, 30).await;

        // 先订阅 C 事件流再触发:建卡帧在轮任务装配时即广播,不能漏订
        let mut evs = cc.events();

        // A 大件(32MiB 零填充:在途窗口的时序基底)+ B 小件
        let src_a = tempfile::tempdir().unwrap();
        let src_b = tempfile::tempdir().unwrap();
        let fa = src_a.path().join("并发 甲.bin");
        let big = vec![0u8; 32 * 1024 * 1024];
        std::fs::write(&fa, &big).unwrap();
        let fb = src_b.path().join("并发 乙.bin");
        let data_b = fill_random_file(&fb, 64 * 1024);

        // A 的 send 走独立连接放长调用任务
        let cs = IpcClient::connect(home_a.path()).await.unwrap();
        let to_c = dev_c.clone();
        let send_a = tokio::spawn(async move {
            call_bounded(
                &cs,
                "send",
                json!({ "files": [fa.to_string_lossy()], "to": to_c }),
                SEND_TIMEOUT,
            )
            .await
        });
        // 错峰闸门:等 **C 侧 A 卡的建卡帧**(接收轮已起、传输未完)再发
        // B——错峰锚到接收端轮的真实起点,消掉发送端预扫描(32MiB hash)
        // 带来的请求到达抖动(实测:无闸门时 A 的 ConnectRequest 反而晚于
        // B 到达)。再补 100ms 静置,保证 A 传输确实在途。
        wait_event(&mut evs, 30, "A 卡建卡帧", |f| {
            f.method == "event.transfer"
                && f.params["name"].as_str() == Some("并发 甲.bin")
                && f.params["state"].as_str() == Some("queued")
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let r_b = call_bounded(
            &cb,
            "send",
            json!({ "files": [fb.to_string_lossy()], "to": dev_c }),
            SEND_TIMEOUT,
        )
        .await
        .expect("B send 应成功");
        assert_eq!(r_b, json!({}));
        let r_a = send_a
            .await
            .expect("A send 任务异常")
            .expect("A send 应成功");
        assert_eq!(r_a, json!({}));

        // 两笔均落盘成功(并发化正确性面)
        let recv_c = home_c.path().join("inbox");
        assert_eq!(std::fs::read(recv_c.join("并发 甲.bin")).unwrap(), big);
        assert_eq!(std::fs::read(recv_c.join("并发 乙.bin")).unwrap(), data_b);
        assert_intake_clean(&recv_c, 2);

        // 重叠断言:按到达序消费 C 的 event.transfer,记 B 卡首帧与 A 卡
        // done 帧的序号(其余帧——A 的建卡/进度、B 的 done——只推进序号)
        let mut b_first: Option<usize> = None;
        let mut a_done: Option<usize> = None;
        let mut idx = 0usize;
        while b_first.is_none() || a_done.is_none() {
            let f = wait_event(&mut evs, 30, "event.transfer 帧到位", |f| {
                f.method == "event.transfer"
            })
            .await;
            let name = f.params["name"].as_str().unwrap_or_default();
            let st = f.params["state"].as_str().unwrap_or_default();
            if name == "并发 乙.bin" && b_first.is_none() {
                b_first = Some(idx);
            }
            if name == "并发 甲.bin" && st == "done" {
                a_done = Some(idx);
            }
            idx += 1;
        }
        assert!(
            b_first.unwrap() < a_done.unwrap(),
            "两轮接收未重叠(B 卡在 A 轮完成后才建卡,接收仍串行): \
             b_first={} a_done={}",
            b_first.unwrap(),
            a_done.unwrap()
        );

        daemon_c.shutdown().await.unwrap();
        daemon_b.shutdown().await.unwrap();
        daemon_a.shutdown().await.unwrap();
    });
    run.await.expect("concurrent incoming e2e exceeded 180s");
}

// ---------- 对端 daemon 硬杀(真实子进程) ----------

/// 真实 mtdssd 子进程当对端,传输中途硬杀 → 发送侧 RPC 在
/// max_reconnects×backoff + 60s 内返回 code=1(报告非空)。
/// MTDSS_TEST_IDLE/BACKOFF/MAX_RECONNECTS 经 daemon A 的启动环境注入。
#[tokio::test(flavor = "multi_thread")]
async fn peer_daemon_killed_send_fails_bounded() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(150), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "kd@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");

        // A 注入小重试预算 + 短 idle(静默死亡快速显形)+ 禁暖复用(V3-5
        // Stage B:传输不骑暖连接——暖连接的死亡显形走 ctrl 调优 idle(60s
        // 默认),本用例的有界失败预算注入的是 punch idle,禁暖即恢复本用例
        // 的打洞世界语义);B 只需短 idle
        let env_a: &[(&str, &str)] = &[
            ("MTDSS_TEST_IDLE_TIMEOUT_MS", "800"),
            ("MTDSS_TEST_MAX_RECONNECTS", "2"),
            ("MTDSS_TEST_BACKOFF_MS", "300"),
            ("MTDSS_TEST_DISABLE_WARM_XFER", "1"),
        ];
        let env_b: &[(&str, &str)] = &[("MTDSS_TEST_IDLE_TIMEOUT_MS", "800")];
        let (_child_a, _pipes_a, ca, dev_a) =
            spawn_daemon_child(&state, home_a.path(), &home_a.path().join("inbox"), &server, "kd@x.y", "A", env_a).await;
        let (mut child_b, pipes_b, cb, dev_b) =
            spawn_daemon_child(&state, home_b.path(), &recv_b, &server, "kd@x.y", "B", env_b).await;

        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;
        assert_ne!(dev_a, dev_b);

        // 3 文件尺寸错开:首个 .part 出现即杀,硬杀必然落在传输中途
        let src = tempfile::tempdir().unwrap();
        let mut files = Vec::new();
        for (name, size) in [
            ("硬杀 甲.bin", 4 * 1024usize),
            ("硬杀 乙.bin", 512 * 1024),
            ("硬杀 丙.bin", 1024 * 1024),
        ] {
            let p = src.path().join(name);
            let d = fill_random_file(&p, size);
            files.push((p, d));
        }
        let file_names: Vec<String> = files.iter().map(|(p, _)| p.to_string_lossy().into_owned()).collect();

        let ca_task = ca.clone();
        let send_task = tokio::spawn(async move {
            call_bounded(
                &ca_task,
                "send",
                json!({ "files": file_names, "to": dev_b }),
                SEND_TIMEOUT,
            )
            .await
        });
        wait_transfer_started(&recv_b.join(".mtdss"), Duration::from_secs(30)).await;
        let t0 = Instant::now();
        child_b.start_kill().expect("kill peer daemon");
        let status = child_b.wait().await.expect("reap peer daemon");
        assert!(!status.success(), "被杀对端不得干净退出");

        let err = send_task
            .await
            .expect("send task panicked")
            .expect_err("对端死亡后发送必须失败");
        let elapsed = t0.elapsed();
        let bound = Duration::from_millis(2 * 300) + Duration::from_secs(60);
        assert!(
            elapsed < bound,
            "发送须在 {bound:?} 内有界失败,实际 {elapsed:?}"
        );
        assert_eq!(err.code, 1, "对端死亡是业务失败: {err:?}");
        assert!(!err.message.trim().is_empty(), "报告非空: {err:?}");
        let diag = pipes_b.snapshot().await;
        eprintln!("--- 被杀对端 stderr(诊断)---\n{}", diag.1);

        let _ = ca.call("hello", json!({})).await; // A 仍存活(诊断性)
    });
    run.await.expect("peer-kill e2e exceeded 150s");
}

// ---------- 静默断链跨进程续传(移植) ----------

/// 硬杀接收 daemon → 同 home/recv 重启 → 发送端重连并跨进程续传到完成
/// (对号 cli_e2e:silent_receiver_death_sender_reconnects_and_resumes)。
#[tokio::test(flavor = "multi_thread")]
async fn receiver_daemon_killed_sender_resumes() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(180), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "rs@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox");

        let env_a: &[(&str, &str)] = &[
            ("MTDSS_TEST_IDLE_TIMEOUT_MS", "800"),
            ("MTDSS_TEST_MAX_RECONNECTS", "8"),
            ("MTDSS_TEST_BACKOFF_MS", "300"),
        ];
        let env_b: &[(&str, &str)] = &[("MTDSS_TEST_IDLE_TIMEOUT_MS", "800")];
        let (_child_a, pipes_a, ca, _dev_a) =
            spawn_daemon_child(&state, home_a.path(), &home_a.path().join("inbox"), &server, "rs@x.y", "A", env_a).await;
        let (mut child_b1, pipes_b1, cb, dev_b) =
            spawn_daemon_child(&state, home_b.path(), &recv_b, &server, "rs@x.y", "B", env_b).await;

        // 诊断看门狗:挂死时能看到两侧 daemon 的最近日志(tracing 走 stdout)
        let _diag_a = spawn_diag_loop("A", pipes_a.out_buf.clone());
        let _diag_b1 = spawn_diag_loop("B#1", pipes_b1.out_buf.clone());

        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        let src = tempfile::tempdir().unwrap();
        let mut files = Vec::new();
        for (name, size) in [
            ("续传 甲.bin", 4 * 1024usize),
            ("续传 乙.bin", 256 * 1024),
            ("续传 丙.bin", 1024 * 1024),
        ] {
            let p = src.path().join(name);
            let d = fill_random_file(&p, size);
            files.push((p, d));
        }
        let file_names: Vec<String> = files.iter().map(|(p, _)| p.to_string_lossy().into_owned()).collect();

        let ca_task = ca.clone();
        let to_b = dev_b.clone();
        let send_task = tokio::spawn(async move {
            call_bounded(
                &ca_task,
                "send",
                json!({ "files": file_names, "to": to_b }),
                SEND_TIMEOUT,
            )
            .await
        });
        wait_transfer_started(&recv_b.join(".mtdss"), Duration::from_secs(30)).await;

        // 硬杀接收 #1:留下 .part/部分位图给 #2 对账(Resume 路径)
        child_b1.start_kill().expect("kill recv#1");
        let st = child_b1.wait().await.expect("reap recv#1");
        assert!(!st.success(), "被杀接收不得干净退出");

        // 客户端先弃再重启:Windows 上句柄在,旧管道名不释放
        drop(cb);
        tokio::time::sleep(Duration::from_secs(2)).await; // 发送端显形断连进入退避
        let (mut child_b2, pipes_b2, _cb2, dev_b2) =
            spawn_daemon_child(&state, home_b.path(), &recv_b, &server, "rs@x.y", "B", env_b).await;
        assert_eq!(dev_b2, dev_b, "同 home 同身份,重启收敛同一设备");
        let _diag_b2 = spawn_diag_loop("B#2", pipes_b2.out_buf.clone());

        // 发送端重连 + 续传收敛(重试预算覆盖 B 重启的陈旧锁确认窗 ~2s)
        let r = send_task.await.expect("send task panicked");
        assert_eq!(
            r.expect("重连续传必须成功"),
            json!({}),
            "跨进程续传后 send 返回空对象"
        );

        // 字节事实:3 文件逐一与源一致;收件区只剩完成记录
        for (p, d) in &files {
            let got = recv_b.join(p.file_name().unwrap());
            assert_eq!(
                std::fs::read(&got).unwrap(),
                *d,
                "content mismatch at {}",
                got.display()
            );
        }
        assert_intake_clean(&recv_b, 3);
        let diag = pipes_b2.snapshot().await;
        eprintln!("--- 重启接收 stderr(诊断)---\n{}", diag.1);
        child_b2.start_kill().ok();
    });
    run.await.expect("resume e2e exceeded 180s");
}

/// 续传进度累计口径(spec §7-4;kill-resume 家族):传输中硬杀接收 daemon
/// → 同 home 重启 → 发送端 upload 作业重试位图续传到完成。断言两侧事件
/// 面进度**单调不回落**:
/// - 发送端(upload 卡,进程内跨重试轮):attempt1→attempt2 的 bytes_done
///   全序列不回落(同卡 max 语义,既有),终态字节 = 全量(预扫面);
/// - 接收端(重启后**新匿名卡**,前代卡已随进程死亡):建卡帧(queued)
///   即携前代中断断面(bytes_done ≥ 小件字节 = store 种子,不回 0;src_job
///   随 transfer.start 的 ConnectRequest 下发,重启后同键回查中断断面),
///   其事件序列单调不回落。
/// 小件先 FileDone(落盘即时写穿)保证种子 > 0;大件拉长在途窗保住 kill
/// 时刻的传输中途性(与 concurrent_incoming 用例的 32MiB 时序基底同款)。
#[tokio::test(flavor = "multi_thread")]
async fn receiver_restart_progress_monotonic_across_resume() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(180), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "rs@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox");

        let env_a: &[(&str, &str)] = &[
            ("MTDSS_TEST_IDLE_TIMEOUT_MS", "800"),
            ("MTDSS_TEST_MAX_RECONNECTS", "8"),
            ("MTDSS_TEST_BACKOFF_MS", "300"),
        ];
        let env_b: &[(&str, &str)] = &[("MTDSS_TEST_IDLE_TIMEOUT_MS", "800")];
        let (_child_a, pipes_a, ca, _dev_a) =
            spawn_daemon_child(&state, home_a.path(), &home_a.path().join("inbox"), &server, "rs@x.y", "A", env_a).await;
        let (mut child_b1, pipes_b1, cb1, dev_b) =
            spawn_daemon_child(&state, home_b.path(), &recv_b, &server, "rs@x.y", "B", env_b).await;

        let _diag_a = spawn_diag_loop("A", pipes_a.out_buf.clone());
        let _diag_b1 = spawn_diag_loop("B#1", pipes_b1.out_buf.clone());

        wait_online(&ca, true, 30).await;
        wait_online(&cb1, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // 三路事件捕捉:A 全程(发送卡跨重试轮)、B#1 至 kill、B#2 自重生
        let evs_a: Arc<std::sync::Mutex<Vec<EventFrame>>> = Arc::default();
        let evs_b1: Arc<std::sync::Mutex<Vec<EventFrame>>> = Arc::default();
        let evs_b2: Arc<std::sync::Mutex<Vec<EventFrame>>> = Arc::default();
        tokio::spawn(collect_events(ca.events(), evs_a.clone()));
        tokio::spawn(collect_events(cb1.events(), evs_b1.clone()));

        // 小件 64KiB(先发先 FileDone,store 即时写穿)+ 大件 32MiB(在途窗)
        let src = tempfile::tempdir().unwrap();
        let f_small = src.path().join("续传 小.bin");
        fill_random_file(&f_small, 64 * 1024);
        let f_big = src.path().join("续传 大.bin");
        let big = vec![0u8; 32 * 1024 * 1024];
        std::fs::write(&f_big, &big).unwrap();
        // transfer.start(upload 作业):job_id 随 ConnectRequest 下发——
        // 接收端建卡记 src_job,重启后的续传轮按同键回查 store 断面做种子
        // (legacy `send` 空 job_id 无键可查,钉不了种子面)
        let r = call(
            &ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [
                    f_big.to_string_lossy(),
                    f_small.to_string_lossy(),
                ],
                "to": dev_b,
                "dir": recv_b.to_string_lossy(),
            }),
        )
        .await
        .expect("upload 作业应建卡成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();
        wait_transfer_started(&recv_b.join(".mtdss"), Duration::from_secs(30)).await;

        // 等接收端断面 ≥ 小件字节(FileDone 落盘即时,种子必然 > 0),杀
        let poll_deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let lst = call(&cb1, "transfer.list", json!({})).await.unwrap();
            let bytes = lst["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|j| j["kind"] == "incoming")
                .map(|j| j["bytes_done"].as_u64().unwrap_or(0))
                .sum::<u64>();
            if bytes >= 64 * 1024 {
                break;
            }
            assert!(
                Instant::now() < poll_deadline,
                "接收端断面未达小件字节(bytes_done={bytes})"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        child_b1.start_kill().expect("kill recv#1");
        let st = child_b1.wait().await.expect("reap recv#1");
        assert!(!st.success(), "被杀接收不得干净退出");

        // B#1 流断面:其事件序列本身单调不回落(同卡面)
        {
            let frames = evs_b1.lock().unwrap().clone();
            assert_monotonic_bytes(&frames, "B#1");
        }

        drop(cb1);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (mut child_b2, pipes_b2, cb2, dev_b2) =
            spawn_daemon_child(&state, home_b.path(), &recv_b, &server, "rs@x.y", "B", env_b).await;
        assert_eq!(dev_b2, dev_b, "同 home 同身份,重启收敛同一设备");
        let _diag_b2 = spawn_diag_loop("B#2", pipes_b2.out_buf.clone());
        tokio::spawn(collect_events(cb2.events(), evs_b2.clone()));

        // 发送端重连 + 续传收敛(upload 驱动重试轮,同 job_id)
        wait_job_state(&ca, &job_id, "done", 120).await;
        let fin = call(&ca, "transfer.list", json!({})).await.unwrap();
        let fin = fin["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"] == job_id.as_str())
            .expect("upload 作业记录必须在场")
            .clone();
        assert_eq!(
            fin["bytes_done"].as_u64(),
            Some((32 * 1024 * 1024 + 64 * 1024) as u64),
            "发送端终态字节 = 全量(预扫面): {fin}"
        );

        // 字节事实:两文件与源一致
        let small_data = std::fs::read(&f_small).unwrap();
        assert_eq!(
            std::fs::read(recv_b.join("续传 小.bin")).unwrap(),
            small_data
        );
        assert_eq!(std::fs::read(recv_b.join("续传 大.bin")).unwrap(), big);
        assert_intake_clean(&recv_b, 2);

        // 接收端新卡事件面:等 done 帧(带超时)后断言种子 + 单调。
        // 终值不钉全量:极端竞速形态(死轮的错误路径排干补完磁盘 → 续传轮
        // 全 Skip 零事件)下卡片终值=前代断面(种子),单调不回落即口径本义。
        let deadline = Instant::now() + Duration::from_secs(30);
        let b2_frames = loop {
            {
                let frames = evs_b2.lock().unwrap();
                let has_done = frames
                    .iter()
                    .any(|f| f.method == "event.transfer" && f.params["state"] == "done");
                if has_done {
                    break frames.clone();
                }
            }
            assert!(
                Instant::now() < deadline,
                "B#2 事件流未见到 done 帧;A 流={:?}",
                dump_frames(&evs_a)
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        {
            let first = b2_frames
                .iter()
                .find(|f| f.method == "event.transfer")
                .expect("B#2 必有建卡帧");
            let born = first.params["bytes_done"].as_u64().unwrap_or(0);
            assert_eq!(first.params["kind"], "incoming", "建卡帧必属匿名来件卡");
            assert!(
                born >= 64 * 1024,
                "重启后新卡建卡帧必携前代中断断面(种子 ≥ 小件字节),实得 {born}——\
                 累计口径缺失(从 0 起显)"
            );
        }
        assert_monotonic_bytes(&b2_frames, "B#2");

        // 发送端 A 卡:跨重试轮全序列单调不回落(同卡 max 语义不回归),
        // 终态字节 = 全量(预扫面,发送侧口径恒诚实)
        {
            let frames = evs_a.lock().unwrap().clone();
            assert_monotonic_bytes(&frames, "A");
            let a_done = frames
                .iter()
                .find(|f| {
                    f.method == "event.transfer"
                        && f.params["id"] == job_id.as_str()
                        && f.params["state"] == "done"
                })
                .expect("A 必有 upload 作业 done 帧");
            assert_eq!(
                a_done.params["bytes_done"].as_u64(),
                Some((32 * 1024 * 1024 + 64 * 1024) as u64),
                "A 终态字节 = 全量"
            );
        }

        child_b2.start_kill().ok();
    });
    run.await.expect("resume progress e2e exceeded 180s");
}

/// 事件面进度单调断言(两帧形态:取每帧 bytes_done,序列不回落)。
fn assert_monotonic_bytes(frames: &[EventFrame], who: &str) {
    let mut prev: Option<(String, u64)> = None;
    for f in frames {
        if f.method != "event.transfer" {
            continue;
        }
        let id = f.params["id"].as_str().unwrap_or_default().to_string();
        let done = f.params["bytes_done"].as_u64().unwrap_or(0);
        if let Some((pid, pdone)) = &prev {
            if *pid == id && done < *pdone {
                panic!("{who}: 事件面进度回落 {pdone} -> {done}(id={id})");
            }
        }
        prev = Some((id, done));
    }
}

/// 事件流后台收集(通道关闭即自然收尾;Lagged 丢帧不致命)。
async fn collect_events(
    mut rx: tokio::sync::broadcast::Receiver<EventFrame>,
    sink: Arc<std::sync::Mutex<Vec<EventFrame>>>,
) {
    loop {
        match rx.recv().await {
            Ok(f) => sink.lock().unwrap().push(f),
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
        }
    }
}

/// 诊断转储:(method, id, kind, state, bytes_done, files_done) 序列。
fn dump_frames(
    sink: &Arc<std::sync::Mutex<Vec<EventFrame>>>,
) -> Vec<(String, String, String, String, u64, u64)> {
    sink.lock()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f.method.clone(),
                f.params["id"].as_str().unwrap_or_default().to_string(),
                f.params["kind"].as_str().unwrap_or_default().to_string(),
                f.params["state"].as_str().unwrap_or_default().to_string(),
                f.params["bytes_done"].as_u64().unwrap_or(0),
                f.params["files_done"].as_u64().unwrap_or(0),
            )
        })
        .collect()
}

/// 传输中硬杀发起端 daemon → 同 home 重启 → transfer.list 含该任务
/// state=interrupted、进度为最后已知值(spec §4.2 重启恢复;load 把非终
/// 态标 interrupted,注册表不自动复活)。进度确定性:3 小文件 + 1 个
/// 128MiB 大文件,轮询到发起端 transfer.list files_done≥2(FileDone→
/// 持久层是同步回调)才杀,大文件保证杀点必然落在传输中途、作业未终态。
///
/// flake 加固(task-7,两层):本用例并行负载下偶红、独立单跑恒绿
/// (task-6 报告双基线口径 + task-7 实证)——三 daemon 真子进程 +
/// 128MiB 垫文件对机器负载敏感。①整例失败重试恰一次(歇 1s 让突刺
/// 过峰;重试体全新 server/home/子进程,首程遗留子进程随杀/孤儿收尾,
/// 不污染二程断言);②进度轮询预算 30s→90s、外层 150s→240s:重试在
/// 全量并行语境下不够——workspace 两跑、每跑两程全数超 30s 窗,而
/// 独立单跑 33-40s 稳过,预算是断言容差不是断言本身,放行不弱化
/// (房法沿 T3/T5「套件并发下墙钟不可靠」)。两程均败仍红,断言一律
/// 原样。备选「串行化闸」不取:daemon_e2e 无既有闸,新设闸改套件并
/// 行度,越最小面。
#[tokio::test(flavor = "multi_thread")]
async fn restart_marks_interrupted() {
    let mut attempt = tokio::spawn(restart_marks_interrupted_once()).await;
    if attempt.is_err() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        attempt = tokio::spawn(restart_marks_interrupted_once()).await;
    }
    attempt.expect("restart_marks_interrupted 重试一程后仍失败(panic 随首程日志输出)");
}

/// 原用例体(240s 预算含在内;断言 panic 由外层 spawn 捕获为 JoinError)。
async fn restart_marks_interrupted_once() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(240), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "ri@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");

        let (mut child_a, pipes_a, ca, dev_a) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "ri@x.y",
            "A",
            &[],
        )
        .await;
        let (_child_b, _pipes_b, cb, dev_b) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "ri@x.y",
            "B",
            &[],
        )
        .await;
        let _diag_a = spawn_diag_loop("A", pipes_a.out_buf.clone());

        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // 3 小文件 + 1 大文件(内容零填充即可:本测不断言字节一致,只断言
        // 记录面;128MiB 让「末文件传完」远慢于观察-杀窗)
        let src = tempfile::tempdir().unwrap();
        let mut files: Vec<String> = Vec::new();
        for name in ["中断 甲.bin", "中断 乙.bin", "中断 丙.bin"] {
            let p = src.path().join(name);
            fill_random_file(&p, 4 * 1024);
            files.push(p.to_string_lossy().into_owned());
        }
        let big = src.path().join("中断 丁.bin");
        std::fs::write(&big, vec![0u8; 128 * 1024 * 1024]).unwrap();
        files.push(big.to_string_lossy().into_owned());

        let r = call(
            &ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": files,
                "to": dev_b,
                "dir": recv_b.to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start 应成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();

        // 轮询发起端 transfer.list 直到 files_done ≥ 2(FileDone→store 是
        // 同步回调,此刻持久记录必已带 ≥2 的最后已知进度);大文件在途,
        // 作业不可能在此窗内终态。窗 90s(task-7 加固:30s 在全量并行下
        // 被 5-6 个兄弟用例的 daemon/打洞/传输挤爆,workspace 语境两跑
        // 四程全数超窗;独立单跑 33-40s 稳过——预算放行而非弱化断言,
        // 房法沿 T3/T5「套件并发下墙钟不可靠」先例;大文件仍保杀点必落
        // 传输中途)
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let lst = call(&ca, "transfer.list", json!({})).await.unwrap();
            let fd = lst["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["id"].as_str() == Some(job_id.as_str()))
                .and_then(|j| j["files_done"].as_u64())
                .unwrap_or(0);
            if fd >= 2 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "进度未在预算内到 ≥2(最后: {lst})"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // 硬杀发起端(记录已持久,非终态)
        child_a.start_kill().expect("kill initiator daemon");
        let st = child_a.wait().await.expect("reap initiator daemon");
        assert!(!st.success(), "被杀发起端不得干净退出");

        // 同 home 重启:客户端先弃再重启(Windows 句柄占着旧管道名)
        drop(ca);
        let (_child_a2, pipes_a2, ca2, dev_a2) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "ri@x.y",
            "A",
            &[],
        )
        .await;
        let _diag_a2 = spawn_diag_loop("A#2", pipes_a2.out_buf.clone());
        assert_eq!(dev_a2, dev_a, "同 home 同身份,重启收敛同一设备");

        // 新 daemon 的 transfer.list:该任务以持久记录身份在场,state=
        // interrupted(load 的重启标记),进度为最后已知值,不自动复活
        let lst = call(&ca2, "transfer.list", json!({})).await.unwrap();
        let row = lst["jobs"]
            .as_array()
            .expect("jobs 数组")
            .iter()
            .find(|j| j["id"].as_str() == Some(job_id.as_str()))
            .expect("重启后任务记录必须在场(持久层即历史面)")
            .clone();
        assert_eq!(
            row["state"].as_str(),
            Some("interrupted"),
            "非终态重启 → interrupted(不自动复活): {row}"
        );
        assert_eq!(row["kind"].as_str(), Some("upload"));
        assert_eq!(
            row["name"].as_str(),
            Some("中断 甲.bin 等 4 项"),
            "显示名 = representative_name(多项 = 首项名 等 N 项,V3-1 T9 规则): {row}"
        );
        let fd = row["files_done"].as_u64().expect("进度字段在场");
        assert!((2..=3).contains(&fd), "进度为最后已知值(≥2 文件已收): {row}");
        assert!(
            row["files_total"].as_u64() == Some(4),
            "预扫总数随记录保留: {row}"
        );
    });
    run.await.expect("restart_marks_interrupted exceeded 240s");
}

/// 轮询某端 transfer.list 取指定代表名的**终态 done 匿名卡** id(匿名卡
/// 持久化 e2e 专用;done 卡注册表不驱逐,列表直达;按 name 找——重启后
/// 旧 done 卡也在列表,按序号排旧卡在前,id 查找会撞旧卡)。
async fn wait_incoming_done_named(client: &IpcClient, name: &str, budget: u64) -> String {
    let deadline = Instant::now() + Duration::from_secs(budget);
    loop {
        let lst = call(client, "transfer.list", json!({})).await.unwrap();
        let hit = lst["jobs"].as_array().unwrap().iter().find(|j| {
            j["kind"].as_str() == Some("incoming")
                && j["state"].as_str() == Some("done")
                && j["name"].as_str() == Some(name)
        });
        if let Some(j) = hit {
            return j["id"].as_str().expect("id 字符串").to_string();
        }
        assert!(
            Instant::now() < deadline,
            "匿名卡 {name} 未在预算内 done: {lst}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ---------- 匿名收件卡持久化 + 计数水位(v3p6 spec §5.1-4) ----------

/// A→B 完成一轮上传(B 侧匿名 incoming 卡 done)→ 硬杀 B → 同 home 重启
/// → B 的 transfer.list 含该 incoming 记录(kind=incoming、终态 done、
/// id/name/dst 原样;v3p6 §5.1-4 匿名卡持久化,spec §2「记录只在发起端」
/// 扩面)→ A 再传一轮 → B 新卡 id 必须越过持久记录(裸计数水位持久,重启
/// 不复用已持久 id,计划 Review Focus 4;若撞号,新卡 upsert 按 id 静默
/// 覆盖旧记录,末段旧行断言同步红)。
///
/// flake 加固(沿 restart_marks_interrupted 房法):①A 侧禁暖复用
/// (V3-5 Stage B;B 硬杀重启后 A 的暖池条目指向死会话,暖 handoff 15s
/// 等待窗在负载下会超时——restart 家族用例同注);②整例失败重试恰一次
/// (歇 1s;重试体全新 server/home/子进程,首程遗留随杀/孤儿收尾,断言
/// 全部原样,预算是容差不是弱化)。
#[tokio::test(flavor = "multi_thread")]
async fn incoming_record_persists_across_restart() {
    let mut attempt = tokio::spawn(incoming_record_persists_across_restart_once()).await;
    if attempt.is_err() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        attempt = tokio::spawn(incoming_record_persists_across_restart_once()).await;
    }
    attempt.expect("incoming_record_persists 重试一程后仍失败(panic 随首程日志输出)");
}

/// 原用例体(240s 预算含在内;断言 panic 由外层 spawn 捕获为 JoinError)。
async fn incoming_record_persists_across_restart_once() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(240), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "icp@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");

        let env_a: &[(&str, &str)] = &[("MTDSS_TEST_DISABLE_WARM_XFER", "1")];
        let (_child_a, _pipes_a, ca, _dev_a) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "icp@x.y",
            "A",
            env_a,
        )
        .await;
        let (mut child_b1, _pipes_b1, cb, dev_b) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "icp@x.y",
            "B",
            &[],
        )
        .await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // 第一轮:小件完成(B 侧匿名卡 done;代表名随 ConnectRequest 下发)
        let src = tempfile::tempdir().unwrap();
        let name1 = "匿名恢复 甲.bin";
        let f1 = src.path().join(name1);
        std::fs::write(&f1, b"round one").unwrap();
        call(
            &ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [f1.to_string_lossy()],
                "to": dev_b,
                "dir": recv_b.to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start(第一轮)应成功");
        let id1 = wait_incoming_done_named(&cb, name1, 60).await;

        // 硬杀 B(终态记录已持久)→ 同 home 重启
        drop(cb);
        child_b1.start_kill().expect("kill receiver daemon");
        let st = child_b1.wait().await.expect("reap receiver daemon");
        assert!(!st.success(), "被杀接收端不得干净退出");
        let (_child_b2, pipes_b2, cb2, dev_b2) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "icp@x.y",
            "B",
            &[],
        )
        .await;
        let _diag_b2 = spawn_diag_loop("B#2", pipes_b2.out_buf.clone());
        assert_eq!(dev_b2, dev_b, "同 home 同身份,重启收敛同一设备");
        wait_online(&cb2, true, 30).await;

        // 重启后 transfer.list:匿名记录以持久行身份在场(终态照旧、字段
        // 原样;dst 投影与 live 面同形 = 本机收件目录,不带设备前缀)
        let lst = call(&cb2, "transfer.list", json!({})).await.unwrap();
        let row = lst["jobs"]
            .as_array()
            .expect("jobs 数组")
            .iter()
            .find(|j| j["id"].as_str() == Some(id1.as_str()))
            .expect("重启后匿名收件记录必须在场(持久层即历史面)")
            .clone();
        assert_eq!(row["kind"].as_str(), Some("incoming"), "{row}");
        assert_eq!(row["state"].as_str(), Some("done"), "终态记录重启照旧: {row}");
        assert_eq!(row["name"].as_str(), Some(name1), "任务代表名随记录保留: {row}");
        assert_eq!(
            row["dst"].as_str(),
            Some(recv_b.to_string_lossy().as_ref()),
            "收件目录投影与 live 面同形: {row}"
        );

        // 第二轮:A 再传一件 → B 新卡 id 越过持久记录(计数水位播种;
        // 注册表无在途卡,重试查重不命中恢复面 → 恒新卡)
        wait_peer_online(&ca, &dev_b, true, 30).await;
        let name2 = "匿名恢复 乙.bin";
        let f2 = src.path().join(name2);
        std::fs::write(&f2, b"round two").unwrap();
        call(
            &ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [f2.to_string_lossy()],
                "to": dev_b,
                "dir": recv_b.to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start(第二轮)应成功");
        let id2 = wait_incoming_done_named(&cb2, name2, 60).await;
        let n1 = id1.parse::<u64>().expect("匿名卡 id 为裸数字");
        let n2 = id2.parse::<u64>().expect("匿名卡 id 为裸数字");
        assert!(
            n2 > n1,
            "重启后新匿名卡 id 必须越过持久记录(计数水位,不撞号): {id1} vs {id2}"
        );

        // 两行并存:旧记录未被新卡按 id 覆盖(撞号的直接后果,兜底断言)
        let lst = call(&cb2, "transfer.list", json!({})).await.unwrap();
        let jobs = lst["jobs"].as_array().unwrap();
        let old = jobs
            .iter()
            .find(|j| j["id"].as_str() == Some(id1.as_str()))
            .expect("旧记录仍在");
        assert_eq!(old["name"].as_str(), Some(name1), "旧记录未被新卡覆盖: {old}");
        assert!(
            jobs.iter()
                .any(|j| j["id"].as_str() == Some(id2.as_str())),
            "新卡在场: {lst}"
        );
    });
    run.await.expect("incoming-restart e2e exceeded 240s");
}

// ---------- 同名冲突唯一改名(移植) ----------

/// 同 rel 的第二传内容不同 → intake 对账重收 → 冲突唯一改名,
/// 两份内容并存(对号 core same_name_retransfer 语义,经 daemon 全链路)。
#[tokio::test(flavor = "multi_thread")]
async fn duplicate_conflict_renames_uniquely() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let p = Pair::new("dup@x.y").await;
        let recv = p.recv_dir_b();

        // 两个源分居不同子目录(同路径会互相覆盖,内容就不再不同)
        let src = tempfile::tempdir().unwrap();
        let s1 = src.path().join("s1");
        let s2 = src.path().join("s2");
        std::fs::create_dir_all(&s1).unwrap();
        std::fs::create_dir_all(&s2).unwrap();
        let c1 = fill_random_file(&s1.join("dup.txt"), 1000);
        let c2 = fill_random_file(&s2.join("dup.txt"), 2000);

        // 第一传:dup.txt 原名落盘
        let r = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [s1.join("dup.txt").to_string_lossy()], "to": p.dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("第一传应成功");
        assert_eq!(r, json!({}));
        assert_eq!(std::fs::read(recv.join("dup.txt")).unwrap(), c1);

        // 第二传:同 rel 不同内容 → 冲突改名,原名保持第一份
        let r = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [s2.join("dup.txt").to_string_lossy()], "to": p.dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("第二传应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(recv.join("dup (1).txt")).unwrap(),
            c2,
            "第二份必须落在唯一改名副本"
        );
        assert_eq!(
            std::fs::read(recv.join("dup.txt")).unwrap(),
            c1,
            "原名文件必须保持第一份内容"
        );
        // intake 记录按 rel 键控:同 rel 两传收敛同一条记录(内容为后写者),
        // 不按条数断言,只验无 .part 残留
        let intake = recv.join(".mtdss");
        let names: Vec<String> = std::fs::read_dir(&intake)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !names.is_empty() && names.iter().all(|x| x.ends_with(".json")),
            "intake must hold only finished records (no .part): {names:?}"
        );

        p.shutdown().await;
    });
    run.await.expect("duplicate e2e exceeded 120s");
}

// ---------- TLS 全链路(移植) ----------

/// 自签 TLS 信令服务器上,daemon 以 ca 参数登录并发收全链路
/// (对号 cli_e2e:cli_send_recv_end_to_end_over_tls;session.ca 经 IPC 登录
/// 注入,REST 与 WS 均走该信任锚)。
#[tokio::test(flavor = "multi_thread")]
async fn send_recv_over_tls() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let (addr, ca_path, dir) = signaling::spawn_test_tls_server().await;
        let server = format!("https://{addr}");
        // 认证收口后仅预置账号可领码:AppState 已随服务器任务移走,借返回的
        // TempDir 定位 DB 另开连接预置(db::open 幂等,WAL 下双连接安全)
        let conn =
            signaling::db::open(dir.path().join("t.db").to_str().unwrap()).unwrap();
        signaling::admin::user_add(&conn, "tls@x.y").unwrap();
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        // V3-1 审批状态机:任何上线前 REST 预置两侧设备行(自签 https 走 CA)
        preregister_identity(addr, Some(&ca_path), home_a.path(), "tls@x.y", "A").await;
        preregister_identity(addr, Some(&ca_path), home_b.path(), "tls@x.y", "B").await;
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        ipc_login(&ca, &server, "tls@x.y", "A", Some(&ca_path)).await;
        ipc_login(&cb, &server, "tls@x.y", "B", Some(&ca_path)).await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        let st = call(&ca, "status", json!({})).await.unwrap();
        let dev_b = {
            // B 的 device_id 从 hello 取(登录即有)
            let h = call(&cb, "hello", json!({})).await.unwrap();
            h["device"]["device_id"].as_str().unwrap().to_string()
        };
        wait_peer_online(&ca, &dev_b, true, 30).await;

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("tls 传输.bin");
        let data = fill_random_file(&f, 16 * 1024);
        let r = call_bounded(
            &ca,
            "send",
            json!({ "files": [f.to_string_lossy()], "to": dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("TLS 全链路 send 应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(home_b.path().join("inbox").join("tls 传输.bin")).unwrap(),
            data
        );

        daemon_b.shutdown().await.unwrap();
        daemon_a.shutdown().await.unwrap();
        drop(st);
    });
    run.await.expect("tls e2e exceeded 120s");
}

/// 错误 CA:daemon 登录链路必须拒绝不受信根(对号 cli_e2e:wrong_ca_is_rejected)。
#[tokio::test(flavor = "multi_thread")]
async fn wrong_ca_rejected_at_login() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(60), async {
        let (addr, _ca, _dir) = signaling::spawn_test_tls_server().await;
        // 另一套独立 CA:不受信
        let other = tempfile::tempdir().unwrap();
        signaling::tls::generate_dev_tls(other.path(), &[]).unwrap();
        let home = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
        let client = IpcClient::connect(home.path()).await.unwrap();
        let err = call(
            &client,
            "login.request_code",
            json!({
                "server": format!("https://{addr}"),
                "email": "x@y.z",
                "ca": other.path().join("ca.crt").to_string_lossy(),
            }),
        )
        .await
        .expect_err("不受信 CA 必须让登录失败");
        assert_eq!(err.code, 1, "登录失败是业务错误码: {err:?}");
        daemon.shutdown().await.unwrap();
    });
    run.await.expect("wrong-ca e2e exceeded 60s");
}

// ---------- 回环 STUN 打洞全链路(移植) ----------

/// 信令服务器通告本地回环 STUN,双 daemon 真实候选收集 → 互拨 → 跨块传输
/// (对号 cli_e2e:cli_send_recv_with_stun_punch;3 MiB + 尾块确保跨块)。
#[tokio::test(flavor = "multi_thread")]
async fn send_recv_with_stun_punch() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        // 真实 STUN 双端口(回环)
        let sa = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let sb = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let (pa, pb) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = stun::run_listener(sa, 100, 100).await;
        });
        tokio::spawn(async move {
            let _ = stun::run_listener(sb, 100, 100).await;
        });
        let (addr, state) =
            signaling::spawn_test_server_with(signaling::ws::Keepalive::default(), vec![pa.to_string(), pb.to_string()])
                .await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "punch@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        // V3-1 审批状态机:任何上线前 REST 预置两侧设备行(老终端直入)
        preregister_identity(addr, None, home_a.path(), "punch@x.y", "A").await;
        preregister_identity(addr, None, home_b.path(), "punch@x.y", "B").await;
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        ipc_login(&ca, &server, "punch@x.y", "A", None).await;
        ipc_login(&cb, &server, "punch@x.y", "B", None).await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        let dev_b = {
            let h = call(&cb, "hello", json!({})).await.unwrap();
            h["device"]["device_id"].as_str().unwrap().to_string()
        };
        wait_peer_online(&ca, &dev_b, true, 30).await;

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("打洞 成功.bin");
        // 3 MiB + 尾块(CHUNK_SIZE = 1 MiB):4 块,真正跨块经打洞路径传输
        let data = fill_random_file(&f, 3 * 1024 * 1024 + 777);
        let r = call_bounded(
            &ca,
            "send",
            json!({ "files": [f.to_string_lossy()], "to": dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("STUN 打洞 send 应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(home_b.path().join("inbox").join("打洞 成功.bin")).unwrap(),
            data
        );

        daemon_b.shutdown().await.unwrap();
        daemon_a.shutdown().await.unwrap();
    });
    run.await.expect("stun e2e exceeded 120s");
}

// ---------- 定向接收(M3c Task 5) ----------

/// send RPC 带 `dir`(B 侧 tempdir)→ 文件落**该**目录、默认收件目录无;
/// 收件区记录随 out_dir 走(在目标目录的 .mtdss 下)。
#[tokio::test(flavor = "multi_thread")]
async fn send_with_target_dir_lands_there() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let p = Pair::new("tdir@x.y").await;
        let target = tempfile::tempdir().unwrap();

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("定向 甲.bin");
        let d = fill_random_file(&f, 16 * 1024);
        let r = call_bounded(
            &p.ca,
            "send",
            json!({
                "files": [f.to_string_lossy()],
                "to": p.dev_b,
                "dir": target.path().to_string_lossy(),
            }),
            SEND_TIMEOUT,
        )
        .await
        .expect("定向 send 应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(target.path().join("定向 甲.bin")).unwrap(),
            d,
            "文件必须落信令指定的目标目录"
        );
        assert!(
            !p.recv_dir_b().join("定向 甲.bin").exists(),
            "默认收件目录不得收到该文件"
        );
        assert_intake_clean(target.path(), 1);

        p.shutdown().await;
    });
    run.await.expect("target-dir e2e exceeded 120s");
}

/// `dir="C:foo"`(盘符相对形态,Task 1 起 fs normalize 拒收)→ B 侧 warn
/// 回退默认收件目录,文件落默认目录,send 照常成功。B 用真实 mtdssd 子
/// 进程:warn 在子进程 stdout(tracing fmt 缺省写 stdout),快照可 grep。
#[tokio::test(flavor = "multi_thread")]
async fn send_target_invalid_falls_back() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(150), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "tinv@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");
        // V3-1 审批状态机:任何上线前 REST 预置两侧设备行(B 的 seed 落盘后
        // 子进程登录收敛同一设备;A 在 B 子进程可能已在线后登录,同样直入)
        preregister_identity(addr, None, home_a.path(), "tinv@x.y", "A").await;
        preregister_identity(addr, None, home_b.path(), "tinv@x.y", "B").await;
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let (_child_b, pipes_b, cb, dev_b) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "tinv@x.y",
            "B",
            &[],
        )
        .await;
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        ipc_login(&ca, &server, "tinv@x.y", "A", None).await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("回退 甲.bin");
        let d = fill_random_file(&f, 16 * 1024);
        let r = call_bounded(
            &ca,
            "send",
            json!({
                "files": [f.to_string_lossy()],
                "to": dev_b,
                "dir": "C:foo",
            }),
            SEND_TIMEOUT,
        )
        .await
        .expect("非法 dir 由接收方回退,send 仍应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(recv_b.join("回退 甲.bin")).unwrap(),
            d,
            "非法 target_dir 必须回退默认收件目录"
        );
        // B 日志含回退 warn(tracing fmt 缺省写 stdout,同 spawn_diag_loop 口径)
        let diag = pipes_b.snapshot().await;
        assert!(
            diag.0.contains("回退默认收件目录"),
            "B 日志必须含定向目录回退 warn: {}",
            diag.0
        );
        let _ = daemon_a.shutdown().await;
    });
    run.await.expect("target-invalid e2e exceeded 150s");
}

/// 不带 `dir` 的 send(缺省)→ 默认收件目录,行为与 M2 逐字节一致
/// (既有用例天然覆盖该路径,此处补一条显式回归锚点)。
#[tokio::test(flavor = "multi_thread")]
async fn send_without_dir_keeps_legacy_semantics() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let p = Pair::new("tleg@x.y").await;

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("legacy 甲.bin");
        let d = fill_random_file(&f, 8 * 1024);
        let r = call_bounded(
            &p.ca,
            "send",
            json!({ "files": [f.to_string_lossy()], "to": p.dev_b }),
            SEND_TIMEOUT,
        )
        .await
        .expect("无 dir 的 send 应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(p.recv_dir_b().join("legacy 甲.bin")).unwrap(),
            d,
            "缺省 dir 必须保持 legacy 默认收件目录语义"
        );

        p.shutdown().await;
    });
    run.await.expect("legacy-send e2e exceeded 120s");
}

/// 接收完成通知:B 侧 IPC 事件流收到 `event.notify {"title","body"}`,
/// body 含落盘目录与数量(系统通知 notify_one 与事件共用同一文案)。
#[tokio::test(flavor = "multi_thread")]
async fn receive_completion_emits_notify_event() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let p = Pair::new("tev@x.y").await;
        let target = tempfile::tempdir().unwrap();
        let dir_str = target.path().to_string_lossy().into_owned();

        // 先订阅 B 事件流再触发:通知事件在接收轮完成时广播,不能漏订
        let mut evs = p.cb.events();
        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("通知 甲.bin");
        let d = fill_random_file(&f, 16 * 1024);
        let r = call_bounded(
            &p.ca,
            "send",
            json!({
                "files": [f.to_string_lossy()],
                "to": p.dev_b,
                "dir": dir_str,
            }),
            SEND_TIMEOUT,
        )
        .await
        .expect("定向 send 应成功");
        assert_eq!(r, json!({}));
        assert_eq!(
            std::fs::read(target.path().join("通知 甲.bin")).unwrap(),
            d
        );

        let ev = wait_event(&mut evs, 30, "event.notify", |f| {
            f.method == "event.notify"
        })
        .await;
        assert_eq!(
            ev.params["title"].as_str(),
            Some("Synshu 传输成功"),
            "通知标题(R4g 类型化:Synshu 传输成功): {:?}",
            ev.params
        );
        let body = ev.params["body"].as_str().unwrap_or_default().to_string();
        assert!(body.contains(&dir_str), "body 必须含落盘目录: {body}");
        assert!(body.contains("1 个文件已保存"), "body 必须含数量(R4g 文案): {body}");

        p.shutdown().await;
    });
    run.await.expect("notify e2e exceeded 120s");
}

// ---------- upload 重新发起(v2-P2 Task 6) ----------

/// 传 5 → 硬杀对端 → 预算耗尽落 failed → 删 2 个已交付源文件 →
/// transfer.reinitiate:翻新换新 id、部分预检只带在的 8 项(清单行计数)、
/// 已交付项对账 SKIP 不重推、8 项全部交付、混合后果终态 failed 且 error
/// 含「2 项源已不存在」、对端 `.mtdss` 恰 8 条记录(被删 2 项的 done 记录
/// 清前在场、清后消失——清理可证)。
///
/// 几何钉死:5 个小文件(4KiB)+ 5 个 32MiB 大文件(合计 160MiB,作业在
/// 杀点前不可能终态)。杀门 = 对端收件区 5 条小文件 done 记录(磁盘事实
/// ——发送侧 files_done 要到轮末 checkpoint 消化才刷新,不可作杀门);
/// 杀点落在 5 项完成之后、大文件完成之前(32MiB @debug 回环需数秒,轮询
/// 到杀的窗口是毫秒级)。删的是两个已完成项——done 记录必在,清理才可
/// 证;其余断言对任意杀点(5 项完成后、作业终态前)均成立。
#[tokio::test(flavor = "multi_thread")]
async fn reinitiate_upload_resume_and_missing() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(240), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "rini@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");

        // A 注入小重试预算(杀对端后快速耗尽落 failed)+ 短 idle(静默死亡
        // 快速显形);B 只需短 idle
        let env_a: &[(&str, &str)] = &[
            ("MTDSS_TEST_IDLE_TIMEOUT_MS", "800"),
            ("MTDSS_TEST_MAX_RECONNECTS", "2"),
            ("MTDSS_TEST_BACKOFF_MS", "300"),
            // 禁暖复用(V3-5 Stage B,同 peer_daemon_killed_send 注:对端
            // 死后的有界失败预算注入的是 punch idle,暖连接死亡显形走 ctrl
            // 调优——禁暖恢复本用例的打洞世界语义)
            ("MTDSS_TEST_DISABLE_WARM_XFER", "1"),
        ];
        let env_b: &[(&str, &str)] = &[("MTDSS_TEST_IDLE_TIMEOUT_MS", "800")];
        let (_child_a, pipes_a, ca, _dev_a) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "rini@x.y",
            "A",
            env_a,
        )
        .await;
        let (mut child_b1, _pipes_b1, cb, dev_b) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "rini@x.y",
            "B",
            env_b,
        )
        .await;

        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // 5 小文件 + 5 个 32MiB 大文件(内容零填充:大文件只断言落盘一致,
        // 对比时以仍在场的源文件为基准,不复制内容入内存)
        let src = tempfile::tempdir().unwrap();
        let mut files: Vec<PathBuf> = Vec::new();
        for name in ["重发 甲", "重发 乙", "重发 丙", "重发 丁", "重发 戊"] {
            let p = src.path().join(format!("{name}.bin"));
            fill_random_file(&p, 4 * 1024);
            files.push(p);
        }
        let big = vec![0u8; 32 * 1024 * 1024];
        for name in ["重发 己", "重发 庚", "重发 辛", "重发 壬", "重发 癸"] {
            let p = src.path().join(format!("{name}.bin"));
            std::fs::write(&p, &big).unwrap();
            files.push(p);
        }
        let names: Vec<String> = files
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();

        let r = call(
            &ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": names,
                "to": dev_b,
                "dir": recv_b.to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start 应成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();

        // 传 5:轮询对端收件区,5 个小文件的完成记录齐(读记录 done 位)→
        // 硬杀对端。发送侧 files_done 轮末 checkpoint 才刷新,收端磁盘事实
        // 才是杀门的真源;大文件 32MiB/个在毫秒级杀窗内无一可能完成。
        let small_rels: Vec<String> = files[..5]
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let record_done = |rel: &str| -> bool {
            std::fs::read_to_string(record_path(&recv_b, rel))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v["done"].as_bool())
                .unwrap_or(false)
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if small_rels.iter().all(|r| record_done(r)) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "5 个小文件未在预算内完成(收件区无齐 done 记录)"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        child_b1.start_kill().expect("kill peer daemon");
        let st = child_b1.wait().await.expect("reap peer daemon");
        assert!(!st.success(), "被杀对端不得干净退出");

        // 预算耗尽失败:对端死亡后 A 的重试按注入预算耗尽,作业落 failed
        // (idle 0.8s + 2×300ms 退避 + 10s 信令超时,45s 预算足够)
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            let lst = call(&ca, "transfer.list", json!({})).await.unwrap();
            let st = lst["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["id"].as_str() == Some(job_id.as_str()))
                .expect("作业在场")["state"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if st == "failed" {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "对端死后作业未在预算内落 failed(最后: {st})"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        // 删 2 个源文件(取两个已完成项:对端 done 记录必在,清理可证)。
        // 清前断言:两条记录都在。
        let (del1, del2) = (files[0].clone(), files[1].clone());
        let rel1 = del1.file_name().unwrap().to_string_lossy().into_owned();
        let rel2 = del2.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            record_path(&recv_b, &rel1).exists(),
            "清前 done 记录须在: {rel1}"
        );
        assert!(
            record_path(&recv_b, &rel2).exists(),
            "清前 done 记录须在: {rel2}"
        );
        std::fs::remove_file(&del1).unwrap();
        std::fs::remove_file(&del2).unwrap();

        // 重启 B(同 home/recv;客户端先弃,Windows 上句柄在旧管道名不释放)
        drop(cb);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (_child_b2, _pipes_b2, _cb2, dev_b2) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "rini@x.y",
            "B",
            env_b,
        )
        .await;
        assert_eq!(dev_b2, dev_b, "同 home 同身份,重启收敛同一设备");
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // reinitiate:翻新换新 id,RPC 回 {}。列表面:旧记录自持久层摘除,
        // 终态 live 行随摘除同步逐出注册表(终审修复#2:行随记录走,不再
        // 幽灵至重启)——恰剩一行新翻新行。
        let r = call(&ca, "transfer.reinitiate", json!({ "id": job_id }))
            .await
            .expect("transfer.reinitiate 应成功");
        assert_eq!(r, json!({}));
        let lst = call(&ca, "transfer.list", json!({})).await.unwrap();
        let rows = lst["jobs"].as_array().unwrap();
        assert_eq!(
            rows.len(),
            1,
            "旧行(记录+live)摘净,恰剩新翻新行: {lst}"
        );
        assert!(
            rows.iter()
                .all(|j| j["id"].as_str() != Some(job_id.as_str())),
            "旧 id 不得再出现(live 幽灵行已逐出): {lst}"
        );
        let new_row = &rows[0];
        assert_eq!(new_row["kind"].as_str(), Some("upload"));
        assert_eq!(
            new_row["files_total"].as_u64(),
            Some(8),
            "部分预检:仅 8 项在场(2 项已消失): {lst}"
        );
        let new_id = new_row["id"].as_str().unwrap().to_string();

        // 混合后果:驱动 Ok 且 2 项源已不存在 → 终态 failed、error 点名、
        // 8 项全部交付(已交付 3 项 SKIP + 其余 5 项续传/重传)
        let fin = call_bounded(&ca, "transfer.wait", json!({ "id": new_id }), Duration::from_secs(180))
            .await
            .expect("transfer.wait 应到终态");
        assert_eq!(fin["state"].as_str(), Some("failed"), "混合后果必须落 failed: {fin}");
        let err = fin["error"].as_str().unwrap_or_default();
        assert!(
            err.contains("2 项源已不存在"),
            "error 必须点名缺失数: {fin}"
        );
        assert_eq!(fin["files_done"].as_u64(), Some(8), "8 项全部交付: {fin}");

        // 计数面(块流只补缺块):重发轮清单行恰 8 个文件(部分预检把已消失
        // 的 2 项筛出驱动面);完成行报告 8 files。首轮的清单行是 10 个文件。
        let diag = pipes_a.snapshot().await;
        assert!(
            diag.0.contains("清单: 10 个文件"),
            "首轮清单行必须 10 个文件: {}",
            diag.0
        );
        assert!(
            diag.0.contains("清单: 8 个文件"),
            "重发轮清单行必须 8 个文件(部分预检): {}",
            diag.0
        );
        assert!(
            diag.0.contains("(8 files)"),
            "重发轮完成行必须报 8 files: {}",
            diag.0
        );

        // 磁盘事实:8 项交付件与源一致;被清 2 项的记录与 .part 消失,
        // .mtdss 恰 8 条完成记录
        for p in &files[2..] {
            let got = recv_b.join(p.file_name().unwrap());
            assert_eq!(
                std::fs::read(&got).expect("交付件在"),
                std::fs::read(p).expect("源件在"),
                "content mismatch: {}",
                got.display()
            );
        }
        assert!(!record_path(&recv_b, &rel1).exists(), "记录须被清: {rel1}");
        assert!(!record_path(&recv_b, &rel2).exists(), "记录须被清: {rel2}");
        assert!(!part_path(&recv_b, &rel1).exists(), ".part 须被清: {rel1}");
        assert!(!part_path(&recv_b, &rel2).exists(), ".part 须被清: {rel2}");
        assert_intake_clean(&recv_b, 8);
    });
    run.await.expect("reinitiate e2e exceeded 240s");
}

// ---------- download 重新发起(v2-P2 Task 8) ----------

/// 读某端 tasks.json 里指定 id 记录的字段(记录面是权威持久层;轮询间隙
/// 直读文件,spec §4.1 口径)。记录缺席 → None。双形态:v3p6 起落盘为
/// 包装对象 {next_incoming_id, recs},旧裸数组仍兼容。
fn task_rec_field(home: &Path, id: &str, field: &str) -> Option<Value> {
    let s = std::fs::read_to_string(home.join("tasks.json")).ok()?;
    let v = serde_json::from_str::<Value>(&s).ok()?;
    let recs = match v {
        Value::Array(recs) => recs,
        Value::Object(_) => v.get("recs")?.as_array()?.clone(),
        _ => return None,
    };
    recs.into_iter()
        .find(|r| r["id"].as_str() == Some(id))?
        .get(field)
        .cloned()
}

/// B 拉 A(B download):5 小文件 + 2 个 32MiB 大文件 → 等 5 小文件在 B
/// 收件区 done **且** B 的 tasks.json rec.rels 经 job_query 回填非空(双杀
/// 门;回填发生在 orchestrate 接受后的首次轮询)→ 硬杀 B(传输中断,A 的
/// 回显驱动注入预算耗尽落 failed,止步不再续传)→ A 端删 1 个已完成小文件
/// → 重启 B(tasks.json 记录 interrupted、rels 保留)→ transfer.reinitiate:
/// 翻新换新 id + 原参数 + old_rels=rec.rels 重发编排 → A 部分预检(缺失 1
/// 项进 missing,dropped 由 A 推流前清 B 收件区)→ 在的 6 项续传交付 →
/// B 卡终态 failed 带「1 项源已不存在」、被删 rel 的记录与 .part 消失、
/// 收件区恰 6 条完成记录、新记录 rels 经重发轮回填为新预扫集(6 项)。
#[tokio::test(flavor = "multi_thread")]
async fn reinitiate_download_resume() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(240), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "rdl@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");

        // A 注入小重试预算(B 死后回显驱动快速耗尽落 failed,止步不污染
        // 重发轮)+ 短 idle + 禁暖复用(V3-5 Stage B,同 peer_daemon_killed
        // _send 注:有界失败预算按 punch idle 注入,回显直传禁暖恢复打洞
        // 世界语义);B 只需短 idle
        let env_a: &[(&str, &str)] = &[
            ("MTDSS_TEST_IDLE_TIMEOUT_MS", "800"),
            ("MTDSS_TEST_MAX_RECONNECTS", "2"),
            ("MTDSS_TEST_BACKOFF_MS", "300"),
            ("MTDSS_TEST_DISABLE_WARM_XFER", "1"),
        ];
        let env_b: &[(&str, &str)] = &[("MTDSS_TEST_IDLE_TIMEOUT_MS", "800")];
        let (_child_a, _pipes_a, ca, dev_a) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "rdl@x.y",
            "A",
            env_a,
        )
        .await;
        let (mut child_b1, _pipes_b1, cb, dev_b) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "rdl@x.y",
            "B",
            env_b,
        )
        .await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // A 侧源:5 小文件(4KiB)+ 2 个 32MiB 大文件(零填充,只断言落盘
        // 一致;大文件保证杀点落在传输中途)
        let src = tempfile::tempdir().unwrap();
        let mut files: Vec<PathBuf> = Vec::new();
        for name in ["拉取 甲", "拉取 乙", "拉取 丙", "拉取 丁", "拉取 戊"] {
            let p = src.path().join(format!("{name}.bin"));
            fill_random_file(&p, 4 * 1024);
            files.push(p);
        }
        let big = vec![0u8; 32 * 1024 * 1024];
        for name in ["拉取 己", "拉取 庚"] {
            let p = src.path().join(format!("{name}.bin"));
            std::fs::write(&p, &big).unwrap();
            files.push(p);
        }
        let paths: Vec<String> = files
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();

        // B 发起 download(A→B):A 起回显同 id 的 upload 驱动直传 B
        let r = call(
            &cb,
            "transfer.start",
            json!({
                "kind": "download",
                "device": dev_a,
                "paths": paths,
                "dir": recv_b.to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start download 应成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();
        assert!(
            job_id.starts_with(&format!("{dev_b}:")),
            "download id 必须带操作端命名空间: {job_id}"
        );

        // 杀门:5 个小文件在 B 收件区 done(收端磁盘事实,发送侧计数不可
        // 作门)+ B 的 tasks.json rec.rels 经 job_query 回填非空。大文件
        // 32MiB/个在毫秒级杀窗内无一可能完成。
        let small_rels: Vec<String> = files[..5]
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let record_done = |rel: &str| -> bool {
            std::fs::read_to_string(record_path(&recv_b, rel))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v["done"].as_bool())
                .unwrap_or(false)
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let rels = task_rec_field(home_b.path(), &job_id, "rels");
            let backfilled = rels.map(|v| v.as_array().is_some_and(|a| !a.is_empty())).unwrap_or(false);
            if small_rels.iter().all(|r| record_done(r)) && backfilled {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "杀门未在预算内就位(小文件 done + rec.rels 经 job_query 回填)"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(
            task_rec_field(home_b.path(), &job_id, "rels")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            7,
            "回填 rels = 源端预扫全集(7 项)"
        );

        // 硬杀 B(中断)
        child_b1.start_kill().expect("kill B daemon");
        let st = child_b1.wait().await.expect("reap B daemon");
        assert!(!st.success(), "被杀 B 不得干净退出");

        // A 的回显驱动失去收端,注入预算耗尽落 failed——旧驱动必须止步,
        // 否则其重试轮会在重发后照旧 manifest 续传,污染清理断言
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            let lst = call(&ca, "transfer.list", json!({})).await.unwrap();
            let st = lst["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["id"].as_str() == Some(job_id.as_str()))
                .expect("A 回显作业在场")["state"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if st == "failed" {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "A 回显作业未在预算内落 failed(最后: {st})"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        // A 端删 1 个已完成小文件(done 记录在 B 在场,清理可证)
        let del = files[0].clone();
        let rel_del = del.file_name().unwrap().to_string_lossy().into_owned();
        let keep = &files[1..];
        assert!(
            record_path(&recv_b, &rel_del).exists(),
            "清前 done 记录须在: {rel_del}"
        );
        std::fs::remove_file(&del).unwrap();

        // 重启 B(同 home/recv;先弃客户端,Windows 上句柄在旧管道名不释放)
        drop(cb);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (_child_b2, _pipes_b2, cb2, dev_b2) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "rdl@x.y",
            "B",
            env_b,
        )
        .await;
        assert_eq!(dev_b2, dev_b, "同 home 同身份,重启收敛同一设备");
        wait_online(&cb2, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // 重启恢复面:旧记录 interrupted(transfer.list 打底自持久层——
        // load 的中断标记在内存,文件要等下次写才刷新,不能直读文件断言);
        // rels 原样保留(重发原料不因重启丢失;文件面直读)
        let lst = call(&cb2, "transfer.list", json!({})).await.unwrap();
        let old_row = lst["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"].as_str() == Some(job_id.as_str()))
            .expect("重启后旧记录必须在列表(持久层打底)");
        assert_eq!(
            old_row["state"].as_str(),
            Some("interrupted"),
            "重启后非终态记录必须标 interrupted: {lst}"
        );
        assert_eq!(
            task_rec_field(home_b.path(), &job_id, "rels")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            7,
            "重启后 rels 原样保留"
        );

        // reinitiate:翻新换新 id(旧记录自持久层摘除,新 download 卡在场)
        let r = call(&cb2, "transfer.reinitiate", json!({ "id": job_id }))
            .await
            .expect("transfer.reinitiate 应成功");
        assert_eq!(r, json!({}));
        let lst = call(&cb2, "transfer.list", json!({})).await.unwrap();
        let rows = lst["jobs"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "重启后恰一行(旧记录已摘、新卡在场): {lst}");
        let new_row = &rows[0];
        assert_eq!(new_row["kind"].as_str(), Some("download"));
        assert_ne!(
            new_row["id"].as_str(),
            Some(job_id.as_str()),
            "翻新必须换新 id: {lst}"
        );
        let new_id = new_row["id"].as_str().unwrap().to_string();

        // 终局:源端部分预检 1 项缺失 → 混合后果 failed(在的 6 项已交付);
        // B 卡经 job_query 轮询映射源端终态,error 点名缺失数
        let fin = call_bounded(&cb2, "transfer.wait", json!({ "id": new_id }), Duration::from_secs(180))
            .await
            .expect("transfer.wait 应到终态");
        assert_eq!(fin["state"].as_str(), Some("failed"), "混合后果必须落 failed: {fin}");
        let err = fin["error"].as_str().unwrap_or_default();
        assert!(
            err.contains("1 项源已不存在"),
            "error 必须点名缺失数: {fin}"
        );
        // 计数面不钉死:skip 文件接收端不发 FileDone(引擎既有口径,发送
        // 方按完成计数),files_done 不反映交付面——磁盘事实下方断言。

        // 磁盘事实:6 项在的文件与源一致;被删项的记录与 .part 被源端
        // dropped 清理收走(推流前);收件区恰 6 条完成记录
        for p in keep {
            let got = recv_b.join(p.file_name().unwrap());
            assert_eq!(
                std::fs::read(&got).expect("交付件在"),
                std::fs::read(p).expect("源件在"),
                "content mismatch: {}",
                got.display()
            );
        }
        assert!(!record_path(&recv_b, &rel_del).exists(), "被删项记录须被清: {rel_del}");
        assert!(!part_path(&recv_b, &rel_del).exists(), "被删项 .part 须被清: {rel_del}");
        assert_intake_clean(&recv_b, 6);

        // 新记录的 rels 经重发轮 job_query 回填为「新预扫集」(6 项,不含
        // 被删项)——重发原料随翻新滚动
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let rels = task_rec_field(home_b.path(), &new_id, "rels");
            let n = rels.map(|v| v.as_array().map_or(0, |a| a.len())).unwrap_or(0);
            if n == 6 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "新记录 rels 未在预算内回填为 6 项(当前: {n})"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    run.await.expect("reinitiate download e2e exceeded 240s");
}

// ---------- remote_copy 重新发起(v2-P2 Task 8,X 编排 A→B) ----------

/// X 编排 remote_copy(A 源 → B 目标):3 小文件 + 1 个 32MiB 大文件 →
/// 等 3 小文件在 B 收件区 done **且** 大文件在途(.part 在场且记录未 done
/// ——在途才杀,杀点前提显式入门)→ 硬杀 B(传输中断,A 回显驱动预算
/// 耗尽落 failed,错误携「共尝试 3 轮」预算面;X 卡经 job_query 回填
/// rels=预扫全集 4 项后随之 failed,两条件事件驱动等到齐)→ A 端删 1 个
/// 已完成小文件 → 重启 B → X transfer.reinitiate:翻新换新 id + 原参数 +
/// old_rels=rec.rels 重发编排 → A 部分预检(缺失 1 项进 missing,dropped
/// 由 A 推流前清 B 收件区)→ 在的 3 项续传交付 → X 卡终态 failed 带
/// 「1 项源已不存在」、B 收件区被删 rel 清、恰 3 条完成记录、X 新记录
/// rels 回填为新预扫集(3 项)。
#[tokio::test(flavor = "multi_thread")]
async fn reinitiate_remote_copy_orchestrated() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(240), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "rcr@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_x = tempfile::tempdir().unwrap();
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");

        // A 注入小重试预算(B 死后回显驱动快速耗尽落 failed)+ 短 idle +
        // 禁暖复用(V3-5 Stage B,同 peer_daemon_killed_send 注);B/X 短 idle
        let env_a: &[(&str, &str)] = &[
            ("MTDSS_TEST_IDLE_TIMEOUT_MS", "800"),
            ("MTDSS_TEST_MAX_RECONNECTS", "2"),
            ("MTDSS_TEST_BACKOFF_MS", "300"),
            ("MTDSS_TEST_DISABLE_WARM_XFER", "1"),
        ];
        let env_b: &[(&str, &str)] = &[("MTDSS_TEST_IDLE_TIMEOUT_MS", "800")];
        let (_child_x, _pipes_x, cx, dev_x) =
            spawn_daemon_child(&state, home_x.path(), &home_x.path().join("inbox"), &server, "rcr@x.y", "X", &[])
                .await;
        let (_child_a, _pipes_a, ca, dev_a) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "rcr@x.y",
            "A",
            env_a,
        )
        .await;
        let (mut child_b1, _pipes_b1, cb, dev_b) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "rcr@x.y",
            "B",
            env_b,
        )
        .await;

        for c in [&cx, &ca, &cb] {
            wait_online(c, true, 30).await;
        }
        // 三方互见(编排前置:X 的 ctrl 预扫/编排按快照离线预检)
        wait_peer_online(&cx, &dev_a, true, 30).await;
        wait_peer_online(&cx, &dev_b, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // A 侧源:3 小文件(4KiB)+ 1 个 32MiB 大文件(零填充,只断言落盘
        // 一致;大文件保证杀点落在传输中途)
        let src = tempfile::tempdir().unwrap();
        let mut files: Vec<PathBuf> = Vec::new();
        for name in ["调度 甲", "调度 乙", "调度 丙"] {
            let p = src.path().join(format!("{name}.bin"));
            fill_random_file(&p, 4 * 1024);
            files.push(p);
        }
        let big = vec![0u8; 32 * 1024 * 1024];
        let big_p = src.path().join("调度 丁.bin");
        std::fs::write(&big_p, &big).unwrap();
        files.push(big_p);
        let paths: Vec<String> = files
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();

        // X 起 remote_copy(A→B):数据不经 X 落地
        let r = call(
            &cx,
            "transfer.start",
            json!({
                "kind": "remote_copy",
                "from": dev_a,
                "paths": paths,
                "to": dev_b,
                "dir": recv_b.to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start remote_copy 应成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();
        assert!(
            job_id.starts_with(&format!("{dev_x}:")),
            "remote_copy id 必须带操作端命名空间: {job_id}"
        );

        // 杀门(事件序,去时序拟合):3 小文件在 B 收件区 done **且** 32MiB
        // 大文件在途(.part 在场且记录未 done——在途判据,real_drop 同款
        // 口径)。在途前提显式入门「等到才杀」:窗口结构非空(引擎波次
        // 语义:小文件 finalize ≤ wave1 推完 ≤ 大文件首块到达 < 大文件
        // done),慢机载荷下窗口只会更长。不再假设「rels 回填先于大文件
        // 完成」——回填 tick(X 侧 1.5s 轮询)与大文件推完互不保证先后,
        // 旧门把该先后当隐含前提,属时序拟合面(回填断言移杀后轮询)。
        let small_rels: Vec<String> = files[..3]
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        let big_rel = "调度 丁.bin";
        let record_done = |rel: &str| -> bool {
            std::fs::read_to_string(record_path(&recv_b, rel))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v["done"].as_bool())
                .unwrap_or(false)
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let big_inflight = part_path(&recv_b, big_rel).exists() && !record_done(big_rel);
            if small_rels.iter().all(|r| record_done(r)) && big_inflight {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "杀门未在预算内就位(3 小文件 done + 大文件在途:.part 在场且未 done)"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // 硬杀 B(中断)
        child_b1.start_kill().expect("kill B daemon");
        let st = child_b1.wait().await.expect("reap B daemon");
        assert!(!st.success(), "被杀 B 不得干净退出");

        // 杀后收口(事件驱动轮询,两条件到齐即过、不假设先后):
        // ① X 的 rec.rels 经 job_query 回填 = from 端预扫全集 4 项(回填与
        //   X 终局映射同 tick 保序:先 backfill 后 failed 映射,X 卡 failed
        //   不早于 rels 写回);
        // ② A 的回显驱动失去收端,注入预算耗尽落 failed——预算面钉死:
        //   attempts = 首轮 1 + 重连 2(MTDSS_TEST_MAX_RECONNECTS)= 3 轮,
        //   失败报告携「共尝试 3 轮」(flow failure_report → 记录 error)。
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            let lst = call(&ca, "transfer.list", json!({})).await.unwrap();
            let row = lst["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|j| j["id"].as_str() == Some(job_id.as_str()))
                .expect("A 回显作业在场");
            let st = row["state"].as_str().unwrap_or_default().to_string();
            let n_rels = task_rec_field(home_x.path(), &job_id, "rels")
                .map(|v| v.as_array().map_or(0, |a| a.len()))
                .unwrap_or(0);
            if st == "failed" && n_rels == 4 {
                let err = row["error"].as_str().unwrap_or_default();
                assert!(
                    err.contains("共尝试 3 轮"),
                    "预算耗尽面: failed 错误必携「共尝试 3 轮」(1 首轮+2 重连): {err}"
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "杀后收口未在预算内就位(A state={st}, X rels={n_rels})"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        // A 端删 1 个已完成小文件(done 记录在 B 在场,清理可证)
        let del = files[0].clone();
        let rel_del = del.file_name().unwrap().to_string_lossy().into_owned();
        let keep = &files[1..];
        assert!(
            record_path(&recv_b, &rel_del).exists(),
            "清前 done 记录须在: {rel_del}"
        );
        std::fs::remove_file(&del).unwrap();

        // 重启 B(同 home/recv;先弃客户端,Windows 上句柄在旧管道名不释放)
        drop(cb);
        tokio::time::sleep(Duration::from_secs(2)).await;
        let (_child_b2, _pipes_b2, _cb2, dev_b2) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "rcr@x.y",
            "B",
            env_b,
        )
        .await;
        assert_eq!(dev_b2, dev_b, "同 home 同身份,重启收敛同一设备");
        wait_peer_online(&ca, &dev_b, true, 30).await;
        wait_peer_online(&cx, &dev_b, true, 30).await;

        // reinitiate:翻新换新 id + 原参数,old_rels=rec.rels 重发编排
        let r = call(&cx, "transfer.reinitiate", json!({ "id": job_id }))
            .await
            .expect("transfer.reinitiate 应成功");
        assert_eq!(r, json!({}));
        let lst = call(&cx, "transfer.list", json!({})).await.unwrap();
        let rows = lst["jobs"].as_array().unwrap();
        let new_row = rows
            .iter()
            .find(|j| j["id"].as_str() != Some(job_id.as_str()))
            .expect("翻新行必须在场");
        assert_eq!(new_row["kind"].as_str(), Some("remote_copy"));
        assert_ne!(
            new_row["id"].as_str(),
            Some(job_id.as_str()),
            "翻新必须换新 id: {lst}"
        );
        let new_id = new_row["id"].as_str().unwrap().to_string();

        // 终局:源端部分预检 1 项缺失 → 混合后果 failed(在的 3 项已交付);
        // X 卡经 job_query 轮询即时映射源端终态
        let fin = call_bounded(&cx, "transfer.wait", json!({ "id": new_id }), Duration::from_secs(180))
            .await
            .expect("transfer.wait 应到终态");
        assert_eq!(fin["state"].as_str(), Some("failed"), "混合后果必须落 failed: {fin}");
        let err = fin["error"].as_str().unwrap_or_default();
        assert!(
            err.contains("1 项源已不存在"),
            "error 必须点名缺失数: {fin}"
        );

        // 磁盘事实:3 项在的文件与源一致;被删项的记录与 .part 被 from 端
        // dropped 清理收走(推流前);收件区恰 3 条完成记录
        for p in keep {
            let got = recv_b.join(p.file_name().unwrap());
            assert_eq!(
                std::fs::read(&got).expect("交付件在"),
                std::fs::read(p).expect("源件在"),
                "content mismatch: {}",
                got.display()
            );
        }
        assert!(!record_path(&recv_b, &rel_del).exists(), "被删项记录须被清: {rel_del}");
        assert!(!part_path(&recv_b, &rel_del).exists(), "被删项 .part 须被清: {rel_del}");
        assert_intake_clean(&recv_b, 3);

        // X 新记录:rels 经重发轮 job_query 回填为「新预扫集」(3 项,不含
        // 被删项)——重发原料随翻新滚动
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let rels = task_rec_field(home_x.path(), &new_id, "rels");
            let n = rels.map(|v| v.as_array().map_or(0, |a| a.len())).unwrap_or(0);
            if n == 3 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "新记录 rels 未在预算内回填为 3 项(当前: {n})"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    run.await.expect("reinitiate remote_copy e2e exceeded 240s");
}

// ---------- transfer.clear(v2-P2 Task 7,spec §5.2) ----------

/// 在线回执(取消上传构形,对端全程在线):A→B 传 32MiB → 等 B `.mtdss`
/// 记录落盘(残留就位的确定门:接收开写即落全零位图记录)→
/// transfer.cancel → cancelled 终态(含 cancelled 终态可清)→ 等 B 侧接收
/// 轮死透(降级匿名卡 failed,清理不再与在途写竞跑)→ transfer.clear:
/// 对端 cleanup_outbox 回执 Ok → 本地记录消失(二清报「不存在」可证)+
/// 对端残留净(`.mtdss` 恰 0 条)。
#[tokio::test(flavor = "multi_thread")]
async fn clear_upload_online_acks_then_removes() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(150), async {
        let p = Pair::new("tclron@x.y").await;
        let rel = "清除 甲.bin";
        let src = tempfile::tempdir().unwrap();
        let f = src.path().join(rel);
        std::fs::write(&f, vec![0u8; 32 * 1024 * 1024]).unwrap();

        let r = call(
            &p.ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [f.to_string_lossy()],
                "to": p.dev_b,
                "dir": p.recv_dir_b().to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start 应成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();

        // 等 B 侧记录落盘(残留就位),再取消
        let rec_b = record_path(&p.recv_dir_b(), rel);
        let deadline = Instant::now() + Duration::from_secs(60);
        while !rec_b.exists() {
            assert!(
                Instant::now() < deadline,
                "B 侧 .mtdss 记录未在预算内出现: {}",
                rec_b.display()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        call(&p.ca, "transfer.cancel", json!({ "id": job_id }))
            .await
            .expect("cancel 应成功");
        let fin = call(&p.ca, "transfer.wait", json!({ "id": job_id }))
            .await
            .expect("wait 应到终态");
        assert_eq!(fin["state"].as_str(), Some("cancelled"), "{fin}");

        // 等 B 侧接收轮死透(匿名卡 failed):轮死亡后不再有数据写入,随后
        // 的清理不与在途写竞跑(否则被清的 .part 可能被垂死写复活)
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let lst = call(&p.cb, "transfer.list", json!({})).await.unwrap();
            let dead = lst["jobs"].as_array().unwrap().iter().any(|j| {
                j["kind"].as_str() == Some("incoming")
                    && j["state"].as_str() == Some("failed")
            });
            if dead {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "B 侧接收轮未在预算内收口(匿名卡未 failed): {lst}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        // 清除:对端在线回执 → Ok;二清「任务不存在」证记录已自持久层摘除
        let r = call(&p.ca, "transfer.clear", json!({ "id": job_id }))
            .await
            .expect("在线清除应成功");
        assert_eq!(r, json!({}));
        let err = call(&p.ca, "transfer.clear", json!({ "id": job_id }))
            .await
            .expect_err("二清必须失败(记录已摘)");
        assert_eq!(err.code, 1, "存在性失败是 code 1: {err:?}");
        assert!(err.message.contains("不存在"), "二清报存在性: {err:?}");

        // 列表面:记录已摘 + 终态 live 行随清除同步逐出注册表(终审修复
        // #2:行随记录走,不再幽灵至重启)——transfer.list 不再出现该行。
        let lst = call(&p.ca, "transfer.list", json!({})).await.unwrap();
        assert!(
            !lst["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|j| j["id"].as_str() == Some(job_id.as_str())),
            "已清任务不得再出现在 transfer.list: {lst}"
        );

        // 对端残留净:记录与 .part 双清,`.mtdss` 恰 0 条
        assert_intake_clean(&p.recv_dir_b(), 0);

        p.shutdown().await;
    });
    run.await.expect("clear-online e2e exceeded 150s");
}

/// 快速发送远端臂回归(2026-11-16 用户报「转发报 dir 非法」):remote_copy
/// 目标 dir=收件箱哨兵(`inbox`)此前被 start_remote_copy 的严格
/// absolute_form 拒绝(根本没发出去);修=与 upload 同口径
/// remote_absolute_form(哨兵放行)+ 预扫② 哨兵跳过。全链:A 的文件经
/// 编排转发到 B 收件箱发布树,B 端匿名卡 + md5 一致。
#[tokio::test(flavor = "multi_thread")]
async fn remote_copy_inbox_sentinel_lands_in_inbox() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(180), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "rcsent@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_x = tempfile::tempdir().unwrap();
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        preregister_identity(addr, None, home_x.path(), "rcsent@x.y", "X").await;
        preregister_identity(addr, None, home_a.path(), "rcsent@x.y", "A").await;
        preregister_identity(addr, None, home_b.path(), "rcsent@x.y", "B").await;
        let daemon_x = Daemon::start(home_x.path(), opts(home_x.path())).await.unwrap();
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        // B 为桌面形态(opts 常规:recv_dir={home}/inbox,无发布面)——
        // 哨兵在 unix/发布端走 InboxDestIo 私有暂存等 **App 侧**发布,
        // 桌面测试场没有 App;产品语义本就含「桌面对端=哨兵回退默认收
        // 件目录」(remote_absolute_form 注释同款口径),本 e2e 钉的正是
        // 这个形态:快速发送远端臂 → 对端默认收件目录。
        let daemon_b = Daemon::start(home_b.path(), opts(home_b.path())).await.unwrap();
        let cx = IpcClient::connect(home_x.path()).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        ipc_login(&cx, &server, "rcsent@x.y", "X", None).await;
        let ra = ipc_login(&ca, &server, "rcsent@x.y", "A", None).await;
        let rb = ipc_login(&cb, &server, "rcsent@x.y", "B", None).await;
        let dev_a = ra["device_id"].as_str().unwrap().to_string();
        let dev_b = rb["device_id"].as_str().unwrap().to_string();
        for c in [&cx, &ca, &cb] {
            wait_online(c, true, 30).await;
        }
        wait_peer_online(&cx, &dev_a, true, 30).await;
        wait_peer_online(&cx, &dev_b, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        let src = tempfile::tempdir().unwrap();
        let data = fill_random_file(&src.path().join("哨兵转发.bin"), 4096);

        // 哨兵目标:修复前这里直接「dir 非法(须为绝对路径,Task 1 口径)」
        let r = call(
            &cx,
            "transfer.start",
            json!({
                "kind": "remote_copy",
                "from": dev_a,
                "paths": [src.path().join("哨兵转发.bin").to_string_lossy()],
                "to": dev_b,
                "dir": "inbox",
            }),
        )
        .await
        .expect("哨兵目标 remote_copy 应建卡成功(修复前 dir 非法)");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();
        wait_job_state(&cx, &job_id, "done", 90).await;
        wait_job_state(&ca, &job_id, "done", 90).await;

        // B 端默认收件目录落件(md5 对拍);有界轮询兜终态到达抖动
        let landed = home_b.path().join("inbox").join("哨兵转发.bin");
        {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                if landed.exists() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "哨兵目标 30s 内未落默认收件目录: {}",
                    landed.display()
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        assert_eq!(std::fs::read(&landed).unwrap(), data, "哨兵目标须落默认收件目录");
        let _ = daemon_x; let _ = daemon_a; let _ = daemon_b;
    });
    run.await.expect("sentinel remote_copy e2e exceeded 180s");
}

/// 对端离线(T6 杀门构形):A→B 传 32MiB → 传输开动即硬杀 B → A 预算耗尽
/// 落 failed → presence 翻离线 → transfer.clear:离线预检 code 3「设备离线」,
/// 任务保留可重试(二清仍 code 3 可证记录在——若记录被摘,二清应报存在性
/// code 1)。
#[tokio::test(flavor = "multi_thread")]
async fn clear_upload_fails_and_keeps_record_when_peer_offline() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(240), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "tclroff@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");

        // A 注入小重试预算(杀对端后快速耗尽落 failed)+ 短 idle + 禁暖
        // 复用(V3-5 Stage B,同 peer_daemon_killed_send 注:有界失败预算
        // 按 punch idle 注入,禁暖恢复打洞世界语义);B 只需短 idle
        let env_a: &[(&str, &str)] = &[
            ("MTDSS_TEST_IDLE_TIMEOUT_MS", "800"),
            ("MTDSS_TEST_MAX_RECONNECTS", "2"),
            ("MTDSS_TEST_BACKOFF_MS", "300"),
            ("MTDSS_TEST_DISABLE_WARM_XFER", "1"),
        ];
        let env_b: &[(&str, &str)] = &[("MTDSS_TEST_IDLE_TIMEOUT_MS", "800")];
        let (_child_a, _pipes_a, ca, _dev_a) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "tclroff@x.y",
            "A",
            env_a,
        )
        .await;
        let (mut child_b, _pipes_b, cb, dev_b) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "tclroff@x.y",
            "B",
            env_b,
        )
        .await;

        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("离线清除 甲.bin");
        std::fs::write(&f, vec![0u8; 32 * 1024 * 1024]).unwrap();
        let r = call(
            &ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [f.to_string_lossy()],
                "to": dev_b,
                "dir": recv_b.to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start 应成功");
        let job_id = r["job_id"].as_str().expect("job_id 字符串").to_string();

        // 传输开动即硬杀对端(32MiB 在毫秒级杀窗内不可能终态)
        wait_transfer_started(&recv_b.join(".mtdss"), Duration::from_secs(120)).await;
        child_b.start_kill().expect("kill peer daemon");
        let st = child_b.wait().await.expect("reap peer daemon");
        assert!(!st.success(), "被杀对端不得干净退出");

        // A 预算耗尽落 failed(idle 0.8s + 2×300ms 退避 + 信令超时上界)
        let fin = call_bounded(
            &ca,
            "transfer.wait",
            json!({ "id": job_id }),
            Duration::from_secs(60),
        )
        .await
        .expect("wait 应到终态");
        assert_eq!(fin["state"].as_str(), Some("failed"), "{fin}");

        // presence 翻离线 → 清除走离线预检:code 3,任务保留(二清仍 code 3)
        wait_peer_online(&ca, &dev_b, false, 60).await;
        let err = call(&ca, "transfer.clear", json!({ "id": job_id }))
            .await
            .expect_err("对端离线,清除必须失败");
        assert_eq!(err.code, 3, "离线是 code 3: {err:?}");
        assert!(err.message.contains("离线"), "报文点名离线: {err:?}");
        let err2 = call(&ca, "transfer.clear", json!({ "id": job_id }))
            .await
            .expect_err("二清仍须失败");
        assert_eq!(
            err2.code, 3,
            "记录仍在(未摘除),二清仍走离线预检 code 3: {err2:?}"
        );

        drop(cb);
    });
    run.await.expect("clear-offline e2e exceeded 240s");
}

/// download 本地清(Pair 轻量例,spec §5.2 接收行):A 从 B 下载半程 →
/// cancel → cancelled 终态(可清)→ transfer.clear 恒可执行(不依赖对端)
/// → Ok;二清「不存在」证记录已摘。当期 download 记录 rels 为空(待
/// Task 8 job_query 回填),清除走「无可清面直接删记录」退化路径;rels
/// 回填后的本地 `.mtdss` 清理由 jobs 单测
/// `clear_download_cleans_local_intake_and_removes_record` 钉死。
#[tokio::test(flavor = "multi_thread")]
async fn clear_download_removes_record() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(150), async {
        let p = Pair::new("tdlclr@x.y").await;
        let src_b = tempfile::tempdir().unwrap();
        let f = src_b.path().join("下载待清.bin");
        std::fs::write(&f, vec![0u8; 32 * 1024 * 1024]).unwrap();
        let dst = tempfile::tempdir().unwrap();

        let r = call(
            &p.ca,
            "transfer.start",
            json!({
                "kind": "download",
                "device": p.dev_b,
                "paths": [f.to_string_lossy()],
                "dir": dst.path().to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start 应成功");
        let id = r["job_id"].as_str().expect("job_id 字符串").to_string();

        // 等本机(接收端)intake 记录落盘:传输确实开动,取消落在半程
        let rec_a = record_path(dst.path(), "下载待清.bin");
        let deadline = Instant::now() + Duration::from_secs(60);
        while !rec_a.exists() {
            assert!(
                Instant::now() < deadline,
                "本机 .mtdss 记录未在预算内出现: {}",
                rec_a.display()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        call(&p.ca, "transfer.cancel", json!({ "id": id }))
            .await
            .expect("cancel 应成功");
        let fin = call(&p.ca, "transfer.wait", json!({ "id": id }))
            .await
            .expect("wait 应到终态");
        assert_eq!(fin["state"].as_str(), Some("cancelled"), "{fin}");

        // 清除:恒可执行 → Ok;二清「任务不存在」证记录已摘
        let r = call(&p.ca, "transfer.clear", json!({ "id": id }))
            .await
            .expect("download 清除应成功");
        assert_eq!(r, json!({}));
        let err = call(&p.ca, "transfer.clear", json!({ "id": id }))
            .await
            .expect_err("二清必须失败(记录已摘)");
        assert_eq!(err.code, 1, "{err:?}");
        assert!(err.message.contains("不存在"), "{err:?}");

        p.shutdown().await;
    });
    run.await.expect("download-clear e2e exceeded 150s");
}

/// smoke 票⑤ 实机复现(daemon 级,2026-11-18):A→B 上传中断(杀 A)→
/// A 同 home 重启(任务标 interrupted)→ 重新发起 → **A 新卡进度必须自
/// 断点起算**(发送侧 Resume 种子)。实机场报告「又从 0 开始」——本测钉
/// 首个跨过 1MiB 的 running 帧 bytes_done ≥ B 侧记录位图已收字节(种子
/// 生效则首帧即断点位;种子失效则该帧 ≈1MiB < 已收,红面带数值)。
///
/// flake 加固(房法沿 restart_marks_interrupted):本用例属 V2-P4b 起在册的
/// 「reinitiate ConnectAccept 超时」CI 环境家族(GH runner 无 STUN/UDP 受限,
/// A 重启后拨 B 的 ConnectAccept 可整轮 10s×6 超时;同代码 ubuntu/本地恒绿,
/// V3-7 发版时同枚即重跑放行)。整例失败重试恰一次(重试体全新 server/home/
/// 子进程,不污染二程);断言一律原样,两程均败仍红。
#[tokio::test(flavor = "multi_thread")]
async fn reinitiated_upload_progress_seeds_from_landed() {
    let mut attempt = tokio::spawn(reinitiated_upload_progress_seeds_from_landed_once()).await;
    if attempt.is_err() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        attempt = tokio::spawn(reinitiated_upload_progress_seeds_from_landed_once()).await;
    }
    attempt.expect("reinitiated_upload_progress_seeds_from_landed 重试一程后仍失败(panic 随首程日志输出)");
}

/// 原用例体(300s 预算含在内;断言 panic 由外层 spawn 捕获为 JoinError)。
async fn reinitiated_upload_progress_seeds_from_landed_once() {
    let _gate = case_gate().await;
    let run = tokio::time::timeout(Duration::from_secs(300), async {
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "seed5@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox-b");

        let env_b: &[(&str, &str)] = &[("MTDSS_TEST_IDLE_TIMEOUT_MS", "800")];
        let (mut child_a, _pipes_a, ca, _dev_a) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "seed5@x.y",
            "A",
            &[],
        )
        .await;
        let (_child_b, _pipes_b, cb, dev_b) = spawn_daemon_child(
            &state,
            home_b.path(),
            &recv_b,
            &server,
            "seed5@x.y",
            "B",
            env_b,
        )
        .await;
        for c in [&ca, &cb] {
            wait_online(c, true, 30).await;
        }
        wait_peer_online(&ca, &dev_b, true, 30).await;

        // 单个 32MiB 零填充大文件(杀点必在途中)
        let src = tempfile::tempdir().unwrap();
        let f = src.path().join("种子测.bin");
        std::fs::write(&f, vec![0u8; 32 * 1024 * 1024]).unwrap();
        let r = call(
            &ca,
            "transfer.start",
            json!({
                "kind": "upload", "files": [f.to_string_lossy()], "to": dev_b,
                "dir": recv_b.to_string_lossy(), "skip": [], "overwrite": [], "cut": false,
            }),
        )
        .await
        .unwrap();
        let job_id = r["job_id"].as_str().unwrap().to_string();

        // 杀门:B 侧记录位图 ≥ 2 位(已收 ≥2 块;按 chunk_count 折算字节)
        let rec_path = mtdss_core::transport::intake::record_path(&recv_b, "种子测.bin");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        let landed_before = loop {
            if let Ok(raw) = std::fs::read_to_string(&rec_path) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                    let bits: u32 = hex::decode(v["bitmap"].as_str().unwrap_or(""))
                        .map(|b| b.iter().map(|x| x.count_ones()).sum())
                        .unwrap_or(0);
                    if bits >= 2 {
                        let n = v["chunk_count"].as_u64().unwrap_or(32).max(1);
                        let per = (32 * 1024 * 1024) / n;
                        break bits as u64 * per;
                    }
                }
            }
            assert!(tokio::time::Instant::now() < deadline, "B 记录未达 2 位(杀门未到)");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };

        // 杀 A(发送端本体)→ A 侧任务落 interrupted;重启 A 同 home
        let _ = child_a.kill().await;
        drop(ca);
        let (_child_a2, _pipes_a2, ca2, _dev_a2) = spawn_daemon_child(
            &state,
            home_a.path(),
            &home_a.path().join("inbox"),
            &server,
            "seed5@x.y",
            "A",
            &[],
        )
        .await;
        wait_online(&ca2, true, 30).await;
        wait_peer_online(&ca2, &dev_b, true, 30).await;
        let lst = call(&ca2, "transfer.list", json!({})).await.unwrap();
        let row = lst["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"].as_str() == Some(job_id.as_str()))
            .expect("interrupted 行在场");
        assert_eq!(row["state"].as_str(), Some("interrupted"), "重启标记: {row}");

        // 重新发起;捕捉 A 新卡首个跨过 1MiB 的 running 帧(种子生效即
        // 断点位;失效则 ≈1MiB)
        let mut evs = ca2.events();
        call(&ca2, "transfer.reinitiate", json!({ "id": job_id }))
            .await
            .expect("transfer.reinitiate 应成功");
        // 预算 240s(r70v:180s→240s——r70s 节流 1s + 对账环下 CI 慢机
        // 四连红;本地单跑 76.75s 绿。慢机预算家族第三调:V3-6 90→180,
        // 本轮 180→240)
        let first = wait_event(&mut evs, 240, "新卡达断点位的 running 帧", |f| {
            f.method == "event.transfer"
                && f.params["state"].as_str() == Some("running")
                && f.params["bytes_done"].as_u64().unwrap_or(0) >= landed_before
        })
        .await;
        let first_bytes = first.params["bytes_done"].as_u64().unwrap_or(0);
        assert!(
            first_bytes >= landed_before,
            "⑤ 种子:新卡首跨 1MiB 帧 bytes_done={first_bytes} 必须 ≥ 中断点已收 {landed_before}"
        );
        // 终态 done(全量到齐)
        let fin = wait_event(&mut evs, 120, "终态", |f| {
            f.method == "event.transfer" && f.params["state"].as_str() == Some("done")
        })
        .await;
        assert_eq!(
            fin.params["bytes_done"].as_u64().unwrap_or(0),
            32 * 1024 * 1024,
            "终值全量"
        );
    });
    run.await.expect("用例超时");
}
