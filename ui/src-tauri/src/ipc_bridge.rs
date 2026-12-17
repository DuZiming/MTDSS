//! ipc_bridge:把 mtdss-ipc(JSON-RPC over 本地套接字)桥接为 Tauri 命令与窗口事件。
//!
//! 连接策略(setup 钩子拉起常驻 pump 任务):
//! 1. 先直连 `mtdss_home()` 派生的套接字(daemon 已在 → 直接用);
//! 2. 失败 → `find_daemon_bin()` 找 mtdssd 并后台拉起(Windows 隐藏窗口;
//!    环境原样继承;不传 --no-tray,托盘随 daemon 正常出现),随后 ≤10s
//!    内每 500ms 重试连接;
//! 3. 连上后订阅事件泵,把 `event.online`/`event.devices`/`event.send_log`/
//!    `event.login`/`event.transfer`/`event.notify`/`event.update`/
//!    `event.clipboard_changed`(V4-2 Task 11)转发为
//!    窗口事件 `daemon://online`/`daemon://devices`/`daemon://send_log`/
//!    `daemon://login`/`daemon://transfer`/`daemon://notify`/
//!    `daemon://update`/`daemon://clipboard_changed`(Task 15;Task 11);
//!    `event.quit`(守护
//!    进程优雅退出,fix-wave Defect D)不经前端,桥直接退出 app 关掉窗口;
//!    另有 5s 心跳(RPC hello),探活失败即断开重进外层循环重连——崩溃/
//!    被杀没有 `event.quit`,走离线态不关窗。
//!
//! 命令面(Task 12 起十三 + 拖出落点;Task 13 增四;Task 15 增三更新
//! 命令;v2-P2 Task 9 增二传输历史面;V3-1 Task 10 增七登录面;V3-4 §5
//! 起设置面三命令收口在 cmd_settings.rs 复用本模块 rpc 泵;V4-1 T19 增
//! 预览回环两命令 preview_open / preview_close——回环句柄面透传,返回
//! handle/port/token,UI 拼 127.0.0.1 回环 URL 拉取 raw/thumb):daemon_hello /
//! status / devices / list / stat / delete / fs_move / fs_copy / transfer_start /
//! transfer_list / transfer_pause / transfer_resume / transfer_cancel /
//! transfer_reinitiate / transfer_clear / login_request_code / login_verify /
//! login_submit_code / login_status / login_evict / login_cancel / login_qr_begin /
//! login_qr_status / approval_respond / logout / update_check / update_state /
//! update_apply 全部经 `rpc()` 包装:通用命令 10s 超时;
//! list/stat/fs_move/fs_copy 走浏览超时(RPC_TIMEOUT_BROWSE,35s,ctrl 单
//! 请求往返 15s + 打洞 10s 的合法上界);update_check 同走浏览超时(清单
//! 拉取是网络请求,daemon 侧 15s 超时 + 连接 10s,10s 通用超时会误杀慢
//! 网络合法检查);transfer_clear 同走浏览超时(upload/remote_copy 的对端
//! cleanup_outbox 回执是 ctrl 网络面);transfer_start 起始校验快、
//! transfer_list 读注册表快、pause/resume/cancel/reinitiate 置门/建卡即
//! 返,通用超时。另有本机命令
//! clipboard_files(Windows CF_HDROP 直读,Task 12;unix = daemon RPC
//! `clipboard.system_files` 单点,V4-3 T11——Nautilus/Finder 复制 → 粘贴
//! 上传)、copy_text(Windows CF_UNICODETEXT 直写,P4b 地址栏复制路径兜
//! 底;unix = daemon RPC `clipboard.system_set_text` 经 SetText 命令缝,
//! T11)、pick_folder(目录选择器)、
//! pick_ca_cert(登录表单自签 CA 证书选择器;fix-wave Defect B)与
//! take_open_update_request(冷启动 `--update-page` 路由标记,lib.rs)——
//! pick_* 两命令均非 RPC;RpcError → 错误串(形态见 `rpc_err`:无 data
//! 人读串,带 data 整体 JSON)。

use anyhow::Context as _;
use mtdss_ipc::{find_daemon_bin, mtdss_home, EventFrame, IpcClient, RpcError};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter as _, Manager as _, State};
use tokio::sync::RwLock;

/// RPC 调用超时:UI 不悬挂在无响应的 daemon 上。
pub(crate) const RPC_TIMEOUT: Duration = Duration::from_secs(10);
/// list/stat 浏览专用超时:daemon 侧冷启动远端浏览合法上界约 30s
/// (REST 目录拉取 15s + 打洞 10s + 请求 15s 链路),35s 留余量;
/// 其余命令仍用 10s 保持响应灵敏。
const RPC_TIMEOUT_BROWSE: Duration = Duration::from_secs(35);
/// 拉起 daemon 后的连接重试窗口。
const CONNECT_WINDOW: Duration = Duration::from_secs(10);
/// 连接重试间隔。
const CONNECT_RETRY: Duration = Duration::from_millis(500);
/// 心跳探活间隔(daemon 死亡检测)。
const HEARTBEAT: Duration = Duration::from_secs(5);

/// 全局桥状态:当前可用的 IPC 客户端(pump 任务维护,命令只读)。
#[derive(Default)]
pub struct DaemonBridge {
    client: RwLock<Option<Arc<IpcClient>>>,
    /// 在途 RPC 计数(rpc() 进出 ±1,InflightGuard RAII 配对)。heartbeat
    /// 探活的跳过判据:daemon 侧每连接逐帧**串行**分发(crates/ipc
    /// read_loop),探活帧与命令帧共用一条连接时排在长命令(浏览
    /// RPC_TIMEOUT_BROWSE 35s 档)之后,10s 探活预算必然先到 → 误判
    /// daemon 死亡 → 断连重连发 daemon://connected → 前端 resetToDevices
    /// 把用户从浏览位弹回设备视图(spec 2026-11-05-mtdss-v3p3 §17.3:
    /// 树成员子级加载慢时导航跳设备位的根因)。命令在途时跳过探活。
    inflight: AtomicUsize,
}

impl DaemonBridge {
    async fn client(&self) -> Result<Arc<IpcClient>, String> {
        self.client
            .read()
            .await
            .clone()
            .ok_or_else(|| "code -32000: daemon 未连接".to_string())
    }
}

/// 探活本轮是否该发起(纯决策,单测钉 §17.3 根因修):在途命令为零才探。
/// 在途命令自带 10s/35s 超时兜底(失败已向 UI 呈现),排空后下一轮 tick
/// 恢复探活,daemon 真死检测不受损(空载 5s 周期照旧)。
fn heartbeat_probe_due(inflight: usize) -> bool {
    inflight == 0
}

/// 在途计数 +1 的 RAII 守卫:任意收尾路径(返回/超时/panic 展开)经 Drop
/// 配对 -1(与 crates/ipc CountGuard 同手法)。
struct InflightGuard<'a>(&'a AtomicUsize);
impl<'a> InflightGuard<'a> {
    fn new(n: &'a AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n)
    }
}
impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// RpcError → 前端错误串:无 `data` 保持 `code N: message` 人读形态
/// (离线/超时/未连接/参数错等桥接面字节不变);FsError 驱动的错误
/// (M4a-6 起 `data = {"kind": <FsError 稳定码>}`)整体序列化为 JSON
/// 文本,`data.kind` 随报文到达前端——UI 侧 daemon.ts `toRpcError` 双
/// 形态还原,确认梯 RECYCLE_UNAVAILABLE 与冲突预扫 NOT_FOUND 的类型化
/// 判定依此(标记串子串匹配已废,双端不留双轨)。
fn rpc_err(e: RpcError) -> String {
    if e.data.is_some() {
        serde_json::to_string(&e).unwrap_or_else(|_| format!("code {}: {}", e.code, e.message))
    } else {
        format!("code {}: {}", e.code, e.message)
    }
}

/// 单次 RPC 调用:超时 + 错误整形。所有命令走这里;list/stat 传
/// `RPC_TIMEOUT_BROWSE`(冷启动远端浏览链路较长),其余传 `RPC_TIMEOUT`。
/// 在途计数经 InflightGuard 进出配对(pump 探活按其跳过,§17.3 根因修)。
/// `pub(crate)`:cmd_settings(设置面命令桥,V3-4 §5)复用同一泵与超时。
pub(crate) async fn rpc(
    state: &State<'_, DaemonBridge>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let client = state.client().await?;
    let _guard = InflightGuard::new(&state.inflight);
    match tokio::time::timeout(timeout, client.call(method, params)).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(rpc_err(e)),
        Err(_) => Err(format!(
            "code -32000: RPC 调用超时({}s): {method}",
            timeout.as_secs()
        )),
    }
}

