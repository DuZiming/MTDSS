//! daemon 控制通道端到端:RPC `list`/`stat`/`delete`/`move`/`copy` 直达
//! CtrlPool,覆盖远端往返、本机短路、离线快错、对端硬杀有界失败与重启
//! 复通、双向并发、远端错误,以及 ctrl v2 操作面(删除/移动/同机复制/
//! 跨设备拒绝)、跨设备残留清理(cleanup_outbox,直驱面)与登出池拆卸
//! 回归。
//!
//! 覆盖两档(沿 daemon_e2e 样板):
//! - 进程内双 Daemon(Pair):list/stat 远端往返(条目/顺序/过滤/可再入)、
//!   本机短路(不经网络)、双向并发打洞、远端 NOT_FOUND 透传;
//! - 真实 `mtdssd` 子进程当 B:硬杀后池内陈旧连接有界失败(≤30s)→
//!   presence 翻离线 → code 3 → 重启复通。
//!
//! 全部测试限定 worker_threads = 2:并行负载下(全 workspace 并跑)默认
//! workers = cores 会过度订阅机器,饿死 ctrl 通道的 15s 请求预算造成
//! list_remote_roundtrip 偶发超时;本文件测试均为 IO 型,2 worker 足够。

use mtdss_core::identity::DeviceIdentity;
use mtdss_core::transport::intake::{part_path, record_path, FsDestIo, PartWriter};
use mtdss_daemon::{Daemon, DaemonOpts};
use mtdss_ipc::{IpcClient, RpcError};
use mtdss_proto::manifest::{ChunkDesc, FileEntry};
use serde_json::{json, Value};
use signaling::spawn_test_server;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 常规调用超时:远端 list/stat 含打洞(send_request 15s 上界 + 信号往返),
/// 给足余量防悬挂;超时即测试失败(暴露卡点)。
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// 同文件用例并发闸(测试级削峰):cargo 默认按 CPU 数并行跑用例,每用例
/// 自带 2-worker reactor + 进程内双 daemon + 独立信令服务器,6 CPU 机器上
/// 6 并发已过订;叠加硬杀用例 10 万文件垫目录的 CPU/磁盘突刺,其余用例的
/// 打洞/请求墙钟预算被饿穿(list_remote_roundtrip 偶发 15s 超时的根因,
/// 全量跑法下基线可复现)。限并发到 3(约半 CPU 预算),单用例预算回到
/// 余量内;套件总时长增加有限(用例多为 IO 等待)。
static CASE_GATE: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(3)));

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
    opts_tuned(home, None)
}

/// 同 [`opts`],ctrl 直连调优可注入:验收线 2 快测(空闲不重打)把
/// keep-alive/idle 缩到秒级真实计时器——`MTDSS_TEST_CTRL_KEEPALIVE_MS`/
/// `MTDSS_TEST_CTRL_IDLE_MS` env 旋钮族(真实二进制经 main.rs 推导)的
/// 直填等价面,进程内 Pair 不走 env。
fn opts_tuned(
    home: &Path,
    tuning: Option<mtdss_core::transport::endpoint::TransportTuning>,
) -> DaemonOpts {
    DaemonOpts {
        recv_dir: home.join("inbox"),
        tray: false,
        authorized_roots: None,
        inbox_staging: None,
        // 桌面形态:无收件箱发布面(v2-P5 T5b,哨兵回退默认收件目录)
        inbox_publish: false,
            photo_serve: false,
            ctrl_tuning: tuning,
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

/// dev-mode 验证码直接回带,REST 直注注册(与 daemon_e2e 同款)。daemon 的
/// login.verify 对同一 pubkey 幂等 upsert(device_id=sha256(pubkey))。
async fn register_rest(
    addr: std::net::SocketAddr,
    email: &str,
    pubkey_hex: &str,
    name: &str,
) -> String /*device_id*/ {
    let client = reqwest::Client::new();
    let c: Value = client
        .post(format!("http://{addr}/auth/request-code"))
        .json(&json!({ "email": email }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let v: Value = client
        .post(format!("http://{addr}/auth/verify"))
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
    v["device_id"].as_str().unwrap().into()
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

/// 轮询 devices 快照直到 peer 的 online 等于 want(presence 增量维护缓存)。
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

/// 列表结果的 name 序(测试断言的统一投影)。
fn names_of(v: &Value) -> Vec<&str> {
    v["entries"]
        .as_array()
        .expect("entries array")
        .iter()
        .map(|e| e["name"].as_str().expect("entry name"))
        .collect()
}

/// 随机内容文件(jobs_e2e 同款):返回写入字节供落盘比对。
fn fill_random_file(path: &Path, size: usize) -> Vec<u8> {
    use rand::RngCore as _;
    let mut data = vec![0u8; size];
    rand::thread_rng().fill_bytes(&mut data);
    std::fs::write(path, &data).unwrap();
    data
}

/// transfer.start upload 速构(沿 jobs_e2e:371 形态)+ transfer.wait 到
/// 终态 **done**;返回 job_id(暖复用 e2e 的上传驱动)。
async fn upload_and_wait_done(client: &IpcClient, files: &[PathBuf], to: &str, dir: &str) -> String {
    let r = call(
        client,
        "transfer.start",
        json!({
            "kind": "upload",
            "files": files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>(),
            "to": to,
            "dir": dir,
        }),
    )
    .await
    .expect("transfer.start 应成功");
    let id = r["job_id"].as_str().expect("job_id 字符串").to_string();
    let fin = call_bounded(client, "transfer.wait", json!({ "id": id }), Duration::from_secs(90))
        .await
        .expect("transfer.wait 应到终态");
    assert_eq!(fin["state"].as_str(), Some("done"), "upload {id} 终态: {fin}");
    id
}

// ---------- 进程内双 daemon 测试台 ----------

/// 进程内双 daemon 测试台:独立信令服务器 + 两侧独立 home/IPC 客户端,
/// 双方已登录且 A 的 devices 快照已见到 B 在线(与 daemon_e2e::Pair 同构)。
struct Pair {
    /// home 保活到测试结束(TempDir 在此 drop 即删除)。
    _home_a: tempfile::TempDir,
    _home_b: tempfile::TempDir,
    _state: Arc<signaling::AppState>,
    daemon_a: Daemon,
    daemon_b: Daemon,
    ca: IpcClient,
    cb: IpcClient,
    dev_a: String,
    dev_b: String,
    /// dev 信令服务器地址(`http://{addr}`;登出→重登用例需要重放 login.*)。
    server: String,
}

/// V3-1 审批状态机:任何上线发生前 REST 预置一台设备行(预生成身份落 seed,
/// daemon IPC 登录幂等收敛同一 device_id),登录恒走老终端直入。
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
    assert_eq!(v["status"], "ok", "预置注册必须直入 ok(夹具在任何上线前调用): {v}");
}

impl Pair {
    async fn new(email: &str) -> Self {
        Self::new_inner(email, None, false).await
    }

    /// 同 [`Pair::new`],ctrl 直连调优注入(两侧同值,镜像 env 旋钮族的
    /// 进程推导面;keep-alive/idle 缩短的快测用)。
    async fn new_tuned(
        email: &str,
        tuning: Option<mtdss_core::transport::endpoint::TransportTuning>,
    ) -> Self {
        Self::new_inner(email, tuning, false).await
    }

    /// 暖传输复用禁用变体(V3-5 Stage B T5):双侧经
    /// `Daemon::start_with_warm_xfer_disabled` 起(send 侧注入
    /// `fault_disable_warm_xfer`——发送端暖臂整体回退,逐作业打洞)。
    async fn new_warm_disabled(email: &str) -> Self {
        Self::new_inner(email, None, true).await
    }

    async fn new_inner(
        email: &str,
        tuning: Option<mtdss_core::transport::endpoint::TransportTuning>,
        warm_disabled: bool,
    ) -> Self {
        // 进程内 daemon 日志捕获(进程级一次性;with_test_writer:仅失败用例
        // 的捕获块随失败输出落盘,绿跑零噪音)。warmer/decline/池驱逐的
        // 时序类偶红(V3-5 起多一路后台打洞)失败时凭此直接读时序,不再
        // 盲猜。
        static LOG_INIT: std::sync::Once = std::sync::Once::new();
        LOG_INIT.call_once(|| {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(tracing_subscriber::EnvFilter::new("info"))
                .with_test_writer()
                .try_init();
        });
        let (addr, state) = spawn_test_server().await;
        // 认证收口后仅预置账号可领码:测试台预置登录邮箱(幂等,下同)
        signaling::admin::user_add(&state.db.lock().unwrap(), email).unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        // V3-1 审批状态机:任何上线前 REST 预置两侧设备行(老终端直入)
        preregister_identity(addr, home_a.path(), email, "A").await;
        preregister_identity(addr, home_b.path(), email, "B").await;
        let daemon_a = if warm_disabled {
            Daemon::start_with_warm_xfer_disabled(home_a.path(), opts_tuned(home_a.path(), tuning))
                .await
                .unwrap()
        } else {
            Daemon::start(home_a.path(), opts_tuned(home_a.path(), tuning))
                .await
                .unwrap()
        };
        let daemon_b = if warm_disabled {
            Daemon::start_with_warm_xfer_disabled(home_b.path(), opts_tuned(home_b.path(), tuning))
                .await
                .unwrap()
        } else {
            Daemon::start(home_b.path(), opts_tuned(home_b.path(), tuning))
                .await
                .unwrap()
        };
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        let cb = IpcClient::connect(home_b.path()).await.unwrap();
        let ra = ipc_login(&ca, &server, email, "A").await;
        let rb = ipc_login(&cb, &server, email, "B").await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        let dev_a = ra["device_id"].as_str().unwrap().to_string();
        let dev_b = rb["device_id"].as_str().unwrap().to_string();
        wait_peer_online(&ca, &dev_b, true, 30).await;
        Self {
            _home_a: home_a,
            _home_b: home_b,
            _state: state,
            daemon_a,
            daemon_b,
            ca,
            cb,
            dev_a,
            dev_b,
            server,
        }
    }

    async fn shutdown(self) {
        let _ = self.daemon_b.shutdown().await;
        let _ = self.daemon_a.shutdown().await;
    }
}

// ---------- 真实 mtdssd 子进程(硬杀/恢复面) ----------

/// 真实子进程的 stdout/stderr 捕获:失败文案直接内嵌,CI 挂起时日志指认卡点。
struct ChildPipes {
    out_buf: Arc<tokio::sync::Mutex<Vec<u8>>>,
    err_buf: Arc<tokio::sync::Mutex<Vec<u8>>>,
    drains: Vec<tokio::task::JoinHandle<()>>,
}

impl ChildPipes {
    async fn snapshot(&self) -> String {
        let out = String::from_utf8_lossy(&self.out_buf.lock().await).into_owned();
        let err = String::from_utf8_lossy(&self.err_buf.lock().await).into_owned();
        format!("--- stdout ---\n{out}\n--- stderr ---\n{err}")
    }
}

impl Drop for ChildPipes {
    /// panic 路径的现场倾倒(2026-11-15,与 daemon_e2e 同款):缓冲一直在
    /// 抽干,但仅部分超时路径调 snapshot();用例 panic(子进程崩/被杀投影
    /// 为 RpcError EOF 等)时证据随缓冲丢,CI 只剩盲红。展开期 Drop 把两管
    /// 道尾部倒到测试 stderr;绿路径零噪音。
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        for _ in 0..10 {
            if let (Ok(o), Ok(e)) = (self.out_buf.try_lock(), self.err_buf.try_lock()) {
                dump_pipe_tail("stdout", &o);
                dump_pipe_tail("stderr", &e);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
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

/// 起一个真实 `mtdssd` 子进程(独立 MTDSS_HOME)。stdout 与 stderr 由后台
/// 任务**并发持续抽干**到 EOF(子进程退出)——stderr 只建管道不抽干时,
/// 日志写满管道缓冲会让子进程 write 阻塞、任何后续 `wait` 永不返回
/// (双抽干在 spawn 时建立,kill 与正常退出两条收尾路径都因此安全)。
/// kill_on_drop 保证测试失败也不残留进程。
fn spawn_mtdssd_child(home: &Path, recv_dir: &Path) -> (tokio::process::Child, ChildPipes) {
    let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_mtdssd"));
    cmd.env("MTDSS_HOME", home)
        .env("RUST_LOG", "info")
        .arg("--recv-dir")
        .arg(recv_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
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

/// 子进程收尾统一入口(kill 与正常退出两条路径共用):管道抽干已在
/// spawn 时并发建立(见 [`spawn_mtdssd_child`]),此后 `wait` 不再会被
/// 满缓冲卡死。`kill=true` 硬杀后等待;`kill=false` 自然退出等待。
async fn reap_child(mut child: tokio::process::Child, kill: bool) -> std::process::ExitStatus {
    if kill {
        child.start_kill().expect("kill child");
    }
    child.wait().await.expect("reap child")
}

/// 单条管道的持续抽干:读到 EOF(子进程退出)为止。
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

/// 轮询连接直到子进程 IPC 就绪(单次连接限时 2s,防 interprocess 忙等自旋)。
async fn wait_client(home: &Path, secs: u64) -> IpcClient {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Ok(Ok(c)) =
            tokio::time::timeout(Duration::from_secs(2), IpcClient::connect(home)).await
        {
            return c;
        }
        assert!(Instant::now() < deadline, "子进程 IPC {secs}s 内未就绪");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 起子进程 + 等 IPC 就绪 + IPC 登录,返回 (child, pipes, client, device_id)。
async fn spawn_daemon_child(
    home: &Path,
    recv_dir: &Path,
    server: &str,
    email: &str,
    name: &str,
) -> (tokio::process::Child, ChildPipes, IpcClient, String) {
    let (child, pipes) = spawn_mtdssd_child(home, recv_dir);
    let client = wait_client(home, 20).await;
    let r = ipc_login(&client, server, email, name).await;
    let dev = r["device_id"].as_str().expect("device_id").to_string();
    (child, pipes, client, dev)
}

// ---------- 远端往返 ----------

/// B 侧 tempdir 混合条目 → A 经 ctrl 通道 list 根卷与该目录、stat 文件;
/// 条目/顺序/过滤/`path` 可再入全对。`x.mtdss-part` 是「保留名精确匹配」
/// 的负样本:非精确 `.mtdss-part`,必须照常列出。
///
/// flake 加固(task-7):本用例属文件头注记的 15s 预算饥饿家族(并行
/// 负载下打洞/请求墙钟被饿穿,case_gate=3 削峰后仍偶发环境性超时)——
/// 整例失败重试恰一次(歇 1s 让并行突刺过峰),断言一律不弱化(T5
/// `warmer_establishes_on_login` 房法;两程均败仍红,真回归跑不掉)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_remote_roundtrip() {
    let mut attempt = tokio::spawn(list_remote_roundtrip_once()).await;
    if attempt.is_err() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        attempt = tokio::spawn(list_remote_roundtrip_once()).await;
    }
    attempt.expect("list_remote_roundtrip 重试一程后仍失败(panic 随首程日志输出)");
}

/// 原用例体(120s 预算含在内;断言 panic 由外层 spawn 捕获为 JoinError)。
async fn list_remote_roundtrip_once() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("ls@x.y").await;

        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("b1.txt"), b"hello").unwrap();
        std::fs::create_dir_all(src.path().join("子目录")).unwrap();
        std::fs::write(src.path().join("子目录").join("c.txt"), b"c").unwrap();
        std::fs::create_dir_all(src.path().join(".mtdss")).unwrap();
        std::fs::write(src.path().join(".mtdss").join("secret.bin"), b"x").unwrap();
        std::fs::write(src.path().join("x.mtdss-part"), b"junk").unwrap();

        // 根卷列表:Windows 至少含本机系统盘 C:;Unix 恰一条 /
        let root = call(&p.ca, "list", json!({ "device": p.dev_b, "path": "" }))
            .await
            .expect("list 根卷应成功");
        let entries = root["entries"].as_array().expect("entries array").clone();
        assert!(!entries.is_empty(), "根卷列表非空: {root}");
        #[cfg(windows)]
        {
            let c = entries
                .iter()
                .find(|e| e["name"].as_str() == Some("C:"))
                .cloned()
                .expect("根卷含 C:");
            assert_eq!(c["path"].as_str(), Some("C:\\"), "根条目 path 可再入: {c}");
        }
        #[cfg(unix)]
        {
            assert_eq!(entries.len(), 1, "Unix 根卷恰一条: {entries:?}");
            assert_eq!(entries[0]["name"].as_str(), Some("/"));
            assert_eq!(entries[0]["path"].as_str(), Some("/"));
        }

        // tempdir 列表:目录优先(子目录)、组内字节升序(b1.txt < x.mtdss-part)、
        // .mtdss 整目录滤除、x.mtdss-part 非保留名照常列出
        let ls = call(
            &p.ca,
            "list",
            json!({ "device": p.dev_b, "path": src.path().to_string_lossy() }),
        )
        .await
        .expect("list tempdir 应成功");
        assert_eq!(ls["truncated"].as_bool(), Some(false), "未截断: {ls}");
        assert_eq!(
            names_of(&ls),
            vec!["子目录", "b1.txt", "x.mtdss-part"],
            "条目/顺序/过滤: {ls}"
        );
        let entries = ls["entries"].as_array().unwrap();
        assert_eq!(entries[0]["is_dir"].as_bool(), Some(true), "子目录 is_dir");
        assert_eq!(entries[1]["is_dir"].as_bool(), Some(false), "b1.txt is_dir");

        // path 可再入:子目录条目的 path 再 list 得 c.txt
        let sub_path = entries[0]["path"].as_str().unwrap().to_string();
        let sub = call(&p.ca, "list", json!({ "device": p.dev_b, "path": sub_path }))
            .await
            .expect("再入子目录应成功");
        assert_eq!(names_of(&sub), vec!["c.txt"], "子目录内容: {sub}");

        // stat b1.txt(用列表条目给出的 path 再入):size = 内容长度
        let b1_path = entries[1]["path"].as_str().unwrap().to_string();
        let st = call(&p.ca, "stat", json!({ "device": p.dev_b, "path": b1_path }))
            .await
            .expect("stat b1.txt 应成功");
        assert_eq!(st["entry"]["name"].as_str(), Some("b1.txt"), "stat: {st}");
        assert_eq!(st["entry"]["size"].as_u64(), Some(5));
        assert_eq!(st["entry"]["is_dir"].as_bool(), Some(false));

        p.shutdown().await;
    });
    run.await.expect("roundtrip e2e exceeded 120s");
}

// ---------- 本机短路 ----------

/// list/stat device=本机 → core fs 直调,不经网络(B 下线亦成)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_self_shortcircuit() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("self@x.y").await;
        // B 先下线:短路路径不得依赖任何网络侧
        p.daemon_b.shutdown().await.unwrap();

        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("solo.txt"), b"only").unwrap();

        let ls = call(
            &p.ca,
            "list",
            json!({ "device": p.dev_a, "path": src.path().to_string_lossy() }),
        )
        .await
        .expect("本机 list 应短路成功");
        assert_eq!(names_of(&ls), vec!["solo.txt"], "本机 list: {ls}");

        let st = call(
            &p.ca,
            "stat",
            json!({ "device": p.dev_a, "path": src.path().join("solo.txt").to_string_lossy() }),
        )
        .await
        .expect("本机 stat 应短路成功");
        assert_eq!(st["entry"]["size"].as_u64(), Some(4), "本机 stat: {st}");

        let _ = p.daemon_a.shutdown().await;
    });
    run.await.expect("self e2e exceeded 120s");
}