/// 更新进行中守卫(Task 12 / D11,纯决策面可测):update-in-progress 标记
/// 在场 → 拒绝拉起新 daemon(安装器即将接管;桥保持既有离线重试节奏,
/// 更新收尾后自然恢复)。
fn spawn_blocked(home: &std::path::Path) -> bool {
    mtdss_ipc::update_in_progress(home).is_some()
}

/// 后台拉起 mtdssd:隐藏控制台窗口(Windows),环境原样继承,
/// 不传 --no-tray(托盘正常拉起)。daemon 已在运行时新实例会因
/// 套接字占用自行退出,无害。更新进行中(标记在场)不拉起(Err 由
/// pump 既有臂 warn 留痕)。
fn spawn_daemon() -> anyhow::Result<std::path::PathBuf> {
    if spawn_blocked(&mtdss_home()) {
        return Err(anyhow::anyhow!("更新进行中,请稍候"));
    }
    let bin = find_daemon_bin()
        .ok_or_else(|| anyhow::anyhow!("未找到 mtdssd 可执行文件(MTDSSD_BIN/发布目录/target)"))?;
    let mut cmd = std::process::Command::new(&bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .with_context(|| format!("拉起 {}", bin.display()))?;
    Ok(bin)
}

/// 尝试连接一次;失败返回 None(快速失败,不重试)。
async fn try_connect() -> Option<Arc<IpcClient>> {
    IpcClient::connect(&mtdss_home()).await.ok().map(Arc::new)
}

/// 常驻 pump:连接 → 事件转发 → 探活失败重连,永生循环。探活在命令在途
/// 时跳过(heartbeat_probe_due;§17.3 根因修——探活帧与命令共用连接且
/// daemon 逐帧串行分发,长命令在途时探活必被堵到超时误判死亡)。
async fn pump(handle: AppHandle) {
    let bridge = handle.state::<DaemonBridge>();
    loop {
        // 1) daemon 已在则直连;否则拉起后在窗口内重试
        let mut client = try_connect().await;
        if client.is_none() {
            match spawn_daemon() {
                Ok(bin) => tracing::info!("已拉起 daemon: {}", bin.display()),
                Err(e) => tracing::warn!("拉起 daemon 失败: {e:#}"),
            }
            let deadline = Instant::now() + CONNECT_WINDOW;
            while client.is_none() && Instant::now() < deadline {
                tokio::time::sleep(CONNECT_RETRY).await;
                client = try_connect().await;
            }
        }
        let Some(client) = client else {
            // 没有可执行文件可拉:等一会再来一轮(用户可能手动启动 daemon)
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        };
        *bridge.client.write().await = Some(client.clone());
        // 连接建立信号:冷启动场景下前端挂载时的三连 RPC 会先失败
        // (daemon 尚未拉起),而 daemon 事件只在状态翻转时发、ipc serve
        // 对新连接也不重放快照——没有这个信号,前端会永久滞留引导态。
        // 每次(重)连成功都发,前端以重拉全量作幂等响应。
        if let Err(e) = handle.emit("daemon://connected", json!({})) {
            tracing::warn!(err = %e, "连接信号发送失败");
        }
        tracing::info!("daemon IPC 已连接");

        // 2) 事件转发 + 心跳探活
        let mut events = client.events();
        let mut tick = tokio::time::interval(HEARTBEAT);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut alive = true;
        while alive {
            tokio::select! {
                evt = events.recv() => match evt {
                    Ok(frame) => forward(&handle, frame),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(skipped = n, "事件泵滞后,跳过");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => alive = false,
                },
                _ = tick.tick() => {
                    // hello 探活:写失败/超时/断开都视作 daemon 不可用。
                    // 在途命令排队守卫(heartbeat_probe_due,§17.3 根因修):
                    // 探活帧与命令帧共用一条连接,daemon 侧逐帧串行分发,
                    // 长命令(浏览 35s 档)在途时探活被堵到 10s 预算先到,
                    // 误判死亡 → 断连重连 → daemon://connected → 前端
                    // resetToDevices 弹回设备视图(树成员子级加载慢导航跳
                    // 设备位)。命令在途时本轮跳过;排空后下一轮 tick 恢复。
                    if heartbeat_probe_due(bridge.inflight.load(Ordering::SeqCst)) {
                        let probe = tokio::time::timeout(
                            RPC_TIMEOUT,
                            client.call("hello", json!({})),
                        );
                        if matches!(probe.await, Ok(Err(_)) | Err(_)) {
                            tracing::warn!("daemon 探活失败,重连");
                            alive = false;
                        }
                    }
                }
            }
        }

        // 3) 断开:清状态,重进外层循环
        *bridge.client.write().await = None;
        tracing::info!("daemon IPC 已断开,等待重连");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// daemon 事件的桥侧动作([`event_action`] 的返回面,单测见 tests)。
#[derive(Debug, PartialEq, Eq)]
enum EventAction {
    /// 转发为窗口事件(名字随值;参数原样透传给前端)。
    Forward(&'static str),
    /// 桥侧直接动作:守护进程优雅退出(`event.quit`)→ 关掉 UI。
    QuitApp,
    /// 未知事件:忽略。
    Ignore,
}

/// daemon 事件方法名 → 桥动作(纯函数)。既有事件映射窗口事件名,与
/// daemon 侧 `EventFrame` 契约逐字对齐;`event.quit`(fix-wave Defect D)
/// 是守护进程**优雅退出**(托盘「退出」/Ctrl-C 汇入 `Daemon::shutdown`
/// 入口)的专属信号——桥直接退出 app(窗口随之关闭),不经前端:前端
/// 挂死/无窗状态也能收口。崩溃/被杀不会有此帧,断连仍走既有探活失败 →
/// 重连循环 + 前端 M3b 离线态,绝不因 IPC 断连连坐关窗。未知方法忽略。
/// V3-1 增两枚:`event.approval`(新终端审批请求,受信终端弹窗)与
/// `event.device_evicted`(本设备被移出,回登录面);`event.devices_changed`
/// **不转发**——daemon 侧收到该 Notice 即自刷快照并广播既有 `event.devices`
/// (hub.rs devices_changed 臂),UI 沿用该面即可,桥显式忽略(与未知事件
/// 同臂,见 tests 钉死)。
fn event_action(method: &str) -> EventAction {
    match method {
        "event.online" => EventAction::Forward("daemon://online"),
        "event.devices" => EventAction::Forward("daemon://devices"),
        "event.send_log" => EventAction::Forward("daemon://send_log"),
        "event.login" => EventAction::Forward("daemon://login"),
        // Task 13:传输作业事件(状态翻转即发/进度 ≥400ms 节流)与接收
        // 完成通知(OS 通知 daemon 侧已发,UI 仅窗内回显同文案)。
        "event.transfer" => EventAction::Forward("daemon://transfer"),
        "event.notify" => EventAction::Forward("daemon://notify"),
        // Task 15:更新状态机事件(状态翻转即发/进度 ≥400ms 节流;帧 =
        // 状态 JSON 同形,reducer 见前端 lib/update.ts)。
        "event.update" => EventAction::Forward("daemon://update"),
        // V3-1 Task 10:登录审批/被移除两事件(前端消费面见 lib/daemon
        // listenApproval/listenDeviceEvicted)。
        "event.approval" => EventAction::Forward("daemon://approval"),
        "event.device_evicted" => EventAction::Forward("daemon://device_evicted"),
        // V3-3:快捷目录变更通告(payload = {"key":...}),前端据此失效
        // 快捷目录缓存重拉(kv.get)。
        "event.data_changed" => EventAction::Forward("daemon://data_changed"),
        // V4-2 Task 11:剪切板变更通告(payload = {"ids":[...]},增量 id
        // 集),剪切板窗前端据此合并去抖后整单重拉。
        "event.clipboard_changed" => EventAction::Forward("daemon://clipboard_changed"),
        "event.quit" => EventAction::QuitApp,
        _ => EventAction::Ignore,
    }
}

/// daemon 事件 → 窗口事件 / 桥动作(映射见 [`event_action`])。
fn forward(handle: &AppHandle, frame: EventFrame) {
    match event_action(&frame.method) {
        EventAction::Forward(event) => {
            if let Err(e) = handle.emit(event, frame.params) {
                tracing::warn!(%event, err = %e, "窗口事件转发失败");
            }
        }
        EventAction::QuitApp => {
            tracing::info!("收到 event.quit(守护进程优雅退出),关闭 UI");
            handle.exit(0);
        }
        EventAction::Ignore => {}
    }
}

/// 在 setup 钩子里调用:装配桥状态并拉起常驻 pump 任务。
/// 管理的是 `DaemonBridge` 本体(命令侧 `State<DaemonBridge>` 由此解析),
/// pump 任务经 `handle.state::<DaemonBridge>()` 拿到同一实例写入客户端。
pub fn setup(handle: AppHandle) {
    handle.manage(DaemonBridge::default());
    tauri::async_runtime::spawn(pump(handle));
}

// ---------- Tauri 命令(九个) ----------

/// `hello`:握手/探活 → {version, logged_in, device}。
#[tauri::command]
pub async fn daemon_hello(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "hello", json!({}), RPC_TIMEOUT).await
}

/// `status`:运行态快照 → {logged_in, online, server, device, recv_dir}。
#[tauri::command]
pub async fn status(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "status", json!({}), RPC_TIMEOUT).await
}

/// `devices`:设备目录快照 → {devices:[{device_id,name,platform,online
/// [,created_at](R1 透传,旧 daemon 缺键)}]}。
#[tauri::command]
pub async fn devices(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "devices", json!({}), RPC_TIMEOUT).await
}

/// `list {device,path}` → {entries,truncated}(path 空串 = 根卷;
/// 对端离线报 `code 3: …`,其余浏览失败 `code 1: …`;冷启动远端浏览
/// 链路长,走浏览超时 RPC_TIMEOUT_BROWSE)。
/// r70m field:照片虚拟根(/照片图库)list 放宽到 310s——**UI 桥此前 35s
/// 先于引擎侧 300s 照片预算掐死请求**(实机:PC 开安卓相册 35s 超时,开
/// iOS 相册内容更多反而正常 = 安卓首列慢、非挂死;daemon 面 r67/r68 已
/// 300s,UI 桥没跟上)。非照片路径维持 35s。
#[tauri::command]
pub async fn list(
    state: State<'_, DaemonBridge>,
    device: String,
    path: String,
) -> Result<Value, String> {
    let timeout = if path.starts_with("/照片图库") {
        Duration::from_secs(310)
    } else {
        RPC_TIMEOUT_BROWSE
    };
    rpc(
        &state,
        "list",
        json!({ "device": device, "path": path }),
        timeout,
    )
    .await
}

/// `stat {device,path}` → {entry}(参数与错误映射同 list,单条查询;
/// 走浏览超时 RPC_TIMEOUT_BROWSE,同 list)。
#[tauri::command]
pub async fn stat(
    state: State<'_, DaemonBridge>,
    device: String,
    path: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "stat",
        json!({ "device": device, "path": path }),
        RPC_TIMEOUT_BROWSE,
    )
    .await
}

/// `delete {device,paths,force}` → {deleted,recycled,failed}(同机操作面:
/// 回收优先,可回收成功即静默;设施级回收不可用整体拒绝 code 1 且报文含
/// 「回收站不可用」标记,操作端确认后 force=true 整批重发;对端离线
/// code 3。本机回收/永久删为快操作,走通用超时 RPC_TIMEOUT)。
#[tauri::command]
pub async fn delete(
    state: State<'_, DaemonBridge>,
    device: String,
    paths: Vec<String>,
    force: bool,
) -> Result<Value, String> {
    rpc(
        &state,
        "delete",
        json!({ "device": device, "paths": paths, "force": force }),
        RPC_TIMEOUT,
    )
    .await
}

/// `fs_move {device, pairs:[{from,to}], skip?, overwrite?}` →
/// {moved,failed,skipped}(Task 12 device_copy 剪切面:同机 ctrl move,无
/// 网络传输;对远端设备走 ctrl 打洞链路,长尾同浏览 →
/// RPC_TIMEOUT_BROWSE)。skip/overwrite 为可选冲突策略表(M4a-4,UI 冲突
/// 对话框裁决;判定键 = pairs 的 `to` 原串,引擎侧匹配),缺省不携键 =
/// legacy(与旧请求报文逐字节同形);daemon 响应回带 skipped 名单,原样
/// 透传。
#[tauri::command]
pub async fn fs_move(
    state: State<'_, DaemonBridge>,
    device: String,
    pairs: Vec<MovePair>,
    skip: Option<Vec<String>>,
    overwrite: Option<Vec<String>>,
) -> Result<Value, String> {
    let mut params = json!({
        "device": device,
        "pairs": pairs.iter().map(|p| json!({ "from": p.from, "to": p.to })).collect::<Vec<_>>(),
    });
    if let Some(s) = skip {
        params["skip"] = json!(s);
    }
    if let Some(o) = overwrite {
        params["overwrite"] = json!(o);
    }
    rpc(&state, "move", params, RPC_TIMEOUT_BROWSE).await
}

/// fs_move 的 pairs 元素(serde 反序列化形;daemon 侧同形)。
#[derive(serde::Serialize, serde::Deserialize)]
pub struct MovePair {
    pub from: String,
    pub to: String,
}

/// `fs_copy {device, paths, dir, skip?, overwrite?}` →
/// {copied,failed,skipped}(Task 12 device_copy 复制面:同机 ctrl copy,
/// fs::copy_paths;超时口径同 fs_move)。策略面同 fs_move(M4a-4):判定
/// 键 = 引擎 policy_key(dir, name) 形(目标目录拼名),UI 侧经 lib/paste
/// 换算后透传;缺省不携键 = legacy。
#[tauri::command]
pub async fn fs_copy(
    state: State<'_, DaemonBridge>,
    device: String,
    paths: Vec<String>,
    dir: String,
    skip: Option<Vec<String>>,
    overwrite: Option<Vec<String>>,
) -> Result<Value, String> {
    let mut params = json!({ "device": device, "paths": paths, "dir": dir });
    if let Some(s) = skip {
        params["skip"] = json!(s);
    }
    if let Some(o) = overwrite {
        params["overwrite"] = json!(o);
    }
    rpc(&state, "copy", params, RPC_TIMEOUT_BROWSE).await
}

/// `transfer_start {…}` → {job_id}(Task 12):transfer.start 透传,四形态
/// (upload/download/local_copy/remote_copy)的参数面在 daemon 侧收口。
/// 起始只做同步校验即返 job_id(驱动在 daemon 后台跑),通用超时足够。
#[tauri::command]
pub async fn transfer_start(
    state: State<'_, DaemonBridge>,
    params: Value,
) -> Result<Value, String> {
    rpc(&state, "transfer.start", params, RPC_TIMEOUT).await
}

/// `transfer_list {}` → {jobs:[…]}(Task 13 卡片种子:transfer.list 全量
/// 快照透传;读注册表快,通用超时足够)。
#[tauri::command]
pub async fn transfer_list(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "transfer.list", json!({}), RPC_TIMEOUT).await
}

/// `transfer_pause {id}`(Task 13):暂停透传;作业缺失/已终态/remote_copy
/// 无数据面 → daemon 业务错误(code 1)原样上抛,卡片侧以提示呈现。
#[tauri::command]
pub async fn transfer_pause(
    state: State<'_, DaemonBridge>,
    id: String,
) -> Result<Value, String> {
    rpc(&state, "transfer.pause", json!({ "id": id }), RPC_TIMEOUT).await
}

/// `transfer_resume {id}`(Task 13):恢复透传,错误面同 transfer_pause。
#[tauri::command]
pub async fn transfer_resume(
    state: State<'_, DaemonBridge>,
    id: String,
) -> Result<Value, String> {
    rpc(&state, "transfer.resume", json!({ "id": id }), RPC_TIMEOUT).await
}

/// `transfer_cancel {id}`(Task 13):取消透传;缺失/已终态 → 业务错误。
#[tauri::command]
pub async fn transfer_cancel(
    state: State<'_, DaemonBridge>,
    id: String,
) -> Result<Value, String> {
    rpc(&state, "transfer.cancel", json!({ "id": id }), RPC_TIMEOUT).await
}