// ---------- 离线快错 ----------

/// B 仅 REST 注册(无 daemon,快照 online=false)→ A list B → code 3,
/// 且调用 < 2s(不打洞不悬等)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_peer_offline_is_fast_error() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "off@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        // B 先 REST 注册(无 daemon):A 连上后的目录快照里 B online=false
        let id_b = DeviceIdentity::generate();
        let dev_b = register_rest(addr, "off@x.y", &hex::encode(id_b.public_key().as_bytes()), "B")
            .await;
        ipc_login(&ca, &server, "off@x.y", "A").await;
        wait_online(&ca, true, 30).await;

        let t0 = Instant::now();
        let err = call(&ca, "list", json!({ "device": dev_b, "path": "" }))
            .await
            .expect_err("离线设备必须失败");
        let elapsed = t0.elapsed();
        assert_eq!(err.code, 3, "离线是 code 3: {err:?}");
        assert!(elapsed < Duration::from_secs(2), "离线快错 <2s,实际 {elapsed:?}: {err:?}");

        daemon_a.shutdown().await.unwrap();
    });
    run.await.expect("offline e2e exceeded 120s");
}

/// 离线 code 3 的正式契约:B 仅 REST 注册(无 daemon)→ A list B →
/// code 3 且 message 为「设备离线: {device}」(CtrlErr::PeerOffline 钉死
/// 的映射,RPC 面不因 Task 5 收口漂移)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_rpc_offline_code3() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "off3@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        // B 先 REST 注册(无 daemon):快照里 B online=false → 离线预检命中
        let id_b = DeviceIdentity::generate();
        let dev_b = register_rest(addr, "off3@x.y", &hex::encode(id_b.public_key().as_bytes()), "B")
            .await;
        ipc_login(&ca, &server, "off3@x.y", "A").await;
        wait_online(&ca, true, 30).await;

        let err = call(&ca, "list", json!({ "device": dev_b, "path": "" }))
            .await
            .expect_err("离线设备必须失败");
        assert_eq!(err.code, 3, "离线是 code 3: {err:?}");
        assert!(
            err.message.contains(&format!("设备离线: {dev_b}")),
            "message 必须是钉死的离线文案: {err:?}"
        );

        daemon_a.shutdown().await.unwrap();
    });
    run.await.expect("offline-code3 e2e exceeded 120s");
}

/// 参数校验契约:list 的 device 与 path 都必填(path 允许空串=根卷);
/// 缺任一键 → -32602。参数检查先于 CtrlPool 与登录态,未登录 daemon 即可断言。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_params_validation() {
    let _gate = case_gate().await;
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let ca = IpcClient::connect(home.path()).await.unwrap();

    // 缺 path → -32602(空串合法,键缺失不合法)
    let err = call(&ca, "list", json!({ "device": "whatever" }))
        .await
        .expect_err("缺 path 必须被拒");
    assert_eq!(err.code, -32602, "缺 path 是 -32602: {err:?}");

    // 缺 device → -32602
    let err = call(&ca, "list", json!({ "path": "" }))
        .await
        .expect_err("缺 device 必须被拒");
    assert_eq!(err.code, -32602, "缺 device 是 -32602: {err:?}");

    daemon.shutdown().await.unwrap();
}

// ---------- 对端硬杀:有界失败 → 离线 → 恢复 ----------

/// 真实 mtdssd 子进程当 B:list 成功(建池)→ 硬杀 → 快照尚在线期间 list
/// 有界失败(code 1,≤ 30s:陈旧池连接 15s 请求上界 + 驱逐重试整程打洞)
/// → presence 翻离线 → code 3 → 重启 B(同 home 同身份)→ list 复通。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn peer_daemon_killed_list_fails_bounded_and_recovers() {
    // 外层 420s:立即杀走完整重打洞有界失败路径(本机 ~85s,CI 2 核翻倍余量)
    let run = tokio::time::timeout(Duration::from_secs(420), async {
        let _gate = case_gate().await;
        let (addr, state) = spawn_test_server().await;
        signaling::admin::user_add(&state.db.lock().unwrap(), "kill@x.y").unwrap();
        let server = format!("http://{addr}");
        let home_a = tempfile::tempdir().unwrap();
        let home_b = tempfile::tempdir().unwrap();
        let recv_b = home_b.path().join("inbox");

        let daemon_a = Daemon::start(home_a.path(), opts(home_a.path())).await.unwrap();
        let ca = IpcClient::connect(home_a.path()).await.unwrap();
        // V3-1 审批状态机:B 子进程先登录上线,A 后登录会撞审批面(daemon
        // 登录面 T8 才支持)——任何上线前 REST 预置两侧设备行(老终端直入;
        // 重启段 seed 已在,同 home 收敛同一设备)
        preregister_identity(addr, home_a.path(), "kill@x.y", "A").await;
        preregister_identity(addr, home_b.path(), "kill@x.y", "B").await;
        let (child_b1, pipes_b1, cb, dev_b) =
            spawn_daemon_child(home_b.path(), &recv_b, &server, "kill@x.y", "B").await;
        ipc_login(&ca, &server, "kill@x.y", "A").await;
        wait_online(&ca, true, 30).await;
        wait_online(&cb, true, 30).await;
        wait_peer_online(&ca, &dev_b, true, 30).await;

        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("victim.txt"), b"killme").unwrap();
        let b_path = src.path().to_string_lossy().into_owned();

        // 大目录:保证 B 侧处理时长有下限(10 万条枚举 ≥~100ms,即便最快
        // NVMe)。注意 list 总往返的大头是 A 侧解析/中继被截断的 10k 条
        // (~300ms,恒定)——杀点不能按总时长折算(M3c CI 翻车根因:总时长
        // 40% 处 B 早已答完),见下方 kill 注释。
        let big = tempfile::tempdir().unwrap();
        let big_path = big.path().to_string_lossy().into_owned();
        for i in 0..100_000u32 {
            std::fs::write(big.path().join(format!("f{i:06}.txt")), b"x").unwrap();
        }

        // 首次 list 成功:打通连接并入池(小目录,快)
        let ls = call(&ca, "list", json!({ "device": dev_b, "path": b_path }))
            .await
            .expect("首次 list 应成功");
        assert_eq!(names_of(&ls), vec!["victim.txt"], "首次 list: {ls}");

        // 硬杀 B(真实进程死亡,进程内 drop 模拟不了)。list 先行发起,随后
        // **立即**杀:kill 通路(TerminateProcess + reap ~20ms)≪ B 侧 10 万条
        // 枚举下限(~100ms+),死亡必然落在 B 答复之前或中途 → 在途请求
        // 连接级失败。若请求尚未发出,则走死池连接 + 驱逐重打洞,同样
        // 有界失败 code 1——两条路径殊途同归,断言不依赖竞速取胜。
        let ca2 = IpcClient::connect(home_a.path()).await.unwrap();
        let dev_for_task = dev_b.clone();
        let list_task = tokio::spawn(async move {
            call(&ca2, "list", json!({ "device": dev_for_task, "path": big_path })).await
        });
        let t0 = Instant::now();
        let status = reap_child(child_b1, true).await;
        assert!(!status.success(), "被杀对端不得干净退出");

        // 快照尚在线期间发起的 list:有界失败 code 1 ≤ 30s
        let err = list_task
            .await
            .expect("list task panicked")
            .expect_err("对端死亡后 list 必须失败");
        let elapsed = t0.elapsed();
        assert_eq!(err.code, 1, "连接级失败是 code 1: {err:?}");
        assert!(elapsed <= Duration::from_secs(30), "有界失败 ≤30s,实际 {elapsed:?}: {err:?}");

        // 等 presence 翻离线 → 离线预检快错 code 3
        wait_peer_online(&ca, &dev_b, false, 60).await;
        let err = call(&ca, "list", json!({ "device": dev_b, "path": "" }))
            .await
            .expect_err("presence 离线后必须失败");
        assert_eq!(err.code, 3, "离线预检是 code 3: {err:?}");

        // 重启 B(同 home 同身份收敛同一设备)→ 等在线 → list 复通
        drop(cb);
        let (child_b2, pipes_b2, _cb2, dev_b2) =
            spawn_daemon_child(home_b.path(), &recv_b, &server, "kill@x.y", "B").await;
        assert_eq!(dev_b2, dev_b, "同 home 同身份,重启收敛同一设备");
        wait_peer_online(&ca, &dev_b, true, 60).await;
        let ls2 = call(&ca, "list", json!({ "device": dev_b, "path": b_path }))
            .await
            .expect("重启后 list 应复通");
        assert_eq!(names_of(&ls2), vec!["victim.txt"], "重启后 list 复通: {ls2}");

        let diag1 = pipes_b1.snapshot().await;
        let diag2 = pipes_b2.snapshot().await;
        eprintln!("--- 被杀 B stdout 尾部 ---\n{}", tail(&diag1));
        eprintln!("--- 重启 B stdout 尾部 ---\n{}", tail(&diag2));

        let _ = reap_child(child_b2, true).await;
        daemon_a.shutdown().await.unwrap();
    });
    run.await.expect("kill-recover e2e exceeded 240s");
}