/// `transfer_reinitiate {id}`(v2-P2 Task 9):重新发起透传;失败/中断记录
/// 翻新重发(新 id daemon 侧铸造),done/cancelled/进行态拒 → code 1。
/// 同步面与 transfer_start 同类(本地预检 + 建卡,重发编排/驱动均在
/// daemon 后台),通用超时足够。
#[tauri::command]
pub async fn transfer_reinitiate(
    state: State<'_, DaemonBridge>,
    id: String,
) -> Result<Value, String> {
    rpc(&state, "transfer.reinitiate", json!({ "id": id }), RPC_TIMEOUT).await
}

/// `transfer_clear {id}`(v2-P2 Task 9):清除透传;upload/remote_copy 需
/// 对端 cleanup_outbox 回执(ctrl 网络面,与 fs_move/fs_copy 同类),走
/// 浏览超时防误杀慢链路合法回执;对端离线 code 3(任务保留可重试),
/// done/live 态拒清 → code 1。
#[tauri::command]
pub async fn transfer_clear(
    state: State<'_, DaemonBridge>,
    id: String,
) -> Result<Value, String> {
    rpc(&state, "transfer.clear", json!({ "id": id }), RPC_TIMEOUT_BROWSE).await
}

/// `update_check {}` → 状态 JSON(Task 15):update.check 强制检查透传
/// (拉 manifest/验签/版本比对在 daemon 侧收口)。清单拉取是网络请求
/// (daemon 侧 15s 超时)+ 连接上界 10s,通用 10s 超时会误杀慢网络下的
/// 合法检查 → 沿浏览超时 RPC_TIMEOUT_BROWSE(35s)。
#[tauri::command]
pub async fn update_check(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "update.check", json!({}), RPC_TIMEOUT_BROWSE).await
}

/// `update_state {}` → 状态 JSON(Task 15):update.state 快照读(内存
/// 投影,微秒级),通用超时足够。
#[tauri::command]
pub async fn update_state(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "update.state", json!({}), RPC_TIMEOUT).await
}

/// `update_apply {version?}` → 状态 JSON(Task 15):安装入口透传。
/// version 缺省 = 已检得的清单缓存(daemon fail() 后缓存保留,可直接
/// 重试);显式版本走钉扎 URL(回滚/降级场景,daemon 接受)。立即拒绝
/// (空闲门 JOBS_ACTIVE / 无清单 / 验签失败)在通用超时内如实回传;
/// 真正开工后(downloading → installing)耗时远超任何合理超时——UI 状
/// 态由事件流(daemon://update)驱动,安装序列末尾 daemon 退出即连接
/// 断开,前端以事件面收尾,**不依赖本调用的返回值**。
#[tauri::command]
pub async fn update_apply(
    state: State<'_, DaemonBridge>,
    version: Option<String>,
) -> Result<Value, String> {
    let mut params = json!({});
    if let Some(v) = version {
        params["version"] = json!(v);
    }
    rpc(&state, "update.apply", params, RPC_TIMEOUT).await
}

/// `clipboard_files {}` → {files:[…]}(Windows 直读系统剪贴板 CF_HDROP;
/// 其余平台恒空表)。Explorer 复制 → MTDSS 粘贴上传的反向入口;空表 =
/// 无文件剪贴板(粘贴 no-op,不放大为错误)。剪贴板 Win32 调用毫秒级但
/// 可能被他进程短暂持有,落 spawn_blocking 免占异步 worker。
#[cfg(windows)]
#[tauri::command]
pub async fn clipboard_files() -> Result<Value, String> {
    tokio::task::spawn_blocking(clipboard_imp::read_files)
        .await
        .map(|files| json!({ "files": files }))
        .map_err(|e| format!("剪贴板读取任务失败:{e}"))
}

/// 非 Windows 正身(V4-3 T11):经 daemon RPC `clipboard.system_files`
/// 单点读(Linux 活动层同步读 / macOS 泵拍单次读;headless/读败 daemon
/// 侧折**空表不 Err**——粘贴 no-op,Windows 桥语义对齐)。扁平字符串
/// 数组即 Windows 直读臂的同一契约,前端零分叉。
#[cfg(not(windows))]
#[tauri::command]
pub async fn clipboard_files(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "clipboard.system_files", json!({}), RPC_TIMEOUT).await
}

/// `copy_text {text}`(P4b Task 4 地址栏「复制路径」兜底):写文本进系统
/// 剪贴板(CF_UNICODETEXT)。前端优先 navigator.clipboard.writeText
/// (WebView2 安全上下文可用),此桥命令是其失败时的回退,不触 daemon。
/// Win32 剪贴板调用毫秒级但可能被他进程短暂持有,落 spawn_blocking
/// (与 clipboard_files 同口径)。
#[cfg(windows)]
#[tauri::command]
pub async fn copy_text(text: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || clipboard_imp::write_text(&text))
        .await
        .map_err(|e| format!("剪贴板写入任务失败:{e}"))?
}

/// 非 Windows 正身(V4-3 T11):navigator.clipboard 主路径失败时的兜底,
/// 经 daemon RPC `clipboard.system_set_text` 走 SetText 命令缝写系统板
/// (Linux clipx11 / macOS clipmac 泵臂消费,防回声记条 id;Windows 泵臂
/// 同缝同语义)。best-effort 入队:通道满/剪切板层缺席 daemon 侧静默弃
/// (留痕不报错),`{ok:true}` 即入队收据——与 Windows 直写臂同返回形态
/// (Result<(),String>)。
#[cfg(not(windows))]
#[tauri::command]
pub async fn copy_text(state: State<'_, DaemonBridge>, text: String) -> Result<(), String> {
    rpc(
        &state,
        "clipboard.system_set_text",
        json!({ "text": text }),
        RPC_TIMEOUT,
    )
    .await
    .map(|_| ())
}

/// `pick_folder {}` → {dir:String|null}(Task 12「下载到本机…」落点:系统
/// 目录选择器,tauri-plugin-dialog 包装)。回调式 API 经 oneshot 归位
/// async;用户取消 → dir:null。Mutex<Option<Sender>> 保证 FnOnce 回调至多
/// 发送一次(对话框被系统吞掉回调的防御面)。
#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Result<Value, String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = std::sync::Mutex::new(Some(tx));
    app.dialog().file().pick_folder(move |folder| {
        // 锁中毒 = 对话框回调已消费过发送槽:直接放弃(至多一次语义)。
        if let Ok(mut guard) = tx.lock()
            && let Some(tx) = guard.take()
        {
            let dir =
                folder.and_then(|fp| fp.into_path().ok().map(|p| p.to_string_lossy().into_owned()));
            let _ = tx.send(dir);
        }
    });
    let picked = rx.await.map_err(|_| "目录选择器未返回结果".to_string())?;
    Ok(json!({ "dir": picked }))
}

/// `pick_ca_cert {}` → {path:String|null}(登录表单自签 CA 证书选择;系统
/// 文件选择器,tauri-plugin-dialog 包装,回调归位与 [`pick_folder`] 同款)。
/// 不加扩展名过滤:CA 可为 .pem/.crt/.cer 等任意形态(选错文件由 daemon
/// `login.request_code` 报错,错误串原样回显到表单),用户取消 → path:null。
#[tauri::command]
pub async fn pick_ca_cert(app: AppHandle) -> Result<Value, String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = std::sync::Mutex::new(Some(tx));
    app.dialog().file().pick_file(move |file| {
        // 锁中毒 = 对话框回调已消费过发送槽:直接放弃(至多一次语义)。
        if let Ok(mut guard) = tx.lock()
            && let Some(tx) = guard.take()
        {
            let path = file
                .and_then(|fp| fp.into_path().ok())
                .map(|p| p.to_string_lossy().into_owned());
            let _ = tx.send(path);
        }
    });
    let picked = rx.await.map_err(|_| "文件选择器未返回结果".to_string())?;
    Ok(json!({ "path": picked }))
}

/// `login.request_code {server,email,ca?}` → {code}(dev 模式回显验证码)。
#[tauri::command]
pub async fn login_request_code(
    state: State<'_, DaemonBridge>,
    server: String,
    email: String,
    ca: Option<String>,
) -> Result<Value, String> {
    rpc(
        &state,
        "login.request_code",
        json!({ "server": server, "email": email, "ca": ca }),
        RPC_TIMEOUT,
    )
    .await
}