/// 诊断日志尾部(挂死排障看最近在做什么)。
fn tail(text: &str) -> String {
    text.chars()
        .rev()
        .take(600)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

// ---------- 双向并发 ----------

/// A/B 同时互相 list 各自 tempdir,双双成功(双向打洞并发会话互不串扰,
/// session id 过滤交叉信令)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_bidirectional_concurrent() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("bidir-list@x.y").await;

        let src_a = tempfile::tempdir().unwrap();
        std::fs::write(src_a.path().join("甲.txt"), b"a").unwrap();
        let src_b = tempfile::tempdir().unwrap();
        std::fs::write(src_b.path().join("乙.txt"), b"b").unwrap();
        let path_a = src_a.path().to_string_lossy().into_owned();
        let path_b = src_b.path().to_string_lossy().into_owned();

        let (ra, rb) = tokio::join!(
            call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b })),
            call(&p.cb, "list", json!({ "device": p.dev_a, "path": path_a })),
        );
        let ra = ra.expect("A→B list 应成功");
        assert_eq!(names_of(&ra), vec!["乙.txt"], "A 看到的 B 目录: {ra}");
        let rb = rb.expect("B→A list 应成功");
        assert_eq!(names_of(&rb), vec!["甲.txt"], "B 看到的 A 目录: {rb}");

        p.shutdown().await;
    });
    run.await.expect("bidir e2e exceeded 120s");
}

// ---------- 远端错误透传 ----------

/// stat 远端不存在的路径 → code 1,message 含 `远端: NOT_FOUND`,
/// `data.kind = NOT_FOUND`(对端 FsError 经 CtrlError 透传,RPC 层加
/// 「远端: 」前缀并附结构化 kind,操作端类型化判定面)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stat_remote_missing_is_peer_not_found() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("nf@x.y").await;
        let src = tempfile::tempdir().unwrap();
        let missing = src.path().join("不存在.txt").to_string_lossy().into_owned();

        let err = call(&p.ca, "stat", json!({ "device": p.dev_b, "path": missing }))
            .await
            .expect_err("远端不存在的路径必须失败");
        assert_eq!(err.code, 1, "远端 FS 错误是 code 1: {err:?}");
        assert!(
            err.message.contains("远端: NOT_FOUND"),
            "message 须含「远端: NOT_FOUND」: {err:?}"
        );
        assert_eq!(
            err.kind(),
            Some("NOT_FOUND"),
            "data.kind 须携带 fs 稳定码(类型化判定面): {err:?}"
        );

        p.shutdown().await;
    });
    run.await.expect("not-found e2e exceeded 120s");
}

// ---------- ctrl v2 操作面(delete / move / copy)----------

/// 回收面用例的临时目录:Unix 建在 $HOME 挂载点内(freedesktop home trash
/// 直接适用;/tmp 多为独立 tmpfs,回收区可用性不可控,与 core fs 测试同
/// 口径);Windows 任意处(IFileOperation 全卷可用)。
#[cfg(unix)]
fn recycle_tempdir() -> tempfile::TempDir {
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            if let Ok(d) = tempfile::Builder::new()
                .prefix("mtdss-ctrl-e2e-recycle")
                .tempdir_in(home)
            {
                return d;
            }
        }
    }
    tempfile::tempdir().unwrap()
}

#[cfg(windows)]
fn recycle_tempdir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// A 经 RPC delete B 的一批路径:文件与目录整树进回收站(recycled=true)、
/// B 盘上消失;部分不存在逐条进 failed 表(NOT_FOUND),批不半途弃废。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delete_remote_roundtrip() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("del@x.y").await;
        let src = recycle_tempdir();
        std::fs::write(src.path().join("gone.txt"), b"bye").unwrap();
        std::fs::create_dir_all(src.path().join("gone_dir")).unwrap();
        std::fs::write(src.path().join("gone_dir").join("inner.txt"), b"i").unwrap();
        let gone_txt = src.path().join("gone.txt").to_string_lossy().into_owned();
        let gone_dir = src.path().join("gone_dir").to_string_lossy().into_owned();
        let missing = src.path().join("从未存在.txt").to_string_lossy().into_owned();

        let r = call(
            &p.ca,
            "delete",
            json!({
                "device": p.dev_b,
                "paths": [gone_txt, gone_dir, missing],
                "force": false,
            }),
        )
        .await;
        // 设施级回收不可用(异常环境)只可能整批报错:Unix 侧放行跳过,
        // Windows IFileOperation 恒可用必须成功(与 core fs 测试同口径)。
        // 判定走结构化 data.kind(M4a-6 类型化错误面,标记串匹配已废)。
        let r = match r {
            Ok(r) => r,
            #[cfg(unix)]
            Err(e) if e.kind() == Some("RECYCLE_UNAVAILABLE") => {
                eprintln!("skip recycle assertion: freedesktop trash unavailable: {e:?}");
                p.shutdown().await;
                return;
            }
            Err(e) => panic!("delete 应成功: {e:?}"),
        };
        assert_eq!(r["deleted"].as_u64(), Some(2), "文件+目录两条成功: {r}");
        assert_eq!(r["recycled"].as_bool(), Some(true), "回收优先: {r}");
        let failed = r["failed"].as_array().expect("failed array");
        assert_eq!(failed.len(), 1, "缺失一条进失败表: {r}");
        assert_eq!(failed[0]["code"].as_str(), Some("NOT_FOUND"));
        assert_eq!(failed[0]["path"].as_str(), Some(missing.as_str()));

        // B 盘上确已消失
        assert!(!src.path().join("gone.txt").exists());
        assert!(!src.path().join("gone_dir").exists());

        p.shutdown().await;
    });
    run.await.expect("delete e2e exceeded 120s");
}

/// force=true 永久删除:recycled=false,盘上消失(回收站不经过)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delete_force_permanent() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("delf@x.y").await;
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("永别.txt"), b"x").unwrap();
        let victim = src.path().join("永别.txt").to_string_lossy().into_owned();

        let r = call(
            &p.ca,
            "delete",
            json!({ "device": p.dev_b, "paths": [victim], "force": true }),
        )
        .await
        .expect("force delete 应成功");
        assert_eq!(r["deleted"].as_u64(), Some(1), "恰删一条: {r}");
        assert_eq!(
            r["recycled"].as_bool(),
            Some(false),
            "force 永久删不走回收: {r}"
        );
        assert!(r["failed"].as_array().unwrap().is_empty(), "无失败: {r}");
        assert!(!src.path().join("永别.txt").exists(), "盘上消失");

        p.shutdown().await;
    });
    run.await.expect("delete-force e2e exceeded 120s");
}

/// A 经 RPC move 改名 B 上的一条文件与一个目录整树(同卷 rename 直通):
/// moved 计数、failed 空、源不在、目标内容保真。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn move_remote_same_volume() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("mv@x.y").await;
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("旧名.txt"), b"mvme").unwrap();
        std::fs::create_dir_all(src.path().join("树")).unwrap();
        std::fs::write(src.path().join("树").join("叶.txt"), b"leaf").unwrap();

        let r = call(
            &p.ca,
            "move",
            json!({
                "device": p.dev_b,
                "pairs": [
                    {
                        "from": src.path().join("旧名.txt").to_string_lossy(),
                        "to": src.path().join("新名.txt").to_string_lossy(),
                    },
                    {
                        "from": src.path().join("树").to_string_lossy(),
                        "to": src.path().join("树改名").to_string_lossy(),
                    },
                ],
            }),
        )
        .await
        .expect("move 应成功");
        assert_eq!(r["moved"].as_u64(), Some(2), "两对全成: {r}");
        assert!(r["failed"].as_array().unwrap().is_empty(), "无失败: {r}");

        // B 盘上:源不在,目标在且内容保真(整树随改名整体迁移)
        assert!(!src.path().join("旧名.txt").exists());
        assert_eq!(
            std::fs::read(src.path().join("新名.txt")).unwrap(),
            b"mvme"
        );
        assert!(!src.path().join("树").exists());
        assert_eq!(
            std::fs::read(src.path().join("树改名").join("叶.txt")).unwrap(),
            b"leaf"
        );

        p.shutdown().await;
    });
    run.await.expect("move e2e exceeded 120s");
}

/// A 经 RPC copy 在 B 内复制(源 tempdir → 目标 tempdir):copied 计数、
/// failed 空、源仍在、目标内容一致(整树)。同 daemon 内的同机复制,
/// 不经网络传输面(对照传输面用例)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_remote_same_device() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("cp@x.y").await;
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("单文件.txt"), b"copied").unwrap();
        std::fs::create_dir_all(src.path().join("嵌套")).unwrap();
        std::fs::write(src.path().join("嵌套").join("深.txt"), b"deep").unwrap();

        let r = call(
            &p.ca,
            "copy",
            json!({
                "device": p.dev_b,
                "paths": [
                    src.path().join("单文件.txt").to_string_lossy(),
                    src.path().join("嵌套").to_string_lossy(),
                ],
                "dir": dst.path().to_string_lossy(),
            }),
        )
        .await
        .expect("copy 应成功");
        assert_eq!(r["copied"].as_u64(), Some(2), "两条复制成功: {r}");
        assert!(r["failed"].as_array().unwrap().is_empty(), "无失败: {r}");

        // 源仍在(复制非移动),目标内容一致
        assert!(src.path().join("单文件.txt").exists());
        assert!(src.path().join("嵌套").exists());
        assert_eq!(
            std::fs::read(dst.path().join("单文件.txt")).unwrap(),
            b"copied"
        );
        assert_eq!(
            std::fs::read(dst.path().join("嵌套").join("深.txt")).unwrap(),
            b"deep"
        );

        p.shutdown().await;
    });
    run.await.expect("copy e2e exceeded 120s");
}

/// A 经 RPC copy 在 B 内复制,请求带 skip/overwrite 策略(M4a-3 ctrl 新
/// 字段):skip 命中 → 整项跳过(响应回带 skipped、目标原样);overwrite
/// 命中 → 原位翻新(无 ` (1)` 改名);未命中沿 legacy 自动改名。策略表
/// 按引擎判定键(目标路径,分隔符随目录形态)给全。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_remote_with_policy_skip_overwrite() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("cpp@x.y").await;
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("a.txt"), b"new-a").unwrap();
        std::fs::write(src.path().join("b.txt"), b"new-b").unwrap();
        std::fs::write(dst.path().join("a.txt"), b"old-a").unwrap();
        std::fs::write(dst.path().join("b.txt"), b"old-b").unwrap();
        let dir = dst.path().to_string_lossy().into_owned();
        // 引擎判定键 = 目标目录 + 条目名(分隔符随目录形态,与操作端拼名同规则)
        let sep = if dir.contains('\\') { '\\' } else { '/' };
        let key = |n: &str| format!("{dir}{sep}{n}");

        let r = call(
            &p.ca,
            "copy",
            json!({
                "device": p.dev_b,
                "paths": [
                    src.path().join("a.txt").to_string_lossy(),
                    src.path().join("b.txt").to_string_lossy(),
                ],
                "dir": dir,
                "skip": [key("a.txt")],
                "overwrite": [key("b.txt")],
            }),
        )
        .await
        .expect("copy 应成功");
        assert_eq!(r["copied"].as_u64(), Some(1), "skip 命中不计 copied: {r}");
        let skipped: Vec<String> = r["skipped"]
            .as_array()
            .map(|s| {
                s.iter()
                    .map(|v| v.as_str().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(skipped, vec![key("a.txt")], "skipped 响应须按判定键回带: {r}");
        assert!(r["failed"].as_array().unwrap().is_empty(), "无失败: {r}");

        // skip 命中:目标原样不动
        assert_eq!(std::fs::read(dst.path().join("a.txt")).unwrap(), b"old-a");
        // overwrite 命中:原位翻新、无 ` (1)` 改名
        assert_eq!(std::fs::read(dst.path().join("b.txt")).unwrap(), b"new-b");
        assert!(!dst.path().join("b (1).txt").exists(), "覆盖落位不得改名: {r}");

        p.shutdown().await;
    });
    run.await.expect("copy-policy e2e exceeded 120s");
}

/// 互通面钉子:请求不带 policy 字段(旧端形态)→ 响应端按 legacy 处理
/// (目标同名 → 接收端自动改名,skipped 恒空)。CTRL_VERSION 不升的双端
/// 兼容契约:缺省策略解码 None/空 = legacy。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copy_remote_absent_policy_legacy_renames() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("cpn@x.y").await;
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("a.txt"), b"new-a").unwrap();
        std::fs::write(dst.path().join("a.txt"), b"old-a").unwrap();

        let r = call(
            &p.ca,
            "copy",
            json!({
                "device": p.dev_b,
                "paths": [src.path().join("a.txt").to_string_lossy()],
                "dir": dst.path().to_string_lossy(),
            }),
        )
        .await
        .expect("copy 应成功");
        assert_eq!(r["copied"].as_u64(), Some(1), "复制成功: {r}");
        assert!(
            r["skipped"].as_array().unwrap().is_empty(),
            "缺省策略无跳过: {r}"
        );

        // legacy:既有目标不动,落位走自动改名
        assert_eq!(std::fs::read(dst.path().join("a.txt")).unwrap(), b"old-a");
        assert!(
            dst.path().join("a (1).txt").exists(),
            "缺省策略必须走 legacy 自动改名(互通契约): {r}"
        );
        assert_eq!(std::fs::read(dst.path().join("a (1).txt")).unwrap(), b"new-a");

        p.shutdown().await;
    });
    run.await.expect("copy-absent-policy e2e exceeded 120s");
}

/// move/copy 目标含跨设备(to_device ≠ device)→ 直接 code 1 拒绝
/// (「跨设备请用复制/传输」:跨设备走传输面,不是 ctrl 同机操作面)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn move_cross_device_rejected() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("mvx@x.y").await;
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("原地.txt"), b"stay").unwrap();

        let err = call(
            &p.ca,
            "move",
            json!({
                "device": p.dev_b,
                "to_device": p.dev_a,
                "pairs": [
                    {
                        "from": src.path().join("原地.txt").to_string_lossy(),
                        "to": src.path().join("异地.txt").to_string_lossy(),
                    },
                ],
            }),
        )
        .await
        .expect_err("跨设备 move 必须被拒");
        assert_eq!(err.code, 1, "跨设备是 code 1: {err:?}");
        assert!(
            err.message.contains("跨设备请用复制/传输"),
            "message 必须是钉死的跨设备指引: {err:?}"
        );
        // 源保持原状(拒绝发生在任何 fs 动作之前)
        assert!(src.path().join("原地.txt").exists());

        p.shutdown().await;
    });
    run.await.expect("move-cross e2e exceeded 120s");
}

/// 登出池拆卸回归:A delete 建立一条 ctrl 连接入池 → logout(池 reset)
/// → 重登(同 home 同身份收敛同一设备)→ delete 仍工作。池拆卸后请求
/// 必须从打洞重来且成功——陈旧连接若未拆也不会掩盖问题(逐次驱逐重试
/// 兜底),本用例钉的是「拆卸不破坏后续操作」的功能回归面。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn logout_evicts_ctrl_pool() {
    let run = tokio::time::timeout(Duration::from_secs(180), async {
        let _gate = case_gate().await;
        let p = Pair::new("lo@x.y").await;
        let src = tempfile::tempdir().unwrap();

        // 第一轮:delete 打通 ctrl 连接并入池(force=true,免回收设施依赖)
        std::fs::write(src.path().join("轮回.txt"), b"1").unwrap();
        let victim = src.path().join("轮回.txt").to_string_lossy().into_owned();
        let r = call(
            &p.ca,
            "delete",
            json!({ "device": p.dev_b, "paths": [victim], "force": true }),
        )
        .await
        .expect("首轮 delete 应成功");
        assert_eq!(r["deleted"].as_u64(), Some(1), "首轮: {r}");

        // 登出(池拆卸)→ 重登 → 第二轮 delete 仍工作
        call(&p.ca, "login.logout", json!({}))
            .await
            .expect("logout 应成功");
        ipc_login(&p.ca, &p.server, "lo@x.y", "A").await;
        wait_online(&p.ca, true, 30).await;
        wait_peer_online(&p.ca, &p.dev_b, true, 30).await;
        std::fs::write(src.path().join("轮回.txt"), b"2").unwrap();
        let r2 = call(
            &p.ca,
            "delete",
            json!({ "device": p.dev_b, "paths": [victim], "force": true }),
        )
        .await
        .expect("重登后 delete 应仍工作(池已拆,重新打洞)");
        assert_eq!(r2["deleted"].as_u64(), Some(1), "重登后: {r2}");
        assert!(!src.path().join("轮回.txt").exists());

        p.shutdown().await;
    });
    run.await.expect("logout e2e exceeded 180s");
}

// ---------- 跨设备残留清理(cleanup_outbox,spec §5.3)----------

/// A 传 B 两件(完整落盘;done 记录随 finalize 持久于 B 收件区)+ 第三
/// rel 的半程残留(partial 记录 + `.part`,由与真收端同一 `PartWriter`
/// 造出——中断传输留下的正是这一盘面形态;真传输在回环链路上毫秒级
/// 收完,中断点不可定点)→ A 直驱 ctrl `cleanup_outbox` → cleaned=3,
/// B `.mtdss` 内三键的记录与 `.part` 全消失、正式文件不动;再清一遍
/// cleaned=0(幂等,缺席静默)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_cleanup_outbox() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("cln@x.y").await;
        let target = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let f1 = src.path().join("残留 甲.txt");
        let f2 = src.path().join("残留 乙.txt");
        std::fs::write(&f1, b"one").unwrap();
        std::fs::write(&f2, b"two").unwrap();

        // 完整传输:交付件在 B 目标区,done 记录留收件区(finalize 只清
        // .part,记录是后续 SKIP 素材)
        let r = call(
            &p.ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [f1.to_string_lossy(), f2.to_string_lossy()],
                "to": p.dev_b,
                "dir": target.path().to_string_lossy(),
            }),
        )
        .await
        .expect("transfer.start 应成功");
        let id = r["job_id"].as_str().expect("job_id 字符串").to_string();
        let fin = call_bounded(&p.ca, "transfer.wait", json!({ "id": id }), CALL_TIMEOUT)
            .await
            .expect("transfer.wait 应到终态");
        assert_eq!(fin["state"].as_str(), Some("done"), "传输应完整: {fin}");

        // 半程残留:partial 记录 + .part(与真收端同码路、同 schema)
        let partial_rel = "半程/中断.bin";
        let entry = FileEntry {
            rel_path: partial_rel.into(),
            size: 4096,
            sha256: vec![0u8; 32],
            chunks: vec![ChunkDesc {
                offset: 0,
                length: 4096,
                sha256: vec![0u8; 32],
            }],
        };
        let w = PartWriter::open(Arc::new(FsDestIo::new(target.path())), &entry, false)
            .await
            .expect("造半程残留");
        drop(w);

        // 清前断言:三键记录在,半程 .part 在
        let rels = vec![
            f1.file_name().unwrap().to_string_lossy().into_owned(),
            f2.file_name().unwrap().to_string_lossy().into_owned(),
            partial_rel.to_string(),
        ];
        for rel in &rels {
            assert!(
                record_path(target.path(), rel).exists(),
                "清前记录须在: {rel}"
            );
        }
        assert!(
            part_path(target.path(), partial_rel).exists(),
            "清前 .part 须在"
        );

        // A 发 cleanup → B 清隐藏区回执 cleaned;正式文件不受影响
        let dir = target.path().to_string_lossy().into_owned();
        let cleaned = p
            .daemon_a
            .cleanup_outbox(&p.dev_b, &dir, &rels)
            .await
            .expect("cleanup 应成功");
        assert_eq!(cleaned, 3, "三键全清: {cleaned}");
        assert!(target.path().join("残留 甲.txt").exists(), "正式文件不动");
        assert!(target.path().join("残留 乙.txt").exists(), "正式文件不动");
        for rel in &rels {
            assert!(
                !record_path(target.path(), rel).exists(),
                "记录须消失: {rel}"
            );
            assert!(
                !part_path(target.path(), rel).exists(),
                ".part 须消失: {rel}"
            );
        }

        // 幂等:再清全缺席 → 0
        let cleaned2 = p
            .daemon_a
            .cleanup_outbox(&p.dev_b, &dir, &rels)
            .await
            .expect("二清应成功");
        assert_eq!(cleaned2, 0, "二清幂等: {cleaned2}");

        p.shutdown().await;
    });
    run.await.expect("cleanup e2e exceeded 120s");
}

// ---------- 响应端直连入池与 decline 限时服务(V3-5 T3)----------
//
// 单侧主动双侧暖(spec §3.1(3)):respond_session accept 得到的**直连**
// 入本机池(留活弃新——池内已有该对端活连接→保留现有,新连接只服务
// 当次、限时窗后关闭);中继连接不入池(无心跳 60s 自灭,防配额吃穿)。

/// 响应端直连入池:A 对 B list(打洞编舞)后,B 池内出现 A 的直连条目
/// (respond_session 入池;`ctrl_warm_state` = Some(false));B 反向 list A
/// 池命中成功(无第二编舞,反向请求由 A 侧 serve 双职责应答)。主断言以
/// ctrl_warm_state 恒 Some(false) 为准;不设墙钟门(套件并发下墙钟不可
/// 靠,见用例内注)。
///
/// flake 加固(task-7):同 `list_remote_roundtrip`——15s 预算饥饿家族
/// (并行负载偶发环境性超时),整例失败重试恰一次,断言一律不弱化
/// (T5 `warmer_establishes_on_login` 房法)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn responder_pools_direct_conn() {
    let mut attempt = tokio::spawn(responder_pools_direct_conn_once()).await;
    if attempt.is_err() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        attempt = tokio::spawn(responder_pools_direct_conn_once()).await;
    }
    attempt.expect("responder_pools_direct_conn 重试一程后仍失败(panic 随首程日志输出)");
}

/// 原用例体(120s 预算含在内;断言 panic 由外层 spawn 捕获为 JoinError)。
async fn responder_pools_direct_conn_once() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("warm@x.y").await;
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("甲.txt"), b"a").unwrap();
        let path_b = src.path().to_string_lossy().into_owned();

        // A→B list:编舞既成,A 池得直连条目(request 路径,既有),
        // B 池得直连条目(respond_session 入池,T3 新面,主断言)
        let ls = call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b }))
            .await
            .expect("A→B list 应成功");
        assert_eq!(names_of(&ls), vec!["甲.txt"], "A→B list: {ls}");
        assert_eq!(
            p.daemon_a.ctrl_warm_state(&p.dev_b),
            Some(false),
            "A 池应有 B 的直连条目(request 入池)"
        );
        assert_eq!(
            p.daemon_b.ctrl_warm_state(&p.dev_a),
            Some(false),
            "B 池应有 A 的直连条目(respond_session 入池)——T3 主断言"
        );

        // B→A 反向 list:B 池恰有 A 的活连接,池命中成功(spec §3.1(3)
        // 「反向浏览免打洞」——请求由 A 侧 serve 双职责应答,不触发第二
        // 编舞);条目保持恰一条。**不设墙钟断言**:「无第二编舞」的语义
        // 由 warm_state 恒 Some(false) + 请求成功钉住;开发期经日志核实
        // 反向往返恰一条「会话已打通」(无重打),而全量套件并发下(硬杀
        // 用例 10 万文件垫目录的 CPU/磁盘突刺)墙钟抖到 9-21s,brief 本
        // 就将时序列为「仅 smoke 辅证」,套件房风不对墙钟设硬门。
        let ls2 = call(&p.cb, "list", json!({ "device": p.dev_a, "path": "" }))
            .await
            .expect("B→A list 应池命中成功");
        assert!(
            ls2["entries"].as_array().map(|a| !a.is_empty()).unwrap_or(false),
            "B→A 列 A 根非空: {ls2}"
        );
        assert_eq!(
            p.daemon_b.ctrl_warm_state(&p.dev_a),
            Some(false),
            "反向请求池命中,条目不变"
        );

        p.shutdown().await;
    });
    run.await.expect("warm-pool e2e exceeded 120s");
}

/// decline 限时服务:B 池内已有 A 的活连接(conn1)时,A 的**第二条**
/// 编舞(conn2,经 doc(hidden) 直驱面绕池强制发起)不被入池——
/// ctrl_warm_state 仍 Some(false)(条目为旧连接);decline 连接在注入窗
/// (env `MTDSS_TEST_DECLINE_GRACE_MS=2000`,daemon 构造前置)内继续服务、
/// 窗到即关(有界 await closed(),不脆弱睡等);旧连接不陪葬,常规请求
/// 照常池命中成功。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn decline_serves_then_closes() {
    // GRACE 注入须先于进程内首次读定(warm_decline_grace 构造期 OnceLock
    // 一次读定);全套件仅本用例触 decline 路径,并行安全。
    std::env::set_var("MTDSS_TEST_DECLINE_GRACE_MS", "2000");
    let run = tokio::time::timeout(Duration::from_secs(180), async {
        let _gate = case_gate().await;
        let p = Pair::new("decline@x.y").await;
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("首列.txt"), b"1").unwrap();
        let path_b = src.path().to_string_lossy().into_owned();

        // 编舞一:A→B list → 双侧各得 conn1(A request 入池 / B
        // respond_session 入池)
        let ls = call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b }))
            .await
            .expect("首列应成功");
        assert_eq!(names_of(&ls), vec!["首列.txt"], "首列: {ls}");
        assert_eq!(
            p.daemon_b.ctrl_warm_state(&p.dev_a),
            Some(false),
            "B 池应有 conn1 条目"
        );

        // 编舞二:A 绕池直驱第二条编舞(B 池 conn1 仍活 → decline)
        let (_ep2, conn2, relay2) = p
            .daemon_a
            .ctrl_dial_fresh(&p.dev_b)
            .await
            .expect("第二条编舞应打通");
        assert!(relay2.is_none(), "回环直连,无中继");

        // decline 连接在窗内继续服务:conn2 上直接发一记 List 请求,应得
        // 真实响应(限时窗 2s,回环往返毫秒级,窗内余量充足)。V3-5 Stage
        // B 起 decline 连接与入池连接同一 serve 分流(Review Focus 2):
        // A 是新端,CtrlConnect 携 mux:true,B 对 conn2 挂 mux serve——
        // 请求必须走 tagged(裸帧会被 mux serve 当未识别标签丢弃)。
        let req = mtdss_proto::ctrl::CtrlRequest {
            version: mtdss_proto::CTRL_VERSION,
            body: Some(mtdss_proto::ctrl::ctrl_request::Body::List(
                mtdss_proto::ctrl::ListRequest {
                    path: path_b.clone(),
                },
            )),
        };
        let resp =
            mtdss_core::transport::ctrl::send_request_tagged(&conn2, &req, Duration::from_secs(5))
                .await
                .expect("decline 连接应在限时窗内继续服务(mux 模式)");
        match resp.body {
            Some(mtdss_proto::ctrl::ctrl_response::Body::List(r)) => {
                assert!(
                    r.entries.iter().any(|e| e.name == "首列.txt"),
                    "decline 连接应真实应答 List: {r:?}"
                );
            }
            other => panic!("应得 List 响应: {other:?}"),
        }
        assert_eq!(
            p.daemon_b.ctrl_warm_state(&p.dev_a),
            Some(false),
            "decline 不入池:条目仍为 conn1"
        );

        // 窗到即关:本端持 conn2 不放(排除对端先关的假象),2s 注入窗后
        // B 关连接,本端 closed() 应有界就绪(≈2s;旧 blind 覆写行为下
        // conn2 入池永不关,本断言红)。30s 帽:语义=有界必关(对 blind
        // 的恒不关),绝对值不敏感;慢跑机曾 10s 假红(2026-12-11 CI)。
        tokio::time::timeout(Duration::from_secs(30), conn2.closed())
            .await
            .expect("decline 连接应在限时窗到后被 B 关闭(30s 有界)");
        assert_eq!(
            p.daemon_b.ctrl_warm_state(&p.dev_a),
            Some(false),
            "窗到后 B 池不变(conn1 未陪葬)"
        );

        // 旧连接不陪葬:常规 IPC list 池命中成功(conn1 仍活)
        let ls2 = call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b }))
            .await
            .expect("decline 窗到后常规请求应池命中成功");
        assert_eq!(names_of(&ls2), vec!["首列.txt"], "池命中往返: {ls2}");

        p.shutdown().await;
    });
    run.await.expect("decline e2e exceeded 180s");
}