/// `login.verify {email,code,name?}` → status 判别形态(ok/approval/limit/
/// denied/expired,daemon step_json 投影;旧服务器缺 status 由 daemon 容错
/// 为 ok)。V3-1 前端消费面见 lib/login parseLoginStep。
#[tauri::command]
pub async fn login_verify(
    state: State<'_, DaemonBridge>,
    email: String,
    code: String,
    name: Option<String>,
) -> Result<Value, String> {
    rpc(
        &state,
        "login.verify",
        json!({ "email": email, "code": code, "name": name }),
        RPC_TIMEOUT,
    )
    .await
}

/// `login.submit_code {session_id,code}`(V3-1):新终端直输受信终端弹窗
/// 上的 6 位审批码收口登录;响应族同 verify。码错等业务失败 code 1 原样
/// 上抛(弹窗侧内联文案)。
#[tauri::command]
pub async fn login_submit_code(
    state: State<'_, DaemonBridge>,
    session_id: String,
    code: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "login.submit_code",
        json!({ "session_id": session_id, "code": code }),
        RPC_TIMEOUT,
    )
    .await
}

/// `login.status {session_id}`(V3-1):审批轮询收口(3s 档);终态
/// (ok/denied/expired)是正常投影非错误,pending/approval = 继续等。
#[tauri::command]
pub async fn login_status(
    state: State<'_, DaemonBridge>,
    session_id: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "login.status",
        json!({ "session_id": session_id }),
        RPC_TIMEOUT,
    )
    .await
}

/// `login.evict {enroll_token,device_id}`(V3-1):踢选屏动作,消费单次
/// 凭据移出所选设备并即时腾位,本机 enroll 收口登录。
#[tauri::command]
pub async fn login_evict(
    state: State<'_, DaemonBridge>,
    enroll_token: String,
    device_id: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "login.evict",
        json!({ "enroll_token": enroll_token, "device_id": device_id }),
        RPC_TIMEOUT,
    )
    .await
}

/// `login.cancel {}`(V3-1):作废本地待登录续接槽(daemon 幂等;服务端
/// 会话无取消端点,靠自身 TTL 收口)。
#[tauri::command]
pub async fn login_cancel(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "login.cancel", json!({}), RPC_TIMEOUT).await
}

/// `login.qr_begin {server,ca?,name?}`(V3-1):扫码登录发起 →
/// `{qr_url,token,expires_at}`(daemon 拼 `https://www.mtdss.top/qr?t=`,
/// 120s)。ca/name 缺省传 null(daemon Option → None,name 落主机名)。
#[tauri::command]
pub async fn login_qr_begin(
    state: State<'_, DaemonBridge>,
    server: String,
    ca: Option<String>,
    name: Option<String>,
) -> Result<Value, String> {
    rpc(
        &state,
        "login.qr_begin",
        json!({ "server": server, "ca": ca, "name": name }),
        RPC_TIMEOUT,
    )
    .await
}

/// `login.qr_status {token}`(V3-1):扫码轮询收口(2s 档);pending 是
/// 正常投影,响应族同 verify。
#[tauri::command]
pub async fn login_qr_status(
    state: State<'_, DaemonBridge>,
    token: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "login.qr_status",
        json!({ "token": token }),
        RPC_TIMEOUT,
    )
    .await
}

/// `approval.respond {session_id,allow}`(V3-1):受信终端应答审批请求
/// (Bearer=当前会话;allow=false 一票否决)。未登录/已裁决等业务失败
/// 原样上抛(弹窗侧 toast)。
#[tauri::command]
pub async fn approval_respond(
    state: State<'_, DaemonBridge>,
    session_id: String,
    allow: bool,
) -> Result<Value, String> {
    rpc(
        &state,
        "approval.respond",
        json!({ "session_id": session_id, "allow": allow }),
        RPC_TIMEOUT,
    )
    .await
}

/// `kv.get {key}`(V3-3):快捷目录键值读取(透传 daemon;键不存在
/// not_found 带 `data.kind`,错误串化机制不动,TS 侧 toRpcError 可还原)。
#[tauri::command]
pub async fn kv_get(state: State<'_, DaemonBridge>, key: String) -> Result<Value, String> {
    rpc(&state, "kv.get", json!({ "key": key }), RPC_TIMEOUT).await
}

/// `kv.put {key,value}`(V3-3):快捷目录键值写入(透传 daemon;daemon
/// 侧收到后广播 `event.data_changed {key}` 通告各端失效缓存)。
#[tauri::command]
pub async fn kv_put(
    state: State<'_, DaemonBridge>,
    key: String,
    value: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "kv.put",
        json!({ "key": key, "value": value }),
        RPC_TIMEOUT,
    )
    .await
}

/// `preview_open {device_id?,path,mtime?,size?}` → `{handle,port,token}`
/// (V4-1 T19 桌面桥,T22 前直连 daemon IPC,沿 kv_get/kv_put 先例):文件
/// 标识换短时回环句柄——透传 daemon preview_open(T4 IPC 面)。device_id
/// 缺省(None)= 本机;远端须携 size(浏览条目快照)。UI 据返回拼
/// `http://127.0.0.1:{port}/f/{handle}/thumb?w=` 等回环 URL,鉴权
/// `Authorization: Bearer <token>`(webview `<img>` 不吃头,容器面
/// fetch→blob 收口)。
#[tauri::command]
pub async fn preview_open(
    state: State<'_, DaemonBridge>,
    device_id: Option<String>,
    path: String,
    mtime: Option<i64>,
    size: Option<u64>,
) -> Result<Value, String> {
    rpc(
        &state,
        "preview_open",
        json!({
            "device_id": device_id,
            "path": path,
            "mtime": mtime,
            "size": size,
        }),
        RPC_TIMEOUT,
    )
    .await
}

/// `preview_close {handle}`(V4-1 T19 桥接):句柄引用计数减一,归零即
/// 关闭(源端工作随停);透传 daemon preview_close,幂等(未知/已过期
/// handle 同样成功)。
#[tauri::command]
pub async fn preview_close(state: State<'_, DaemonBridge>, handle: String) -> Result<Value, String> {
    rpc(
        &state,
        "preview_close",
        json!({ "handle": handle }),
        RPC_TIMEOUT,
    )
    .await
}

/// `login.logout`:登出(daemon 侧幂等)。
#[tauri::command]
pub async fn logout(state: State<'_, DaemonBridge>) -> Result<(), String> {
    rpc(&state, "login.logout", json!({}), RPC_TIMEOUT).await.map(|_| ())
}

// ---------- 超级剪切板(V4-2 Task 11;daemon clipboard.* 透传;R1 双开关模型:copy/make_newest/sync_get/sync_set,confirm/import 臂退役) ----------

/// 剪切板独立窗 label(WebviewWindow 唯一标签;单例复用判定键)。
const CLIPBOARD_WINDOW_LABEL: &str = "clipboard";

/// 剪切板窗入口页 URL(带进程 nonce,popout.rs r16 同款防线):WebView2
/// 对入口 html 走启发式缓存,升级安装后旧 html+旧 hash JS 可整体命中陈
/// 缓存(弹窗「没做出来」三件套的现场形态)。每进程一枚 nonce,入口
/// URL 变即缓存必 miss;hash 资产名自版本,二级缓存无害。
fn clipboard_page_url() -> String {
    use std::sync::OnceLock;
    static NONCE: OnceLock<String> = OnceLock::new();
    let n = NONCE.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
            .to_string()
    });
    format!("clipboard.html?v={n}")
}

/// `open_clipboard_window {}`(Task 11):超级剪切板独立窗——单例复用:
/// 窗在场即 unminimize+show+set_focus 置前(不重建不重载,页面状态保留;
/// unminimize 先行,Windows 的 show 不反转最小化态,lib.rs 单实例回调同
/// 款顺序);缺席才运行时创建(可见起步,popout.rs 同款已证路径;420×640)。
/// 入口:侧栏「超级剪切板」按钮,与热键路由(daemon Alt+Shift+V 拉起
/// ui.exe `--clipboard-page` → 冷启动标记/单实例转发 → 前端消费)双入口
/// 共用。
#[tauri::command]
pub async fn open_clipboard_window(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(CLIPBOARD_WINDOW_LABEL) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    use tauri::webview::WebviewWindowBuilder;
    use tauri::WebviewUrl;
    WebviewWindowBuilder::new(
        &app,
        CLIPBOARD_WINDOW_LABEL,
        WebviewUrl::App(clipboard_page_url().into()),
    )
    .title("超级剪切板")
    // R4t→R4u 用户钦定收口:540×640 恰好双向填满——chrome(标题 40+页
    // 签 44)后栈区 544 高,卡边 516+叠边 28=544、516+左右边距 24=540,
    // 无侧缝无底缝(620 过宽两侧空、420 卡被钳纵向空)。
    .inner_size(540.0, 640.0)
    .visible(true)
    .build()
    .map_err(|e| format!("创建剪切板窗口失败: {e}"))?;
    Ok(())
}