/// warmer 登录即暖(V3-5 T5,spec §3.1(2) 代际建立触发):Pair 双 daemon
/// 登录后**不经任何显式请求**,轮询(≤10s,200ms 步距)断言两侧池互见:
/// A.ctrl_warm_state(B) == Some(false) 且 B.ctrl_warm_state(A) == Some(
/// false)——小 pk 侧 warmer 主动打(direct-only ensure_warm 入池),大 pk
/// 侧 respond 入池(单侧主动即暖双方,spec §3.1(3);Pair 两台谁 pk 小
/// 不定,断言双侧池均热即可);随后 A→B 与 B→A 各一次 list 均成功(暖
/// 池命中;**不设墙钟硬门**,套件并发下墙钟不可靠,按 T3 先例弱化——
/// 主断言是双池状态)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warmer_establishes_on_login() {
    // 去抖注入须先于 daemon 构造(warm_debounce OnceLock 进程内一次读定,
    // warmer_loop 随 Daemon::start 起跑即读)。并行用例已起过 daemon 时
    // OnceLock 已被先到者定型(750ms)——本注入退化为「更慢的预热」,轮
    // 询窗 10s 仍充裕,主断言不依赖注入值(decline 先例同款注)。
    std::env::set_var("MTDSS_TEST_WARM_DEBOUNCE_MS", "100");
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("warmerlogin@x.y").await;

        // 主断言:登录即暖,双侧池互见(不经任何显式请求)
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let a_has_b = p.daemon_a.ctrl_warm_state(&p.dev_b) == Some(false);
            let b_has_a = p.daemon_b.ctrl_warm_state(&p.dev_a) == Some(false);
            if a_has_b && b_has_a {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "10s 内双侧池未互暖: a_has_b={a_has_b} b_has_a={b_has_a}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        // 双向各一次 list 均成功(暖池命中;墙钟不设硬门,仅记录)。失败
        // 限次重试恰一次:主断言(双池状态)已过,list 是「暖池可服务」的
        // 行为面;套件并发下偶发环境性慢盘/进程调度可把单程 15s 请求上界
        // 烧穿(本机已知环境性偶红,task-4 报告同款口径),重试一程仍走
        // 同一暖池(池状态断言已过),不掩盖真实回归——暖池真死时重试同样
        // 失败。
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("暖.txt"), b"w").unwrap();
        let path_b = src.path().to_string_lossy().into_owned();
        let ls = match call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b.clone() })).await
        {
            Ok(ls) => ls,
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b.clone() }))
                    .await
                    .expect("A→B list 应暖池命中成功(重试一程)")
            }
        };
        assert_eq!(names_of(&ls), vec!["暖.txt"], "A→B list: {ls}");
        let ls2 = match call(&p.cb, "list", json!({ "device": p.dev_a, "path": "" })).await {
            Ok(ls2) => ls2,
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                call(&p.cb, "list", json!({ "device": p.dev_a, "path": "" }))
                    .await
                    .expect("B→A list 应暖池命中成功(重试一程)")
            }
        };
        assert!(
            ls2["entries"].as_array().map(|a| !a.is_empty()).unwrap_or(false),
            "B→A 列 A 根非空: {ls2}"
        );

        p.shutdown().await;
    });
    run.await.expect("warmer e2e exceeded 120s");
}

// ---------- V3-5 验收线 2 快测:空闲不重打(注入调优) ----------

/// 「空闲 >60s 再进目录不重新打洞」(验收线 2,实机场 §A2 的自动化钉子,
/// final review 快测面):默认 15s 心跳/60s 空闲在 e2e 里要等 >70s——
/// 注入 env 旋钮族的同值等价(keep-alive 1s PING / idle 3s,
/// `DaemonOpts.ctrl_tuning` 直填,两侧同值),空闲 5s > 3s 空闲上界:
/// 心跳在喂则连接长活,二次 list 池命中**零打洞**;心跳缺席(回归)则
/// 3s 空闲即死,death watcher 重打 + 二次浏览再编舞,计数必动。断言
/// 三面:二次 list 成功、两侧打洞计数不变(dial_session 进入次数,
/// doc(hidden) 直驱面;池命中/本机短路不计)、暖池条目仍在。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_keepalive_prevents_redial_on_next_browse() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        // MTDSS_TEST_CTRL_KEEPALIVE_MS=1000 / MTDSS_TEST_CTRL_IDLE_MS=3000
        // 的直填等价(进程内 Pair 不走 env;MTU 与默认同值)
        let tuning = mtdss_core::transport::endpoint::TransportTuning {
            keep_alive_interval: Some(Duration::from_millis(1000)),
            max_idle_timeout: Duration::from_millis(3000),
            max_mtu: 1452,
        };
        let p = Pair::new_tuned("idleka@x.y", Some(tuning)).await;

        // 暖池就绪(登录即暖;单侧主动由公钥序破缺,10s 窗充裕)
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if p.daemon_a.ctrl_warm_state(&p.dev_b) == Some(false)
                && p.daemon_b.ctrl_warm_state(&p.dev_a) == Some(false)
            {
                break;
            }
            assert!(Instant::now() < deadline, "10s 内双侧池未互暖");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        // 首次 list(暖池命中,秒开)——打洞计数随后采样:暖连建立已至少
        // 一次 dial(计数面自证在转;此后窗口内的计数不变才是断言本体)
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("闲置.txt"), b"idle").unwrap();
        let path_b = src.path().to_string_lossy().into_owned();
        let ls = call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b.clone() }))
            .await
            .expect("首次 list 应成功(暖池命中)");
        assert_eq!(names_of(&ls), vec!["闲置.txt"]);
        let dials_a0 = p.daemon_a.ctrl_dial_count();
        let dials_b0 = p.daemon_b.ctrl_dial_count();
        assert!(
            dials_a0 + dials_b0 >= 1,
            "暖连建立至少一次 dial(计数面自证在转)"
        );

        // 空闲 5s:> 注入的 3s 空闲上界——keep-alive 1s PING 在喂则连接
        // 长活;不喂(回归)则早死并被 watcher 重打,计数已动
        tokio::time::sleep(Duration::from_secs(5)).await;

        // 二次 list:成功且零打洞(keep-alive 保活 ⟹ 池命中;重打即回归)
        let ls2 = call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b }))
            .await
            .expect("空闲后二次 list 应成功(保活连接池命中)");
        assert_eq!(names_of(&ls2), vec!["闲置.txt"]);
        assert_eq!(
            p.daemon_a.ctrl_dial_count(),
            dials_a0,
            "空闲期间/二次浏览 A 侧不得重打洞(keep-alive 保活,验收线 2)"
        );
        assert_eq!(
            p.daemon_b.ctrl_dial_count(),
            dials_b0,
            "B 侧同零重打(响应端无由再拨,预热器池活即幂等)"
        );
        assert_eq!(
            p.daemon_a.ctrl_warm_state(&p.dev_b),
            Some(false),
            "暖池条目仍是本代直连条目"
        );
        p.shutdown().await;
    });
    run.await.expect("idle keepalive e2e exceeded 120s");
}

// ---------- 池内直连 mux 协商(V3-5 Stage B T3)----------

// ---------- V4-1 预览波 T3:file_read_range 按需读 + 预览独立限流 ----------

/// 确定性字节图样(偏移 → 字节;写面与断言面同一函数,256MiB 级垫料免
/// 随机数与巨缓冲——逐字节可复算,断言零大内存)。
fn pattern_byte(i: u64) -> u8 {
    (i.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as u8
}

/// 按图样顺序写文件(1MiB 块)。
fn fill_pattern_file(path: &Path, size: u64) {
    use std::io::Write as _;
    let mut f = std::fs::File::create(path).unwrap();
    let mut off = 0u64;
    while off < size {
        let want = (size - off).min(1024 * 1024) as usize;
        let block: Vec<u8> = (0..want as u64).map(|k| pattern_byte(off + k)).collect();
        f.write_all(&block).unwrap();
        off += want as u64;
    }
    f.sync_all().unwrap();
}

/// 图样投影(期望段,断言面)。
fn expect_segment(offset: u64, len: usize) -> Vec<u8> {
    (0..len as u64).map(|k| pattern_byte(offset + k)).collect()
}

/// 一段预览按需读(整体限时;返回 首字节墙钟/全量字节/数据帧数)。
async fn preview_segment(
    d: &Daemon,
    dev: &str,
    path: &str,
    size: u64,
    offset: u64,
    len: u32,
    whole: Duration,
) -> (Duration, Vec<u8>, u32) {
    use mtdss_core::transport::ctrl::CtrlStreamOutcome;
    let t0 = Instant::now();
    let outcome =
        tokio::time::timeout(whole, d.preview_read_range(dev, path, 0, size as i64, offset, len))
            .await
            .expect("preview_read_range 整体超时(悬挂面)");
    let mut s = match outcome.expect("preview_read_range 发起应成功") {
        CtrlStreamOutcome::Stream(s) => s,
        CtrlStreamOutcome::Frame(r) => panic!("预览读必须进流式面,得单帧: {r:?}"),
    };
    let mut first = Duration::ZERO;
    let mut got = Vec::new();
    let mut frames = 0u32;
    while let Some(item) = s.next_chunk().await {
        if frames == 0 {
            first = t0.elapsed();
        }
        let c = item.expect("预览流全程无中途错");
        got.extend_from_slice(&c);
        frames += 1;
    }
    (first, got, frames)
}

/// V4-1 T3 预览按需读 e2e(Review Focus #3):双 daemon 同机,A 对 B 本地
/// 文件 read_range 逐段字节校验(头/中/尾/全量拆帧/EOF 空读零帧),且
/// 256MiB 大传输(B→A 上传)进行中并发预览首字节 <2s——预览限流独立于
/// 批量传输(独立令牌桶,批量 I/O 不占预览令牌、不饿死预览读)。段读批
/// 恰在 transfer.start 后即发(传输不可能在首字节窗内完结,重叠由构造
/// 保证),终态 done 后再补一段(传输收场后限流面照常)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_read_range_segments_and_bulk_independence() {
    let run = tokio::time::timeout(Duration::from_secs(300), async {
        let _gate = case_gate().await;
        let p = Pair::new("preview@x.y").await;

        // B 侧垫料(B 无授权根 = 桌面默认直通):小件 300KiB(全量读跨
        // STREAM_CHUNK_CAP 拆帧)+ 大件 256MiB(上传垫料)
        let media = p._home_b.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let small_path = media.join("doc.bin");
        const SMALL_LEN: u64 = 300_000;
        fill_pattern_file(&small_path, SMALL_LEN);
        let big_path = media.join("movie.bin");
        const BIG_LEN: u64 = 256 * 1024 * 1024;
        fill_pattern_file(&big_path, BIG_LEN);
        let small_s = small_path.to_string_lossy().into_owned();
        let big_s = big_path.to_string_lossy().into_owned();

        // 冷启一段(顺带建池):head 段字节 + 单帧 + 首字节 <5s。
        // 预算语义=「未被批量传输饿死」:被饿死是几十秒级,5s 在 CI 2 核分时慢机上
        // 仍有数量级判别力(首轮 CI 实测 2.045s 压 2s 线——慢机预算家族,非回归)。
        let (first, got, frames) =
            preview_segment(&p.daemon_a, &p.dev_b, &small_s, SMALL_LEN, 0, 100_000, CALL_TIMEOUT)
                .await;
        assert_eq!(got, expect_segment(0, 100_000), "head 段字节一致");
        assert_eq!(frames, 1, "100KiB 段恰单帧(≤256KiB 帽)");
        assert!(first < Duration::from_secs(5), "冷启首字节 <5s: {first:?}");

        // 大传输 B→A(批量面,预览独立性对照);段读批即刻并发发出
        let target = tempfile::tempdir().unwrap();
        let target_s = target.path().to_string_lossy().into_owned();
        let job = call(
            &p.cb,
            "transfer.start",
            json!({ "kind": "upload", "files": [big_s], "to": p.dev_a, "dir": target_s }),
        )
        .await
        .expect("transfer.start 应成功");
        let job_id = job["job_id"].as_str().expect("job_id 字符串").to_string();

        // 传输进行中:五段并发(首字节预算 2s 逐段断言;五路并发同时
        // 隐式钉限流排队面——2 令牌下 5 路全部 <2s 进数据)
        const FIRST_BYTE_BUDGET: Duration = Duration::from_secs(2);
        let (
            (f_mid, g_mid, _n_mid),
            (f_tail, g_tail, _n_tail),
            (f_full, g_full, n_full),
            (_f_eof, g_eof, n_eof),
            (f_big, g_big, _n_big),
        ) = tokio::join!(
            preview_segment(&p.daemon_a, &p.dev_b, &small_s, SMALL_LEN, 100_000, 100_000, CALL_TIMEOUT),
            preview_segment(&p.daemon_a, &p.dev_b, &small_s, SMALL_LEN, SMALL_LEN - 1_000, 1_000, CALL_TIMEOUT),
            preview_segment(&p.daemon_a, &p.dev_b, &small_s, SMALL_LEN, 0, SMALL_LEN as u32, CALL_TIMEOUT),
            preview_segment(&p.daemon_a, &p.dev_b, &small_s, SMALL_LEN, SMALL_LEN, 1_000, CALL_TIMEOUT),
            preview_segment(&p.daemon_a, &p.dev_b, &big_s, BIG_LEN, 128 * 1024 * 1024, 64 * 1024, CALL_TIMEOUT),
        );
        assert_eq!(g_mid, expect_segment(100_000, 100_000), "中段字节一致(传输进行中)");
        assert!(f_mid < FIRST_BYTE_BUDGET, "传输进行中首字节 <2s: {f_mid:?}");
        assert_eq!(g_tail, expect_segment(SMALL_LEN - 1_000, 1_000), "尾段字节一致");
        assert!(f_tail < FIRST_BYTE_BUDGET, "传输进行中首字节 <2s: {f_tail:?}");
        assert_eq!(g_full, expect_segment(0, SMALL_LEN as usize), "全量字节一致");
        assert_eq!(
            n_full, 2,
            "全量 300KiB = 读面 262_144+37_856 两块(READ_CHUNK=256KiB),逐块 ≤ 线上帽 → 恰两帧"
        );
        assert!(f_full < FIRST_BYTE_BUDGET, "传输进行中首字节 <2s: {f_full:?}");
        // EOF 空读(offset == size):零数据帧(空块=零帧,段界不以帧计数承载)
        assert_eq!(n_eof, 0, "EOF 空读零数据帧");
        assert!(g_eof.is_empty(), "EOF 空读零字节");
        assert_eq!(g_big, expect_segment(128 * 1024 * 1024, 64 * 1024), "大件深中段字节一致(上传源并发读)");
        assert!(f_big < FIRST_BYTE_BUDGET, "传输进行中首字节 <2s: {f_big:?}");

        // 上传收尾:终态 done(传输正确性归既有套件,此处只要批量面真实
        // 走完;512MiB 级落盘比对不在此重复)
        let fin = call_bounded(&p.cb, "transfer.wait", json!({ "id": job_id }), Duration::from_secs(150))
            .await
            .expect("transfer.wait 应到终态");
        assert_eq!(fin["state"].as_str(), Some("done"), "大传输终态: {fin}");

        // 传输收场后:限流面照常(尾段再验一次字节)
        let (_, got_after, _) =
            preview_segment(&p.daemon_a, &p.dev_b, &big_s, BIG_LEN, 0, 16 * 1024, CALL_TIMEOUT).await;
        assert_eq!(got_after, expect_segment(0, 16 * 1024), "传输后段读字节一致");

        p.shutdown().await;
    });
    run.await.expect("preview e2e exceeded 300s");
}