/// `close_clipboard_window {}`(Task 11):剪切板窗销毁(页面 Esc/X 收口
/// 面;窗 label 定点,仅剪切板页调)。destroy 直销(不走 close-requested
/// 事件环,popout.rs 关窗链同款判定);窗已亡幂等成功。
#[tauri::command]
pub async fn close_clipboard_window(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(CLIPBOARD_WINDOW_LABEL) {
        w.destroy().map_err(|e| format!("关闭剪切板窗口失败: {e}"))?;
    }
    Ok(())
}

// ---------- 粘贴传输小窗(V4-2 R3b;daemon WM_RENDERFORMAT 远端臂唤起) ----------

/// 粘贴传输小窗 label 前缀(R4j 用户钦定:按源 id 一窗、无上限、任务
/// 并行——同 id 再粘贴=聚焦既有窗(天然去重),新 id=新窗;capabilities
/// default.json 以通配前缀点名)。
const CLIP_TRANSFER_WINDOW_LABEL_PREFIX: &str = "clipboard-transfer-";

/// 粘贴传输小窗入口页 URL(进程 nonce 防陈缓存,clipboard_page_url 同款
/// 防线:WebView2 对入口 html 的启发式缓存,升级后旧 html+旧 hash JS 可
/// 整体命中——每进程一枚 nonce,入口 URL 变即缓存必 miss)。
fn transfer_page_url() -> String {
    use std::sync::OnceLock;
    static NONCE: OnceLock<String> = OnceLock::new();
    let n = NONCE.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
            .to_string()
    });
    format!("transfer.html?v={n}")
}

/// 置前闪(R4n):Windows 臂=topmost 置顶(z 序不受前台激活权限制)+
/// 聚焦,800ms 后摘顶——后台进程派生的窗口没有 SetForegroundWindow 权,
/// 纯 set_focus 会被 Windows 压在 Explorer 后(topmost 是唯一可靠置前面)。
/// unix 臂(V4-3 T1 平台拆分):无前台激活权限模型,show+unminimize+
/// set_focus 原生顺序即前置,不闪 always_on_top(置顶位残尾是新缺陷面,
/// 且 webkit/WKWebView 对瞬间置顶无 Windows 的 z 序豁免语义)。
/// unix 臂不消费 app(摘顶臂 Windows 专属),cfg_attr 收 unused 警告。
#[cfg_attr(not(windows), allow(unused_variables))]
fn bring_to_front(app: &tauri::AppHandle, w: &tauri::WebviewWindow) {
    let _ = w.show();
    #[cfg(not(windows))]
    {
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    #[cfg(windows)]
    {
        let _ = w.set_always_on_top(true);
        let _ = w.set_focus();
        let wh = app.app_handle().clone();
        let wl = w.label().to_string();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(800)).await;
            if let Some(w2) = wh.get_webview_window(&wl) {
                let _ = w2.set_always_on_top(false);
            }
        });
    }
}

/// `open_clipboard_transfer_window {entry_id}`(R3b):粘贴传输小窗——
/// 单例复用:窗在场即 unminimize+show+set_focus 置前(新单由小窗自身的
/// `daemon://open-clipboard-transfer` 自听接手:空闲态换单、忙态仅聚焦,
/// 窗口内语义自裁);缺席才运行时创建(可见起步,popout.rs 同款已证路径;
/// 440×520)。entry_id 经 initialization_script 注入
/// `window.__MTDSS_TRANSFER_BOOT__`(popout.rs boot 载荷同缝;webview 每
/// 次加载先于页面脚本执行,取走式消费不落 localStorage)。入参形状在
/// crate 根已校验过一次,此处再门一道(defense in depth:argv 面不可信,
/// id 进 boot 注入串前必须过形)。
#[tauri::command]
pub async fn open_clipboard_transfer_window(
    app: AppHandle,
    entry_id: String,
) -> Result<(), String> {
    if !crate::clip_entry_id_valid(&entry_id) {
        return Err(format!("entry_id 形不合法: {entry_id}"));
    }
    // R4j:label 按源 id 一窗(同 id 聚焦去重;新 id 新窗并行,无上限;
    // capabilities 按前缀通配覆盖,见 CLIP_TRANSFER_WINDOW_LABEL_PREFIX)。
    let label = format!("{CLIP_TRANSFER_WINDOW_LABEL_PREFIX}{entry_id}");
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.unminimize();
        bring_to_front(&app, &w);
        return Ok(());
    }
    let boot_js = format!(
        "window.__MTDSS_TRANSFER_BOOT__ = {};",
        serde_json::json!({ "entry_id": entry_id })
    );
    use tauri::webview::WebviewWindowBuilder;
    use tauri::WebviewUrl;
    WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(transfer_page_url().into()))
        // R4j 用户钦定:窗口名「从 Synshu 复制」(弃「粘贴传输」)。
        .title("从 Synshu 复制")
        // R4j:起步给紧凑高度,前端拿到 claim 后按文件数自适应调高
        // (≤10 行全显,>10 定 10 行列表内滚;见 TransferWindow 量高面)。
        .inner_size(440.0, 260.0)
        .visible(true)
        .initialization_script(boot_js)
        .build()
        .map_err(|e| format!("创建粘贴传输窗口失败: {e}"))?;
    // R4n 用户钦定:粘贴窗必须到最前(此前后台 daemon 派生的进程无前台
    // 权,SetForegroundWindow 被系统拒 → 弹在 Explorer 背后)。topmost
    // 闪置(置顶不受前台权限制)+ 聚焦,800ms 后摘顶恢复正常层级行为。
    if let Some(w) = app.get_webview_window(&label) {
        bring_to_front(&app, &w);
    }
    Ok(())
}

/// `take_clipboard_transfer_target {entry_id}` → Option<String>(R3b):
/// 读走即焚的目标目录转交 stash(写侧 = daemon 拉起的带参 ui 进程,见
/// crate 根 `boot_clipboard_transfer`;读侧 = 小窗挂载面)。读失败/文件
/// 缺席/形不合法恒 None——调用方(小窗)按哨兵同款「无法确定粘贴目标」
/// 错误态收口(daemon 侧 ack 恒回 ok,渲染臂不悬挂)。
#[tauri::command]
pub async fn take_clipboard_transfer_target(entry_id: String) -> Result<Option<String>, String> {
    let Some(path) = crate::clip_transfer_stash_path(&entry_id) else {
        return Ok(None);
    };
    let content = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(_) => return Ok(None),
    };
    // 读走即焚(消费一次;陈旧遗留 = 上次未开窗的滞留,焚后自净)。
    let _ = std::fs::remove_file(&path);
    let target = content.trim();
    if target.is_empty() {
        return Ok(None);
    }
    Ok(Some(target.to_string()))
}

/// `clipboard_list {tab,filter,q,offset,limit}` → {entries,total}(
/// clipboard.list 透传;本地 store 读,通用超时。缺省填充在 TS 侧
/// clipboardwire.ts clipListParams 装配,桥面全参透传不整形)。
#[tauri::command]
pub async fn clipboard_list(
    state: State<'_, DaemonBridge>,
    tab: String,
    filter: String,
    q: String,
    offset: u64,
    limit: u64,
) -> Result<Value, String> {
    rpc(
        &state,
        "clipboard.list",
        json!({ "tab": tab, "filter": filter, "q": q, "offset": offset, "limit": limit }),
        RPC_TIMEOUT,
    )
    .await
}

/// `clipboard_get {id}` → 条目全文 JSON(clipboard.get 透传;text 完整
/// 无 list 页 4 KiB 预览帽)。
#[tauri::command]
pub async fn clipboard_get(state: State<'_, DaemonBridge>, id: String) -> Result<Value, String> {
    rpc(&state, "clipboard.get", json!({ "id": id }), RPC_TIMEOUT).await
}

/// `clipboard_thumb {id,index}` → {jpeg_b64}(clipboard.thumb 透传;单张
/// ≤ 预算帽,通用超时足够)。
#[tauri::command]
pub async fn clipboard_thumb(
    state: State<'_, DaemonBridge>,
    id: String,
    index: u64,
) -> Result<Value, String> {
    rpc(
        &state,
        "clipboard.thumb",
        json!({ "id": id, "index": index }),
        RPC_TIMEOUT,
    )
    .await
}

/// `clipboard_make_newest {id}` → {ok:true}(clipboard.make_newest 透传,
/// R1 改名自 confirm:「设为最新」= 置顶翻 last_device/last_copied_ms +
/// 跨端同步;不再写系统剪切板——写入面 = clipboard.copy / 自动同步引擎)。
#[tauri::command]
pub async fn clipboard_make_newest(
    state: State<'_, DaemonBridge>,
    id: String,
) -> Result<Value, String> {
    rpc(&state, "clipboard.make_newest", json!({ "id": id }), RPC_TIMEOUT).await
}

/// `clipboard_copy {id}` → {ok:true}(clipboard.copy 透传,R1 新增「复制」
/// :仅写系统剪切板(文字 SetText / 文件延迟渲染壳),零 store 变更零置顶
/// 零同步零事件)。
#[tauri::command]
pub async fn clipboard_copy(state: State<'_, DaemonBridge>, id: String) -> Result<Value, String> {
    rpc(&state, "clipboard.copy", json!({ "id": id }), RPC_TIMEOUT).await
}

/// `clipboard_delete {id}` → {ok:true}(clipboard.delete 透传:墓碑+广播,
/// 幂等恒 ok)。
#[tauri::command]
pub async fn clipboard_delete(state: State<'_, DaemonBridge>, id: String) -> Result<Value, String> {
    rpc(&state, "clipboard.delete", json!({ "id": id }), RPC_TIMEOUT).await
}

/// `clipboard_arm_shell {device, files}` → {ok}(R4d:Synshu Ctrl+C **只挂壳
/// 不记条**——用户钦定 Synshu 复制不进超级剪切板;透传 daemon
/// clipboard.arm_shell,文件信息直进 pending 槽)。
#[tauri::command]
pub async fn clipboard_arm_shell(
    state: State<'_, DaemonBridge>,
    device: String,
    files: Vec<ArmShellFile>,
) -> Result<Value, String> {
    rpc(&state, "clipboard.arm_shell", json!({ "device": device, "files": files }), RPC_TIMEOUT).await
}

/// arm_shell 的文件载荷(R4i:path/name/size 透传直通,serde 序列化键
/// = daemon 面参数名)。
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct ArmShellFile {
    pub path: String,
    pub name: String,
    pub size: u64,
}

/// `clipboard_paste_complete {target_dir, names}` → {ok}(R4i 多次粘贴面
/// 收口:粘贴传输完成后,窗口把落盘文件名表(扣除 skip 裁决)交回,
/// daemon 以 self device 直写真实本地 HDROP,后续 Ctrl+V = 原生粘贴)。
#[tauri::command]
pub async fn clipboard_paste_complete(
    state: State<'_, DaemonBridge>,
    target_dir: String,
    names: Vec<String>,
    id: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "clipboard.paste_complete",
        json!({ "target_dir": target_dir, "names": names, "id": id }),
        RPC_TIMEOUT,
    )
    .await
}

/// `clipboard_note_copy {device, paths}` → {ok}(clipboard.note_copy 透传:
/// in-Synshu Ctrl+C 显式记条 + 挂延迟渲染壳——Synshu→Explorer 粘贴的
/// 接线面,R4c 补)。
#[tauri::command]
pub async fn clipboard_note_copy(
    state: State<'_, DaemonBridge>,
    device: String,
    paths: Vec<String>,
) -> Result<Value, String> {
    rpc(&state, "clipboard.note_copy", json!({ "device": device, "paths": paths }), RPC_TIMEOUT)
        .await
}

/// `clipboard_capture_get {}` → {enabled}(clipboard.capture_get 透传:
/// settings 权威,R1 默认开)。
#[tauri::command]
pub async fn clipboard_capture_get(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "clipboard.capture_get", json!({}), RPC_TIMEOUT).await
}

/// `clipboard_capture_set {enabled}` → {ok:true}(clipboard.capture_set
/// 透传:落 settings 持久化 + 沿命令缝通知 clipwin 挂/摘监听)。
#[tauri::command]
pub async fn clipboard_capture_set(
    state: State<'_, DaemonBridge>,
    enabled: bool,
) -> Result<Value, String> {
    rpc(
        &state,
        "clipboard.capture_set",
        json!({ "enabled": enabled }),
        RPC_TIMEOUT,
    )
    .await
}

/// `clipboard_capture_now {}` → {ok, id}(V4-3 T9 手动导入,clipboard.
/// capture_now 透传:经活动层同步读当前系统板入板;Manual 模式导入钮的
/// 唯一调达面;读失败/无可导入业务错词面原样上抛)。
#[tauri::command]
pub async fn clipboard_capture_now(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "clipboard.capture_now", json!({}), RPC_TIMEOUT).await
}

/// `clipboard_sync_get {}` → {enabled}(clipboard.sync_get 透传,R1 新增:
/// 自动同步到系统剪切板,settings 权威,默认关)。
#[tauri::command]
pub async fn clipboard_sync_get(state: State<'_, DaemonBridge>) -> Result<Value, String> {
    rpc(&state, "clipboard.sync_get", json!({}), RPC_TIMEOUT).await
}

/// `clipboard_sync_set {enabled}` → {ok:true}(clipboard.sync_set 透传,
/// R1 新增:落 settings 持久化;引擎逐变更读权威值,无通知面)。
#[tauri::command]
pub async fn clipboard_sync_set(
    state: State<'_, DaemonBridge>,
    enabled: bool,
) -> Result<Value, String> {
    rpc(
        &state,
        "clipboard.sync_set",
        json!({ "enabled": enabled }),
        RPC_TIMEOUT,
    )
    .await
}

// ---------- 粘贴传输小窗 RPC 面(V4-2 R3b;daemon clipboard.transfer_* 三臂透传) ----------

/// `clipboard_transfer_claim {entry_id}` → claim 投影(R3b):文件清单/
/// 总量/来源名/缩略图数(clipboard.transfer_claim 透传;本地 store 读,
/// 通用超时)。文字条目/未知 id = 业务错原样上抛(小窗按错误态呈现)。
#[tauri::command]
pub async fn clipboard_transfer_claim(
    state: State<'_, DaemonBridge>,
    entry_id: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "clipboard.transfer_claim",
        json!({ "entry_id": entry_id }),
        RPC_TIMEOUT,
    )
    .await
}

/// `clipboard_transfer_start {entry_id,target_dir,skip?,overwrite?}` →
/// {job_id}(R3b):既有 download 作业直落目标目录
/// (clipboard.transfer_start 透传;起始同步校验快、驱动在 daemon 后台,
/// 通用超时)。skip/overwrite 为可选冲突策略名单(R3b 重名预扫裁决产
/// 出),缺省不携键 = daemon 侧 policy 缺省。
#[tauri::command]
pub async fn clipboard_transfer_start(
    state: State<'_, DaemonBridge>,
    entry_id: String,
    target_dir: String,
    skip: Option<Vec<String>>,
    overwrite: Option<Vec<String>>,
) -> Result<Value, String> {
    let mut params = json!({ "entry_id": entry_id, "target_dir": target_dir });
    if let Some(s) = skip {
        params["skip"] = json!(s);
    }
    if let Some(o) = overwrite {
        params["overwrite"] = json!(o);
    }
    rpc(
        &state,
        "clipboard.transfer_start",
        params,
        RPC_TIMEOUT,
    )
    .await
}

/// `clipboard_transfer_window_ack {entry_id}` → {ok:true}(R3b 挂载首
/// RPC):clipboard.transfer_window_ack 透传,恰配在场武装槽才引爆渲染
/// 臂的有界等待;恒 ok 无错误面(daemon 侧语义)。
#[tauri::command]
pub async fn clipboard_transfer_window_ack(
    state: State<'_, DaemonBridge>,
    entry_id: String,
) -> Result<Value, String> {
    rpc(
        &state,
        "clipboard.transfer_window_ack",
        json!({ "entry_id": entry_id }),
        RPC_TIMEOUT,
    )
    .await
}

// ---------------------------------------------------------------------------
// Windows 剪贴板 CF_HDROP 直读(Task 12;unsafe FFI 收口在本模块)。
// ---------------------------------------------------------------------------
#[cfg(windows)]
mod clipboard_imp {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
        OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows_sys::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
    use windows_sys::Win32::UI::Shell::DragQueryFileW;