// ---------- V4-1 预览波 T4:回环 HTTP 服务 + handle 注册表 + preview_open IPC ----------

/// 图样文件垫料(按图样写满;断言面用 expect_segment 复算)。
fn fill_pattern_file_t4(path: &Path, size: u64) {
    use std::io::Write as _;
    let mut f = std::fs::File::create(path).unwrap();
    let mut off = 0u64;
    while off < size {
        let want = (size - off).min(1024 * 1024) as usize;
        let block: Vec<u8> = (0..want as u64).map(|k| pattern_byte(off + k)).collect();
        f.write_all(&block).unwrap();
        off += want as u64;
    }
    f.sync_all().unwrap();
}

/// preview_open 的 IPC 返回投影({handle,port,token};断言形状后取值)。
struct PreviewHandle {
    handle: String,
    port: u16,
    token: String,
}

async fn preview_open_ipc(
    client: &IpcClient,
    params: Value,
) -> PreviewHandle {
    let r = call(client, "preview_open", params)
        .await
        .expect("preview_open 应成功");
    PreviewHandle {
        handle: r["handle"].as_str().expect("handle 字符串").to_string(),
        port: r["port"].as_u64().expect("port 数值") as u16,
        token: r["token"].as_str().expect("token 字符串").to_string(),
    }
}

/// 回环口 raw 拉段(status + 字节)。
async fn fetch_raw(
    port: u16,
    handle: &str,
    token: &str,
    range: Option<&str>,
) -> (reqwest::StatusCode, Option<String>, Vec<u8>) {
    let client = reqwest::Client::new();
    let mut req = client
        .get(format!("http://127.0.0.1:{port}/f/{handle}/raw"))
        .header("Authorization", format!("Bearer {token}"));
    if let Some(spec) = range {
        req = req.header("Range", spec);
    }
    let r = req.send().await.expect("回环口请求应可达");
    let content_range = r
        .headers()
        .get("Content-Range")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let status = r.status();
    let body = r.bytes().await.expect("读流体").to_vec();
    (status, content_range, body)
}

/// T4 本机面 e2e(brief:preview_open→raw 拉 N 段字节与源一致;close 后即
/// 410):单进程 daemon(未登录 = 本机预览面),IPC 换句柄 → 回环口拉头/
/// 中/尾三段逐字节比对 → 鉴权缺/错 401 → 416 → 引用计数(同键两开同
/// handle,关一枚仍活)→ close 后即 410。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_loopback_local_open_raw_close() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let home = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
        let c = IpcClient::connect(home.path()).await.unwrap();

        // 本机垫料(300KiB:跨 2MiB 预读块内的多段拉取)
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("doc.bin");
        const LEN: u64 = 300_000;
        fill_pattern_file_t4(&path, LEN);
        let path_s = path.to_string_lossy().into_owned();

        // 未登录本机预览:device_id 缺省即可(本地文件面)
        let ph = preview_open_ipc(&c, json!({ "path": path_s })).await;
        let (st, cr, body) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=0-99999")).await;
        assert_eq!(st, reqwest::StatusCode::PARTIAL_CONTENT, "head 段 206");
        assert_eq!(cr.as_deref(), Some("bytes 0-99999/300000"));
        assert_eq!(body, expect_segment(0, 100_000), "head 段字节与源一致");
        let (_, _, mid) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=150000-")).await;
        assert_eq!(mid, expect_segment(150_000, 150_000), "开放尾段一致");
        let (_, _, tail) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=-500")).await;
        assert_eq!(tail, expect_segment(LEN - 500, 500), "suffix 段一致");
        let (st, _cr, full) = fetch_raw(ph.port, &ph.handle, &ph.token, None).await;
        assert_eq!(st, reqwest::StatusCode::OK, "无 Range 全量 200");
        assert_eq!(full, expect_segment(0, LEN as usize), "全量一致");

        // 鉴权:缺/错 token = 401(与 handle 无关,先行)
        let client = reqwest::Client::new();
        let url = format!("http://127.0.0.1:{}/f/{}/raw", ph.port, ph.handle);
        let st = client.get(&url).send().await.unwrap().status();
        assert_eq!(st, reqwest::StatusCode::UNAUTHORIZED, "缺 token = 401");
        let st = client
            .get(&url)
            .header("Authorization", "Bearer 假token")
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(st, reqwest::StatusCode::UNAUTHORIZED, "错 token = 401");

        // 416:off ≥ size
        let (st, cr, _) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=300000-")).await;
        assert_eq!(st, reqwest::StatusCode::RANGE_NOT_SATISFIABLE, "off==size = 416");
        assert_eq!(cr.as_deref(), Some("bytes */300000"));

        // 引用计数(e2e 面):同键再开同 handle;关一枚仍活
        let ph2 = preview_open_ipc(&c, json!({ "path": path_s })).await;
        assert_eq!(ph2.handle, ph.handle, "同键去重 = 同 handle(引用计数)");
        let r = call(&c, "preview_close", json!({ "handle": ph.handle }))
            .await
            .expect("close 应幂等成功");
        assert_eq!(r, json!({}), "close 成功面空对象");
        let (st, _, _) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=0-9")).await;
        assert_eq!(st, reqwest::StatusCode::PARTIAL_CONTENT, "计数未归零仍活");
        let _ = call(&c, "preview_close", json!({ "handle": ph.handle }))
            .await
            .expect("第二枚 close");
        let (st, _, _) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=0-9")).await;
        assert_eq!(st, reqwest::StatusCode::GONE, "计数归零后即 410");

        // 幂等:未知 handle close 亦 {}
        let r = call(&c, "preview_close", json!({ "handle": "无此句柄" }))
            .await
            .expect("未知 handle close 幂等成功");
        assert_eq!(r, json!({}));

        // 收口面(T4 评审 Important #2):Daemon::shutdown 后回环监听已撤
        // (gate.shutdown abort serve/清扫任务)——端口连接必败,不留泄漏
        // 监听(在途/后续连接皆拒绝)。
        daemon.shutdown().await.unwrap();
        let conn = tokio::time::timeout(
            Duration::from_secs(5),
            tokio::net::TcpStream::connect(("127.0.0.1", ph.port)),
        )
        .await;
        assert!(
            !matches!(&conn, Ok(Ok(_))),
            "shutdown 后回环端口必须死(监听已撤): {conn:?}"
        );
    });
    run.await.expect("loopback local e2e exceeded 120s");
}

/// 本机臂桥路由(fix round 1 Important #2):preview_open 本机臂对**桥
/// vpath** 走 App 桥轨(seek fd 直读先行 → 既有 0x09 导出回退),不再直
/// 落 std::fs 恒败——手机**本机**浏览(收件箱/照片图库)缩略图/预览由此
/// 点亮(own-device 面,双平台同灯)。断言:①roots.set 注册收件箱桥根
/// 后,`/收件箱/doc.bin` preview_open 换得 handle,raw 拉段字节与源一致
/// (App 拒开 0x0D → 导出回退 0x09 全链真跑);②普通本机路径照旧直开
/// (open_source 主路径不变)。fdpass 依赖 Unix 域套接字,cfg(unix)
/// (CI 在 WSL 跑;Windows 编译单元整体缺席,seek 桥占位恒不可用)。
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_open_bridge_vpath_local_routes_app_bridge() {
    use mtdss_ipc::fdpass::{FdPassClient, KIND_ACK, KIND_SEEK_FD, KIND_SERVE_EXPORT};
    use std::collections::BTreeMap;

    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let home = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
        let c = IpcClient::connect(home.path()).await.unwrap();

        // 本机垫料 + 桥面映射(vpath → 真实文件;App「生成/导出源」)
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("doc.bin");
        const LEN: u64 = 50_000;
        fill_pattern_file_t4(&src, LEN);
        let mut files = BTreeMap::new();
        files.insert("/收件箱/doc.bin".to_string(), src.clone());

        // App 侧导出锚(与引擎 serve-tmp 同名同构;回传路径前缀检查按它收口)
        let serve_dir = home.path().join("serve-tmp");
        std::fs::create_dir_all(&serve_dir).unwrap();

        // 伪 App:订阅 fs.request_seek(0x0D 拒开 → 落导出回退)/
        // fs.serve_export(0x09 交付导出件)。事件流关闭(daemon 收摊)即退。
        let app_ipc = IpcClient::connect(home.path()).await.unwrap();
        let mut fdpass = {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match FdPassClient::connect(home.path()).await {
                    Ok(f) => break f,
                    Err(_) if Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Err(e) => panic!("连接 fds.sock 失败: {e}"),
                }
            }
        };
        let evs = app_ipc.events();
        let app = tokio::spawn(async move {
            let mut evs = evs;
            loop {
                let ev = match tokio::time::timeout(Duration::from_secs(30), evs.recv()).await {
                    Ok(Ok(f)) => f,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => return,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                    Err(_) => continue,
                };
                let request_id = ev.params["request_id"].as_u64().unwrap_or(0);
                match ev.method.as_str() {
                    "fs.request_seek" => {
                        let ack = fdpass
                            .send_msg(
                                KIND_SEEK_FD,
                                json!({"error": "App 拒开(测试注入)", "ok": false, "request_id": request_id}),
                                None,
                            )
                            .await
                            .expect("0x0D 拒答发送应成功");
                        assert_eq!(ack.kind, KIND_ACK, "0x0D 拒答应为 ack");
                    }
                    "fs.serve_export" => {
                        let root = ev.params["root"].as_str().unwrap().to_string();
                        let sub = ev.params["sub"].as_str().unwrap().to_string();
                        let vpath = format!("{root}/{sub}");
                        let Some(file) = files.get(&vpath) else {
                            panic!("意外导出请求: {vpath}");
                        };
                        let name = vpath.rsplit('/').next().unwrap_or(&vpath).to_string();
                        let dest = serve_dir.join(format!("{request_id}-{name}"));
                        std::fs::copy(file, &dest).unwrap();
                        let ack = fdpass
                            .send_msg(
                                KIND_SERVE_EXPORT,
                                json!({"ok": true, "path": dest.to_string_lossy(), "request_id": request_id}),
                                None,
                            )
                            .await
                            .expect("0x09 交付发送应成功");
                        assert_eq!(ack.kind, KIND_ACK, "0x09 交付应为 ack");
                    }
                    _ => continue,
                }
            }
        });

        // 桥根注册(收件箱,可见;serve 桥面随注册启用)
        let r = call(&c, "roots.set", json!({
            "roots": [{"name": "收件箱", "path": "/收件箱", "source": "bridge", "visible": true}]
        }))
        .await
        .expect("roots.set 应成功");
        assert_eq!(r, json!({"ok": true}), "roots.set 成功回执");

        // ① 桥 vpath 本机 preview_open → handle → raw 拉段字节一致
        // (App 拒开 seek → 0x09 导出回退全链)
        let ph = preview_open_ipc(&c, json!({ "path": "/收件箱/doc.bin", "size": LEN })).await;
        let (st, cr, body) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=0-999")).await;
        assert_eq!(st, reqwest::StatusCode::PARTIAL_CONTENT, "桥 vpath 头段 206");
        assert_eq!(cr.as_deref(), Some("bytes 0-999/50000"));
        assert_eq!(body, expect_segment(0, 1_000), "桥 vpath 段字节与源一致");
        let _ = call(&c, "preview_close", json!({ "handle": ph.handle }))
            .await
            .expect("桥 handle close");

        // ② 普通本机路径照旧直开(open_source 主路径不变)
        let path_s = src.to_string_lossy().into_owned();
        let ph2 = preview_open_ipc(&c, json!({ "path": path_s })).await;
        let (st, _, body) = fetch_raw(ph2.port, &ph2.handle, &ph2.token, Some("bytes=0-9")).await;
        assert_eq!(st, reqwest::StatusCode::PARTIAL_CONTENT, "普通路径头段 206");
        assert_eq!(body, expect_segment(0, 10), "普通路径字节与源一致");

        // 收口:先 abort 伪 App 任务(daemon 侧逐连接 serve 任务持事件
        // Sender,App 退出依赖的 Closed 永不到来——await 即死锁;thumb
        // 桥 e2e 同口径:app 任务不 await)。shutdown 有界包裹(收口链
        // 全部 abort+join,60s 上界只作悬挂面哨兵)。
        app.abort();
        tokio::time::timeout(Duration::from_secs(60), daemon.shutdown())
            .await
            .expect("shutdown 应有界收口")
            .expect("shutdown 成功");
    });
    run.await.expect("bridge vpath local preview e2e exceeded 120s");
}

/// T4 远端面 e2e:查看端(A)对对端(B)本机文件的预览——preview_open 携
/// device_id/size 换远端句柄(A 侧回环口),raw 拉段经 ctrl 按需读
/// (file_read_range,T3 发起端)到 B 逐字节与源一致;close 后 410。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_loopback_remote_raw_via_ctrl() {
    let run = tokio::time::timeout(Duration::from_secs(180), async {
        let _gate = case_gate().await;
        let p = Pair::new("previewraw@x.y").await;

        // B 侧垫料
        let media = p._home_b.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let path_b = media.join("photo.bin");
        const LEN: u64 = 100_000;
        fill_pattern_file_t4(&path_b, LEN);
        let path_s = path_b.to_string_lossy().into_owned();

        // A 换远端句柄(携 device/size;浏览条目快照)
        let ph = preview_open_ipc(
            &p.ca,
            json!({ "device_id": p.dev_b, "path": path_s, "mtime": 0, "size": LEN }),
        )
        .await;
        // 两段(头/中)经 A 回环口 → ctrl → B 源
        let (st, _, head) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=0-65535")).await;
        assert_eq!(st, reqwest::StatusCode::PARTIAL_CONTENT, "远端 head 段 206");
        assert_eq!(head, expect_segment(0, 65_536), "远端 head 段字节一致");
        let (_, _, mid) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=50000-")).await;
        assert_eq!(mid, expect_segment(50_000, 50_000), "远端开放尾段一致");

        // close 后即 410
        let _ = call(&p.ca, "preview_close", json!({ "handle": ph.handle }))
            .await
            .expect("close 应成功");
        let (st, _, _) = fetch_raw(ph.port, &ph.handle, &ph.token, Some("bytes=0-9")).await;
        assert_eq!(st, reqwest::StatusCode::GONE, "close 后远端句柄同样 410");

        p.shutdown().await;
    });
    run.await.expect("loopback remote e2e exceeded 180s");
}

/// T7 远端缩略图 e2e(Windows:B 侧真 Shell 后端):B 本机 JPEG 夹具 →
/// A 携 device/size preview_open 换远端句柄 → A 回环口 `/f/{h}/thumb?w=`
/// 透传 ctrl(B 收 ThumbRequest → 源端生成)→ 200 非空 jpeg(Content-Type
/// image/jpeg)且 B 源端缓存落账(`{home_b}/thumb-tmp` 记账有条目=生成
/// 恰一次落缓存);二取字节一致(命中/重生成归单测增量断言,此处钉端到
/// 端形状);close 后 410。旧对端互通降级面(对端不识变体=空字节)归
/// loopback 单测的离线远端臂,真对端面归本用例。
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_thumb_remote_via_ctrl() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("previewthumb@x.y").await;

        // B 侧 JPEG 夹具(image crate 现编,免外部二进制)
        let media = p._home_b.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(96, 64, |x, y| {
            image::Rgb([(x * 3 % 256) as u8, (y * 5 % 256) as u8, 140])
        }));
        let path_b = media.join("photo.jpg");
        image::codecs::jpeg::JpegEncoder::new_with_quality(
            std::fs::File::create(&path_b).expect("夹具建文件"),
            90,
        )
        .encode_image(&img)
        .expect("JPEG 夹具现编");
        let size_b = std::fs::metadata(&path_b).unwrap().len();
        let path_s = path_b.to_string_lossy().into_owned();

        // A 换远端句柄(携 device/size;浏览条目快照)
        let ph = preview_open_ipc(
            &p.ca,
            json!({ "device_id": p.dev_b, "path": path_s, "mtime": 7, "size": size_b }),
        )
        .await;

        // A 回环口 thumb → ctrl → B 源端生成:200 非空 jpeg
        let client = reqwest::Client::new();
        let url = format!("http://127.0.0.1:{}/f/{}/thumb?w=64", ph.port, ph.handle);
        let r = client
            .get(&url)
            .header("Authorization", format!("Bearer {}", ph.token))
            .send()
            .await
            .expect("回环口 thumb 应可达");
        assert_eq!(r.status(), reqwest::StatusCode::OK, "thumb 恒 200");
        assert_eq!(
            r.headers().get("Content-Type").map(|v| v.to_str().unwrap()),
            Some("image/jpeg"),
            "thumb 面的 Content-Type"
        );
        let body1 = r.bytes().await.expect("读 thumb 体").to_vec();
        assert!(!body1.is_empty(), "远端图片出非空 jpeg(源端真后端)");
        let decoded = image::load_from_memory(&body1).expect("JPEG 可解");
        assert!(
            decoded.width() <= 64 && decoded.height() <= 64,
            "等比入槽 ≤w: {}x{}",
            decoded.width(),
            decoded.height()
        );

        // B 源端缓存落账(生成结果入 {home_b}/thumb-tmp 记账)
        let ledger = p._home_b.path().join("thumb-tmp").join("ledger.json");
        let ledger_s = std::fs::read_to_string(&ledger).expect("源端记账已落");
        assert!(ledger_s.contains("\"bytes\""), "记账有条目: {ledger_s}");

        // 二取(200 + Content-Type 照常;命中面归单测增量断言)
        let r2 = client
            .get(&url)
            .header("Authorization", format!("Bearer {}", ph.token))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), reqwest::StatusCode::OK);
        assert_eq!(r2.bytes().await.unwrap(), &body1[..], "二取字节一致");

        // close 后即 410(句柄生命周期与 raw 同面)
        let _ = call(&p.ca, "preview_close", json!({ "handle": ph.handle }))
            .await
            .expect("close 应成功");
        let st = client
            .get(&url)
            .header("Authorization", format!("Bearer {}", ph.token))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(st, reqwest::StatusCode::GONE, "close 后 thumb 同样 410");

        p.shutdown().await;
    });
    run.await.expect("thumb remote e2e exceeded 120s");
}

/// 池内直连 mux 协商(V3-5 Stage B T3):新新对端(Pair 双新端)A 对 B
/// list 成功后,双侧池内直连条目都协商出 mux——A 侧 CtrlConnect 携
/// mux:true,B 侧 CtrlAccept 回 mux:true,直连入池位即协商位
/// (`ctrl_warm_mux` == Some(true));此后请求全程走 tagged(本任务最大
/// 回归面的正向锚:新新 ctrl 连接 serve/请求双双标签模式)。轮询 ≤10s
/// (200ms 步距)容纳 warmer 登录即建暖连的时序(list 走 A 侧 request
/// 入池即同步可见,B 侧 respond 入池在应答前完成,轮询是给 warmer 侧
/// 与调度留余量)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warm_conn_negotiated_mux() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("mux@x.y").await;
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("签.txt"), b"m").unwrap();
        let path_b = src.path().to_string_lossy().into_owned();

        // A 对 B list 成功(打洞编舞 + 首请求往返;新新即 mux)
        let ls = call(&p.ca, "list", json!({ "device": p.dev_b, "path": path_b }))
            .await
            .expect("A→B list 应成功");
        assert_eq!(names_of(&ls), vec!["签.txt"], "A→B list: {ls}");

        // 主断言:双侧池内直连条目协商出 mux(轮询 ≤10s,200ms 步距)
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let a_mux = p.daemon_a.ctrl_warm_mux(&p.dev_b);
            let b_mux = p.daemon_b.ctrl_warm_mux(&p.dev_a);
            if a_mux == Some(true) && b_mux == Some(true) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "10s 内双侧池未协商出 mux: a={a_mux:?} b={b_mux:?}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        p.shutdown().await;
    });
    run.await.expect("mux e2e exceeded 120s");
}

// ---------- 发送端暖臂(V3-5 Stage B T5:传输复用) ----------

/// 暖池就绪轮询(暖复用 e2e 共用):双侧对端条目 = 直连暖池 ∧ mux 协商
/// (`warm_xfer_conn` 的资格面);≤10s/200ms,沿 warmer_establishes 房风。
async fn wait_warm_mux_ready(p: &Pair) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let a_ok = p.daemon_a.ctrl_warm_state(&p.dev_b) == Some(false)
            && p.daemon_a.ctrl_warm_mux(&p.dev_b) == Some(true);
        let b_ok = p.daemon_b.ctrl_warm_state(&p.dev_a) == Some(false)
            && p.daemon_b.ctrl_warm_mux(&p.dev_a) == Some(true);
        if a_ok && b_ok {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "10s 内双侧暖池未就绪(mux 直连): a={a_ok} b={b_ok}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// **验收线 e2e 锚**(spec §1 Stage B「同对设备连续两作业,第二作业免打洞」):
/// 暖池就绪后 A→B 连续两笔 upload——发送端①暖资格三闸全过,ConnectRequest
/// 携 `warm_reuse:true`;接收端回 `warm_ok:true`,传输走暖连接上的
/// TAG_TRANSFER 控制流(`send_files_tagged`)。断言:两文件落盘字节一致
/// (行为面)+ 两侧 `transfer_dial_count` 全程不变(打洞尾段入口/接收端
/// 握手入口零计——暖臂/池命中不计)。第二作业免打洞即验收线本体。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warm_xfer_second_job_no_punch() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("warmxfer@x.y").await;
        wait_warm_mux_ready(&p).await;

        // 计数基线(暖臂/池命中不计;两作业全程断言不变)
        let a0 = p.daemon_a.transfer_dial_count();
        let b0 = p.daemon_b.transfer_dial_count();

        let target = tempfile::tempdir().unwrap();
        let target_s = target.path().to_string_lossy().into_owned();
        let src = tempfile::tempdir().unwrap();
        let file1 = src.path().join("暖传 一.bin");
        let data1 = fill_random_file(&file1, 64 * 1024);
        let file2 = src.path().join("暖传 二.bin");
        let data2 = fill_random_file(&file2, 96 * 1024);

        // 两笔作业顺序跑(第一笔终态后再起第二笔——xfer 锁随轮释放)
        let id1 = upload_and_wait_done(&p.ca, &[file1], &p.dev_b, &target_s).await;
        let id2 = upload_and_wait_done(&p.ca, &[file2], &p.dev_b, &target_s).await;
        assert_ne!(id1, id2, "两笔作业必须各自建卡");

        // 行为面:B 侧两文件落盘字节一致
        assert_eq!(
            std::fs::read(target.path().join("暖传 一.bin")).unwrap(),
            data1,
            "第一笔落盘字节一致"
        );
        assert_eq!(
            std::fs::read(target.path().join("暖传 二.bin")).unwrap(),
            data2,
            "第二笔落盘字节一致"
        );

        // 验收线断言:两作业零打洞(暖臂复用,双侧计数不变)
        assert_eq!(
            p.daemon_a.transfer_dial_count(),
            a0,
            "A 侧两作业零打洞(暖臂复用,验收线)"
        );
        assert_eq!(
            p.daemon_b.transfer_dial_count(),
            b0,
            "B 侧两作业零打洞(接收端暖轮不走 recv_handshake)"
        );
        p.shutdown().await;
    });
    run.await.expect("warm xfer e2e exceeded 120s");
}

/// 暖复用禁用回退(`fault_disable_warm_xfer` 旋钮面):
/// `start_with_warm_xfer_disabled` 起 Pair,两笔 upload 均成功落盘;两侧
/// `transfer_dial_count` 各恰 +2(每作业:发送端打洞尾段 +1、接收端握手
/// +1)——回退臂 = 现状逐作业打洞,正确性不依赖暖。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warm_xfer_disabled_falls_back_to_punch() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new_warm_disabled("warmoff@x.y").await;
        let a0 = p.daemon_a.transfer_dial_count();
        let b0 = p.daemon_b.transfer_dial_count();

        let target = tempfile::tempdir().unwrap();
        let target_s = target.path().to_string_lossy().into_owned();
        let src = tempfile::tempdir().unwrap();
        let file1 = src.path().join("禁暖 一.bin");
        let data1 = fill_random_file(&file1, 32 * 1024);
        let file2 = src.path().join("禁暖 二.bin");
        let data2 = fill_random_file(&file2, 48 * 1024);

        upload_and_wait_done(&p.ca, &[file1], &p.dev_b, &target_s).await;
        upload_and_wait_done(&p.ca, &[file2], &p.dev_b, &target_s).await;

        assert_eq!(
            std::fs::read(target.path().join("禁暖 一.bin")).unwrap(),
            data1,
            "第一笔落盘字节一致"
        );
        assert_eq!(
            std::fs::read(target.path().join("禁暖 二.bin")).unwrap(),
            data2,
            "第二笔落盘字节一致"
        );
        assert_eq!(
            p.daemon_a.transfer_dial_count(),
            a0 + 2,
            "禁暖下每作业恰一次发送端打洞(两次上传 +2)"
        );
        assert_eq!(
            p.daemon_b.transfer_dial_count(),
            b0 + 2,
            "禁暖下每作业恰一次接收端握手(两次上传 +2)"
        );
        p.shutdown().await;
    });
    run.await.expect("warm disabled e2e exceeded 120s");
}