    /// 打开持有重试次数(剪贴板被他进程短暂持有是常态,Excel 等在剪贴板
    /// 上的渲染嗅探会挡几十毫秒)。
    const OPEN_ATTEMPTS: usize = 5;
    /// 重试间隔。
    const OPEN_RETRY_MS: u64 = 15;

    /// 直读系统剪贴板 CF_HDROP → 文件路径表。
    ///
    /// OpenClipboard(null owner) → IsClipboardFormatAvailable(CF_HDROP) →
    /// GetClipboardData → DragQueryFileW 逐条宽串 → CloseClipboard。全程
    /// **只读不取所有权**:GetClipboardData 返回的句柄归剪贴板所有,不得
    /// DragFinish/释放(那只在 OLE GetData 自持介质时才需要)。任何一步
    /// 失败/超窗 → 空表(空内部剪贴板的粘贴本就 no-op,不放大为错误),
    /// 绝不 panic。打开失败重试几轮后放弃;打开成功则 CloseClipboard 恒
    /// 配对(含中途返回路径)。
    pub fn read_files() -> Vec<String> {
        unsafe {
            if !open_with_retry() {
                return Vec::new();
            }
            let files = read_hdrop_paths();
            CloseClipboard();
            files
        }
    }

    /// OpenClipboard 带短重试:全部失败返回 false(放弃 = 空表)。
    unsafe fn open_with_retry() -> bool {
        unsafe {
            for attempt in 0..OPEN_ATTEMPTS {
                if OpenClipboard(std::ptr::null_mut()) != 0 {
                    return true;
                }
                if attempt + 1 < OPEN_ATTEMPTS {
                    std::thread::sleep(std::time::Duration::from_millis(OPEN_RETRY_MS));
                }
            }
            false
        }
    }

    /// 已持剪贴板:CF_HDROP 可用则逐条取宽串路径(两段式查询:先长度后
    /// 内容);句柄不释放(见 read_files 注释)。
    unsafe fn read_hdrop_paths() -> Vec<String> {
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP as u32) == 0 {
                return Vec::new();
            }
            let handle = GetClipboardData(CF_HDROP as u32);
            if handle.is_null() {
                return Vec::new();
            }
            let hdrop: windows_sys::Win32::UI::Shell::HDROP = handle;
            // 0xFFFFFFFF = 取条目计数(不含结尾 NUL 的路径串数)。
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
                if len == 0 {
                    continue; // 防御:空名条目跳过
                }
                let mut buf = vec![0u16; len as usize + 1];
                let got = DragQueryFileW(hdrop, i, buf.as_mut_ptr(), buf.len() as u32);
                if got > 0 {
                    out.push(String::from_utf16_lossy(&buf[..got as usize]));
                }
            }
            out
        }
    }

    /// 写文本进系统剪贴板(CF_UNICODETEXT;地址栏「复制路径」兜底面)。
    ///
    /// OpenClipboard(带短重试)→ GlobalAlloc(GMEM_MOVEABLE)装宽串(含
    /// 结尾 NUL)→ EmptyClipboard(使剪贴板与当前任务关联,Set 才生效)→
    /// SetClipboardData → CloseClipboard。**Set 成功后句柄归剪贴板所有,
    /// 不得 GlobalFree**(仅分配/锁定/Set 失败路径由本进程回收,且每条
    /// 失败路径都与 Open 配对 Close,不吞成功前的清理)。
    pub fn write_text(text: &str) -> Result<(), String> {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0); // 结尾 NUL
        unsafe {
            if !open_with_retry() {
                return Err("打开剪贴板失败(可能被其他程序长期占用)".into());
            }
            let h = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
            if h.is_null() {
                CloseClipboard();
                return Err("剪贴板内存分配失败".into());
            }
            let p = GlobalLock(h);
            if p.is_null() {
                GlobalFree(h);
                CloseClipboard();
                return Err("剪贴板内存锁定失败".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p.cast::<u16>(), wide.len());
            GlobalUnlock(h);
            EmptyClipboard();
            if SetClipboardData(CF_UNICODETEXT as u32, h).is_null() {
                GlobalFree(h);
                CloseClipboard();
                return Err("写入剪贴板失败".into());
            }
            CloseClipboard(); // 成功:h 已移交系统,只配对 Close
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 探活跳过决策(§17.3 根因修纯决策钉):在途命令为零才探活;任何
    /// 在途命令(浏览 35s 档在途时探活帧排在后面必被堵到 10s 预算先到,
    /// 误判 daemon 死亡 → 断连重连发 daemon://connected → 前端
    /// resetToDevices 把用户从浏览位弹回设备视图)都跳过本轮。
    #[test]
    fn heartbeat_probe_due_skips_while_commands_inflight() {
        assert!(heartbeat_probe_due(0), "空载必探活(真死检测面不变)");
        assert!(!heartbeat_probe_due(1), "任一在途命令即跳过本轮探活");
        assert!(!heartbeat_probe_due(8), "多命令并发在途同跳过");
    }

    /// data.kind 必须随错误串到达前端(确认梯 RECYCLE_UNAVAILABLE / 冲突
    /// 预扫 NOT_FOUND 类型化判定的线面契约);无 data 错误保持
    /// `code N: message` 人读形态(离线/超时/未连接面字节不变)。
    #[test]
    fn rpc_err_forwards_data_kind_and_keeps_plain_form() {
        let e = RpcError::with_data(
            1,
            "远端: RECYCLE_UNAVAILABLE 回收站不可用: 设施未就绪",
            json!({ "kind": "RECYCLE_UNAVAILABLE" }),
        );
        let v: Value = serde_json::from_str(&rpc_err(e)).expect("带 data 错误应为 JSON 文本");
        assert_eq!(v["code"], 1);
        assert_eq!(
            v["data"]["kind"], "RECYCLE_UNAVAILABLE",
            "data.kind 丢失则 UI 确认梯失效"
        );

        assert_eq!(
            rpc_err(RpcError::new(3, "对端离线: dev-1")),
            "code 3: 对端离线: dev-1"
        );
    }

    /// 事件→动作映射(纯函数;fix-wave Defect D):既有事件逐条钉死
    /// 窗口事件名(防映射字面量被手滑改动);`event.quit` 必须落在桥侧
    /// 退出动作(不走前端——优雅退出连前端卡死也要能关窗);未知/未来
    /// 事件一律忽略(不得误动作)。V3-1 起两枚新事件转发、
    /// `event.devices_changed` 显式忽略(daemon 收 Notice 自刷快照并广播
    /// 既有 `event.devices`,UI 沿用该面;见 event_action 注)。
    #[test]
    fn event_action_maps_known_events_and_quit() {
        let forwards = [
            ("event.online", "daemon://online"),
            ("event.devices", "daemon://devices"),
            ("event.send_log", "daemon://send_log"),
            ("event.login", "daemon://login"),
            ("event.transfer", "daemon://transfer"),
            ("event.notify", "daemon://notify"),
            ("event.update", "daemon://update"),
            ("event.approval", "daemon://approval"),
            ("event.device_evicted", "daemon://device_evicted"),
            ("event.data_changed", "daemon://data_changed"),
            ("event.clipboard_changed", "daemon://clipboard_changed"),
        ];
        for (method, window_event) in forwards {
            assert_eq!(
                event_action(method),
                EventAction::Forward(window_event),
                "{method} 的窗口事件映射被改动"
            );
        }
        assert_eq!(
            event_action("event.quit"),
            EventAction::QuitApp,
            "守护进程优雅退出必须是桥侧关窗动作"
        );
        assert_eq!(
            event_action("event.devices_changed"),
            EventAction::Ignore,
            "devices_changed 不经桥:daemon 自刷快照后广播 event.devices"
        );
        assert_eq!(event_action("event.unknown"), EventAction::Ignore);
        assert_eq!(event_action(""), EventAction::Ignore);
    }

    /// 更新进行中守卫(Task 12 / D11):标记在场 → 拒绝拉起 daemon(安装器
    /// 即将接管;桥保持既有离线重试,由 pump 的 Err 臂留痕)。
    #[test]
    fn spawn_guard_blocks_while_update_in_progress() {
        let dir = std::env::temp_dir().join(format!("mtdss-bridge-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!spawn_blocked(&dir), "无标记必须放行拉起");
        std::fs::write(mtdss_ipc::update_marker_path(&dir), "1.0.1").unwrap();
        assert!(spawn_blocked(&dir), "更新进行中必须拒绝拉起 daemon");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