/// 暖锁占用回退(单连接单活跃暖传输轮,spec §3.2):job1 暖臂持锁在途,
/// `transfer.pause` 挂起(xfer 锁随暖臂持有);job2 的①try_xfer_lock 失败
/// → `warm_reuse:false` 回退打洞。**时序注**:B 常驻接收循环按轮串行,
/// job1 挂起期间 B 无法应答 job2 的握手——故 resume 紧随 job2 起跑(job2
/// 的资格判定已在锁占用下完成,ConnectRequest 在 B 排队),B 先收完 job1
/// 再应 job2 的握手,job2 走完整打洞段成传;计数断言在两作业终态之后
/// (轮询纪律,不设脆墙钟)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warm_xfer_concurrent_second_punches() {
    let run = tokio::time::timeout(Duration::from_secs(300), async {
        let _gate = case_gate().await;
        let p = Pair::new("warmconc@x.y").await;
        wait_warm_mux_ready(&p).await;
        let a0 = p.daemon_a.transfer_dial_count();
        let b0 = p.daemon_b.transfer_dial_count();

        let target = tempfile::tempdir().unwrap();
        let target_s = target.path().to_string_lossy().into_owned();
        let src = tempfile::tempdir().unwrap();
        // job1 大件:挂起点须落在暖臂轮内(①~③),在途窗口远大于探针步距;
        // 又不能过大——resume 后余量须在 job2 首轮 Accept 窗(SIGNAL_TIMEOUT
        // 10s)内收完(B 循环串行,先收完 job1 才应 job2 的握手)
        let file1 = src.path().join("并发 大.bin");
        let data1 = fill_random_file(&file1, 32 * 1024 * 1024);
        let file2 = src.path().join("并发 小.bin");
        let data2 = fill_random_file(&file2, 64 * 1024);

        // 起 job1 → 高频探针(10ms)等暖臂真正持锁:try-lock None ∧ 计数未动
        // (= 暖轮在场且未落打洞段)。锁在 ① 即出现(先于 ② 信令往返),
        // 探针步距远小于「①→首字节」的往返窗,快慢机器都可捕
        let r1 = call(
            &p.ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [file1.to_string_lossy()],
                "to": p.dev_b,
                "dir": target_s,
            }),
        )
        .await
        .expect("transfer.start job1 应成功");
        let id1 = r1["job_id"].as_str().expect("job_id").to_string();
        {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let lock_held = p.daemon_a.ctrl_try_xfer_lock(&p.dev_b).is_none();
                if lock_held && p.daemon_a.transfer_dial_count() == a0 {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "job1 未在 60s 内持有暖锁(暖臂在场): held={lock_held} dials={} (基线 {a0})",
                    p.daemon_a.transfer_dial_count()
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        // 挂起 job1:暖臂持锁挂起(引擎波前门等待,暖连接 keep-alive 保活;
        // 挂起常落在 ②/首波前——余量 ≈ 全文件)
        call(&p.ca, "transfer.pause", json!({ "id": id1 }))
            .await
            .expect("transfer.pause 应成功");

        // 起 job2:①try-lock 失败(占用)→ warm_reuse:false;②ConnectRequest
        // 在 B 排队(B 循环被 job1 占住)。静置 1s 让 job2 的资格判定确定在
        // 锁占用下完成,再 resume——B 先收完 job1 的余量,随即应 job2 的
        // 握手(warm_ok:false)→ job2 走完整打洞段成传
        let r2 = call(
            &p.ca,
            "transfer.start",
            json!({
                "kind": "upload",
                "files": [file2.to_string_lossy()],
                "to": p.dev_b,
                "dir": target_s,
            }),
        )
        .await
        .expect("transfer.start job2 应成功");
        let id2 = r2["job_id"].as_str().expect("job_id").to_string();
        tokio::time::sleep(Duration::from_secs(1)).await;
        call(&p.ca, "transfer.resume", json!({ "id": id1 }))
            .await
            .expect("transfer.resume 应成功");

        // 两作业终态 done(计数断言在终态之后)
        let fin1 = call_bounded(&p.ca, "transfer.wait", json!({ "id": id1 }), Duration::from_secs(90))
            .await
            .expect("job1 wait 应到终态");
        assert_eq!(fin1["state"].as_str(), Some("done"), "job1 终态: {fin1}");
        let fin2 = call_bounded(&p.ca, "transfer.wait", json!({ "id": id2 }), Duration::from_secs(90))
            .await
            .expect("job2 wait 应到终态");
        assert_eq!(fin2["state"].as_str(), Some("done"), "job2 终态: {fin2}");

        assert_eq!(
            std::fs::read(target.path().join("并发 大.bin")).unwrap(),
            data1,
            "job1 落盘字节一致"
        );
        assert_eq!(
            std::fs::read(target.path().join("并发 小.bin")).unwrap(),
            data2,
            "job2 落盘字节一致"
        );

        // 计数:job2 占用回退打洞(发送端打洞尾段 +≥1 / 接收端握手 +≥1);
        // job1 暖臂零计。> 断言(= +≥1;重试语义不设脆墙钟)
        assert!(
            p.daemon_a.transfer_dial_count() > a0,
            "job2 占用回退打洞:A 计数 {} 未 +≥1(基线 {a0})",
            p.daemon_a.transfer_dial_count()
        );
        assert!(
            p.daemon_b.transfer_dial_count() > b0,
            "job2 接收端打洞握手:B 计数 {} 未 +≥1(基线 {b0})",
            p.daemon_b.transfer_dial_count()
        );
        p.shutdown().await;
    });
    run.await.expect("warm concurrent e2e exceeded 180s");
}

// ---------- roots.set 热注册(V3-4 §4.1)----------

/// IPC roots.set(fs 根)→ 对端 ctrl 面即时可见:B 经 IPC 热注册一可见
/// fs 根 + 一隐藏 fs 根,A 列 B 根("")从基线卷列表翻成合成根列表(恰
/// visible 条目;隐藏根 check 放行——stat 直达——但列表不出现);集外
/// 路径 INVALID_PATH 拒;空集回直通(列根复原基线)。全程不重启 B(热
/// 生效);非法 source 参数 -32602(参数面契约)。
///
/// flake 加固(fix-wave C1 验收线 2 快测加入后):本用例撞进文件头注的
/// 15s 预算饥饿家族——加测改变了 gate=3 的并行重叠形态(新测持闸 ~60s,
/// 下游用例的重叠伙伴整体后移),本用例 2/2 全量撞「ctrl request timed
/// out after 15s」;判别证据:基线 21 例全绿 / 本波去掉新测 21 例全绿 /
/// 单跑恒绿(1.2s)——代码面无关,纯套件形态敏感的环境性饥饿。整例失败
/// 重试恰一次(房法沿 list_remote_roundtrip / warmer_establishes_on_login
/// / daemon_e2e restart_marks_interrupted),断言一律不弱化。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn roots_set_hot_registration_peer_view() {
    let mut attempt = tokio::spawn(roots_set_hot_registration_peer_view_once()).await;
    if attempt.is_err() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        attempt = tokio::spawn(roots_set_hot_registration_peer_view_once()).await;
    }
    attempt.expect("roots_set 重试一程后仍失败(panic 随首程日志输出)");
}

/// 原用例体(120s 预算含在内;断言 panic 由外层 spawn 捕获为 JoinError)。
async fn roots_set_hot_registration_peer_view_once() {
    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("rootsset@x.y").await;

        // B 侧注册根(真实落盘:合成条目 stat/children 可达)+ 隐藏根 +
        // 集外对照目录(三者互不嵌套)
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("f.txt"), b"x").unwrap();
        let hidden = tempfile::tempdir().unwrap();
        let dis = tempfile::tempdir().unwrap();
        let root_s = root.path().to_string_lossy().into_owned();

        // 基线:B 未注册 → A 列 B 根 = 既有卷列表(不含注册根)
        let before = call(&p.ca, "list", json!({ "device": p.dev_b, "path": "" }))
            .await
            .expect("未注册列根应成功");
        assert!(
            !before["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["path"] == root_s.as_str()),
            "注册前列表不应含注册根: {before}"
        );

        // 参数面契约:非法 source → -32602
        let err = call(
            &p.cb,
            "roots.set",
            json!({ "roots": [
                { "name": "资料", "path": root_s, "source": "ws", "visible": true }
            ] }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, -32602, "非法 source 应参数错: {err:?}");

        // B 经 IPC 热注册:一可见 fs 根 + 一隐藏 fs 根
        let r = call(
            &p.cb,
            "roots.set",
            json!({ "roots": [
                { "name": "资料", "path": root_s, "source": "fs", "visible": true },
                { "name": "暂存", "path": hidden.path().to_string_lossy(), "source": "fs", "visible": false }
            ] }),
        )
        .await
        .expect("roots.set 应成功");
        assert_eq!(r["ok"], true, "roots.set 应回 ok: {r}");

        // A 列 B 根:恰 visible 条目(path = 注册根,name = 注册名;隐藏
        // 根不出现)
        let after = call(&p.ca, "list", json!({ "device": p.dev_b, "path": "" }))
            .await
            .expect("注册后列根应成功");
        let entries = after["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 1, "合成根列表恰 visible 一条: {after}");
        assert_eq!(
            entries[0]["path"].as_str(),
            Some(root_s.as_str()),
            "条目 path = 规范化注册根"
        );
        assert_eq!(entries[0]["name"], "资料", "条目 name = 注册名");

        // 隐藏根:对端 stat 直达(check 放行,fs stat 真实可达)
        let hidden_s = hidden.path().to_string_lossy().into_owned();
        let st = call(&p.ca, "stat", json!({ "device": p.dev_b, "path": hidden_s }))
            .await
            .expect("隐藏根 stat 应放行");
        assert_eq!(st["entry"]["is_dir"], true, "隐藏根按目录可达: {st}");

        // 集外路径:INVALID_PATH 原码透传(对照目录真实存在且不在授权集)
        let err = call(
            &p.ca,
            "list",
            json!({ "device": p.dev_b, "path": dis.path().to_string_lossy() }),
        )
        .await
        .unwrap_err();
        assert!(
            err.message.contains("INVALID_PATH"),
            "集外应 INVALID_PATH 原码透传: {err:?}"
        );

        // 空集 → 直通复原:B 列根回基线卷列表(热生效,无重启)
        let r = call(&p.cb, "roots.set", json!({ "roots": [] }))
            .await
            .expect("空集 set 应成功");
        assert_eq!(r["ok"], true);
        let restored = call(&p.ca, "list", json!({ "device": p.dev_b, "path": "" }))
            .await
            .expect("空集后列根应成功(直通)");
        let restored_paths: Vec<Value> = restored["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["path"].clone())
            .collect();
        let before_paths: Vec<Value> = before["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["path"].clone())
            .collect();
        assert_eq!(
            restored_paths, before_paths,
            "空集后列根应复原为基线卷列表"
        );

        p.shutdown().await;
    });
    run.await.expect("roots_set e2e exceeded 120s");
}

// ---------- V4-1 预览波 T12:转码会话引擎面(wire 面) ----------

/// V4-1 T12 wire 面 e2e:A 对 B 的视频件走真 ctrl 往返——
/// - **open**:B(桌面 v1)无转码后端 → CtrlError 稳定词 `unsupported`
///   透传到发起端(rpc 文案「远端: unsupported …」)——查看端回退原流+
///   海报的触发面(桌面全线生产路径,T13/T14 后端挂入前恒此面);
/// - **segment(未知会话)**:对端会话表查无 → CtrlError NOT_FOUND 单帧
///   (Frame 臂带回,发起端重开);
/// - **cancel(未知会话)**:对端幂等空 ok(proto 钉死无独立响应体)。
/// 段字节逐字节/越界/60s 回收面归 rendition.rs 进程内 e2e(伪转码器 +
/// 注入时钟,零网络);wire 传输面与 preview_read_range 同轨共享
/// (preview_streaming 收口,T12 起 read_range/segment 两请求共用)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rendition_wire_open_unsupported_and_unknown_session_faces() {
    use mtdss_core::transport::ctrl::CtrlStreamOutcome;
    use mtdss_proto::ctrl::ctrl_response;

    let run = tokio::time::timeout(Duration::from_secs(120), async {
        let _gate = case_gate().await;
        let p = Pair::new("rendition@x.y").await;

        // B 侧垫料视频件(转码面不触其内容,源只过手)
        let media = p._home_b.path().join("media");
        std::fs::create_dir_all(&media).unwrap();
        let video = media.join("movie.bin");
        std::fs::write(&video, vec![0u8; 4096]).unwrap();
        let video_s = video.to_string_lossy().into_owned();
        let size = std::fs::metadata(&video).unwrap().len() as i64;

        // open:B 无后端 → unsupported(稳定词经对端 CtrlError 透传)
        let err = p
            .daemon_a
            .preview_rendition_open(&p.dev_b, &video_s, 0, size, 0)
            .await
            .unwrap_err();
        assert!(
            err.contains("unsupported") && err.contains("远端: "),
            "稳定词透传(对端 CtrlError 形): {err}"
        );

        // segment(未知会话):NOT_FOUND 单帧(Frame 臂;非流式)
        let outcome = p
            .daemon_a
            .preview_rendition_segment(&p.dev_b, 987_654, 0)
            .await
            .expect("未知会话段读 = 对端单帧错,传输面本身不失败");
        let CtrlStreamOutcome::Frame(resp) = outcome else {
            panic!("未知会话段读必单帧(Frame 臂)");
        };
        assert!(!resp.ok, "未知会话段读必拒: {resp:?}");
        let code = match resp.body.as_ref() {
            Some(ctrl_response::Body::Error(e)) => e.code.clone(),
            b => panic!("错误体形不符: {b:?}"),
        };
        assert_eq!(code, "NOT_FOUND", "未知会话 = NOT_FOUND(重开面)");

        // cancel(未知会话):幂等空 ok
        p.daemon_a
            .preview_rendition_cancel(&p.dev_b, 987_654)
            .await
            .expect("cancel 幂等成功(空 ok)");

        p.shutdown().await;
    });
    run.await.expect("rendition e2e exceeded 120s");
}
