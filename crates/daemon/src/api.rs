//! RPC 方法分派:把 JSON-RPC 方法映射到守护进程状态操作。
//!
//! `hello`/`status`/`devices` 为查询(`devices` 为现拉:REST 5s 超时,失败
//! 回退缓存 stale=true,Task 7;M4a Task 5 加 1s 单飞备忘,并发 RPC 共享
//! 一次 REST 拉取);`login.*` 为写路径(REST 进出 + 状态
//! 翻转);`send`/`set_recv_dir` 为传输面(send 在 RPC 内长调用跑完整编排,
//! 并发第二传经发送互斥立即拒绝);`list`/`stat` 为远程浏览面、`delete`/
//! `move`/`copy` 为同机操作面(本机短路 core fs——fs 调用经 CtrlPool 内
//! spawn_blocking 落阻塞线程池,其余经 CtrlPool 打洞,M3b/M3c);`transfer.*`
//! 为作业化传输面(M3c Task 6/7/8:start[upload/download/local_copy/
//! remote_copy]/list/pause/resume/cancel/wait;v2-P2 Task 6 增 reinitiate
//! ——失败/中断任务翻新重发;v2-P2 Task 7 增 clear——按记录类型清残留,
//! 在线回执/离线失败保留;作业异步驱动,不经 send 互
//! 斥——并发合法,进度/状态经 `event.transfer` 广播);
//! `autostart.*` 为设置面(Task 9:Windows 落 HKCU Run 注册表;unix 桌面
//! V4-3 T4 起= XDG .desktop/LaunchAgent,见 autostart_unix;mobile 仅随
//! settings 持久化);`login.*` 的 V3-1 状态机面:verify 新形态
//! (status 判别:ok/approval/limit)、续接 op(submit_code/status/evict/
//! cancel)、扫码面(qr_begin/qr_status)、受信终端应答(approval.respond)
//! 与账号数据 KV 透传(kv.get/put;404 typed not_found)——jwt/refresh 恒
//! 不出 IPC,中间态续接凭据由 daemon 槽内跟踪(spec §4.2 全表);手机侧
//! 扫码授权透传(qr.claim/qr.approve,Ruling R8:daemon 持会话 Bearer 代打
//! 服务器 qr-claim/qr-approve——候选面拍平投影/裁决状态投影,令牌不出
//! IPC);`update.prefs.get/set` 读写更新器偏好(检查/
//! 安装开关,M4b Task 10;关检查连带关安装,矛盾组合 -32602);
//! `update.check/state/apply` 为更新核心面(M4b Task 11:强制检查/状态
//! 快照/下载至 ready;V4-3 T5 扩桌面三平台——Windows 安装臂 + unix
//! check-only,移动端全臂 UNSUPPORTED_PLATFORM);
//! `roots.set` 为授权根热注册(V3-4 §4.1:spec 集整单换入即时生效,空集
//! = 恢复直通;非法根服务端丢弃留痕不报错;隐藏根 visible=false 可授权而
//! 不可见——对端根列表只出 visible 条目);`preview_open`/`preview_close`
//! 为预览回环面(V4-1 T4):文件标识换短时回环句柄 + 127.0.0.1 口凭据
//! (仅本机 UI 消费;handle 引用计数/60s 空闲兜底回收,见 preview::handles);
//! `clipboard.*` 为超级剪切板面(V4-2 T7 起七臂,T8 评审裁定加 **get**
//! 臂;**R1 重裁定**动作拆分):list(双页投影/过滤/分页;**text 预览
//! 帽**——4 KiB 字节面字符边界切,截断附 `text_truncated:true`)/get
//! (条目全文 JSON——text 完整无帽,文件条目 files 全列 ≤64;UI 展开行
//! 经本臂取全文)/thumb(b64)/**copy**(仅写系统剪切板,零 store 变更
//! 零置顶零同步零事件)/**make_newest**(设为最新:翻 last_* max-wins、
//! 对端增量推与 event.clipboard_changed;**不写系统剪切板**——写入面
//! 拆给 copy 臂与 autosync 引擎)/delete(墓碑+广播)/capture_get|set
//! (自动捕获开关,**默认开**,开关沿命令缝通知 clipwin)/sync_get|set
//! (R1 新增:自动同步系统剪切板开关,默认关;autosync 引擎边沿触发、
//! 本地捕获豁免)/capture_now(V4-3 T9:手动导入——经活动层读当前系统板
//! 入板,Manual 降级模式的主呈现面)/system_files|system_set_text(V4-3
//! T11:UI 两桥命令 unix 正身的系统板读/写面——system_files 回扁平路径
//! 串数组〔Windows 桥既定契约〕,读不到恒空表不 Err;system_set_text 经
//! SetText 命令缝 best-effort 入队)/note_copy(V4-2 T10:in-Synshu Ctrl+C 显式记条 + 挂
//! 延迟渲染壳,origin_device=坐标设备)/transfer_claim|transfer_start|
//! transfer_window_ack(V4-2 R3 粘贴传输窗口面:窗口取条目清单/窗口驱动
//! 下载直落目标目录[既有 download 作业,任务卡可见]/传输窗口到点应答——
//! 泵臂渲染的有界等待面);
//! 未知方法回
//! -32601。错误码约定:-32602 参数缺失/
//! 非法;1 业务失败(验证码错误、服务器拒绝、传输失败报告、远端浏览/操作
//! 失败、跨设备拒绝、transfer.* 语义校验[策略超限/dir 非法/任务不存在或
//! 已终态]等),message 携带上下文;2 发送互斥占用(仅遗留 send);3 对端
//! 离线(list/stat/delete/move/copy,目录快照 online=false 或信令未就绪;
//! transfer.clear 的对端残留清理同此码位)。
//! 事件:send 的进度逐行广播 `event.send_log`;作业的状态翻转(即发)与
//! 节流进度(≥400ms)广播 `event.transfer`;登录/登出翻转成功后由 state
//! 层广播 `event.login {"logged_in":bool}`(登出幂等成功亦发,UI 据此全量
//! 刷新/回引导态)。

use mtdss_ipc::{Dispatcher, EventFrame, RpcError};
use serde_json::{json, Value};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::ctrl::{CtrlErr, CtrlPool};
use crate::hub::RESUME_PROBE_STALE;
use crate::jobs::check_policy_limits;
use crate::session::Session;
use crate::settings::Settings;
use crate::state::{DaemonState, DEVICES_MEMO_TTL, PendingLogin};

/// RPC 层对外报出的协议版本(hello.version)。
const RPC_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 未知方法的 JSON-RPC 标准错误码。
const ERR_METHOD_NOT_FOUND: i64 = -32601;
/// 参数缺失/非法的 JSON-RPC 标准错误码。
const ERR_INVALID_PARAMS: i64 = -32602;
/// 业务失败(服务器拒绝/本地落盘失败等)错误码。
const ERR_BUSINESS: i64 = 1;
/// 发送互斥占用(并发第二个 send)错误码。
const ERR_BUSY: i64 = 2;
/// 事件方法名:发送进度逐行推送(flow 的 out_report 每行一条)。
const EV_SEND_LOG: &str = "event.send_log";

/// r50 #1:kick 后等重连装回的小预算(dispatch 牺牲品请求面 +
/// `network.changed` best-effort 面)。> 新代际装回典型 ~1-2s + 目录快照
/// 拉取;真离线时至多烧一次(后续分派离线态不再进等)。
const NETWORK_HEAL_WAIT: Duration = Duration::from_secs(5);

/// 守护进程分派器:持共享状态的读写视图与控制通道连接池。
pub(crate) struct ApiDispatcher {
    state: Arc<DaemonState>,
    ctrl: Arc<CtrlPool>,
}

impl ApiDispatcher {
    pub(crate) fn new(state: Arc<DaemonState>, ctrl: Arc<CtrlPool>) -> Self {
        Self { state, ctrl }
    }
}

impl Dispatcher for ApiDispatcher {
    fn dispatch(
        &self,
        method: String,
        params: Value,
    ) -> Pin<Box<dyn Future<Output = Result<Value, RpcError>> + Send>> {
        // 回前台快探(spec §4):任何 IPC dispatch 时,若在线且最近入站帧
        // 陈旧(> RESUME_PROBE_STALE = 25s,> 信令 20s ping 周期),立即拆
        // 当前代际触发快速重连——挂起中的 WS 是半开连接,靠 keepalive 静默
        // 判定最坏 ~60s,不满足移动端「进前台后就建连」的体感。健康链路由
        // Pong(core 上抛,零线协议变更)每 ≤20s 喂陈旧时钟,25s 阈值只对
        // 真陈旧/半开链路生效。一行同步判定 + 拆代际,不 await 重连(run
        // 循环异步收口,kick 旗保退避回 1s 首跳),绝不阻塞分派;离线/新鲜
        // 时为纯读无操作。
        //
        // r50 #1:触发 kick 的那次分派不再当牺牲品——小预算(5s)等重连装
        // 回再路由(kick 后新代际 ~1-2s;真离线时至多烧一次预算,后续分派
        // 离线态(last_inbound=0 ⟹ stale=false)不再进等)。
        let heal_wait = if self.state.hub().stale(RESUME_PROBE_STALE) {
            self.state.hub().kick();
            true
        } else {
            false
        };
        let state = self.state.clone();
        let ctrl = self.ctrl.clone();
        Box::pin(async move {
            if heal_wait {
                wait_online_bounded(&state, NETWORK_HEAL_WAIT).await;
            }
            match method.as_str() {
                "hello" => Ok(hello(&state)),
                "status" => Ok(status(&state)),
                // r50 #1:宿主网络变化通知(iOS NWPathMonitor / 安卓
                // NetworkCallback 桥;桌面不接 = 零行为变化)
                "network.changed" => network_changed(&state).await,
                "devices" => devices(&state).await,
                "login.request_code" => login_request_code(&state, params).await,
                "login.verify" => login_verify(&state, params).await,
                "login.submit_code" => login_submit_code(&state, params).await,
                "login.status" => login_status(&state, params).await,
                "login.evict" => login_evict(&state, params).await,
                "login.cancel" => login_cancel(&state).await,
                "login.qr_begin" => login_qr_begin(&state, params).await,
                "login.qr_status" => login_qr_status(&state, params).await,
                "approval.respond" => approval_respond(&state, params).await,
                "qr.claim" => qr_claim_op(&state, params).await,
                "qr.approve" => qr_approve_op(&state, params).await,
                "kv.get" => kv_get(&state, params).await,
                "kv.put" => kv_put(&state, params).await,
                "roots.set" => roots_set(&state, params).await,
                "login.logout" => login_logout(&state).await,
                "send" => send(&state, params).await,
                "set_recv_dir" => set_recv_dir(&state, params).await,
                "transfer.start" => transfer_start(&state, params).await,
                "transfer.list" => Ok(transfer_list(&state)),
                "transfer.pause" => transfer_set_paused(&state, params, true).await,
                "transfer.resume" => transfer_set_paused(&state, params, false).await,
                "transfer.cancel" => transfer_cancel(&state, params).await,
                "transfer.wait" => transfer_wait(&state, params).await,
                "transfer.reinitiate" => transfer_reinitiate(&state, params).await,
                "transfer.clear" => transfer_clear(&state, params).await,
                "autostart.get" => Ok(autostart_get(&state)),
                "autostart.set" => autostart_set(&state, params).await,
                "settings.get" => Ok(settings_get(&state)),
                "settings.set" => settings_set(&state, params).await,
                "update.prefs.get" => Ok(update_prefs_get(&state)),
                "update.prefs.set" => update_prefs_set(&state, params),
                "update.check" => update_check(&state).await,
                "update.state" => update_state(&state),
                "update.apply" => update_apply(&state, params).await,
                "list" => ctrl_list(&state, &ctrl, params).await,
                "stat" => ctrl_stat(&state, &ctrl, params).await,
                "delete" => ctrl_delete(&state, &ctrl, params).await,
                "move" => ctrl_move(&state, &ctrl, params).await,
                "copy" => ctrl_copy(&state, &ctrl, params).await,
                "preview_open" => preview_open(&state, params).await,
                "preview_close" => preview_close(&state, params).await,
                "clipboard.list" => clipboard_list(&state, params).await,
                "clipboard.get" => clipboard_get(&state, params).await,
                "clipboard.thumb" => clipboard_thumb(&state, params).await,
                "clipboard.copy" => clipboard_copy(&state, params).await,
                "clipboard.make_newest" => clipboard_make_newest(&state, params).await,
                "clipboard.delete" => clipboard_delete(&state, params).await,
                "clipboard.capture_get" => Ok(clipboard_capture_get(&state)),
                "clipboard.capture_set" => clipboard_capture_set(&state, params).await,
                "clipboard.capture_now" => clipboard_capture_now(&state).await,
                "clipboard.system_files" => clipboard_system_files(&state).await,
                "clipboard.system_set_text" => clipboard_system_set_text(&state, params).await,
                "clipboard.capture_text" => clipboard_capture_text(&state, params).await,
                "clipboard.sync_get" => Ok(clipboard_sync_get(&state)),
                "clipboard.sync_set" => clipboard_sync_set(&state, params).await,
                "clipboard.note_copy" => clipboard_note_copy(&state, params).await,
                "clipboard.arm_shell" => clipboard_arm_shell(&state, params).await,
                "clipboard.transfer_claim" => clipboard_transfer_claim(&state, params).await,
                "clipboard.transfer_start" => clipboard_transfer_start(&state, params).await,
                "clipboard.transfer_window_ack" => Ok(clipboard_transfer_window_ack(&state, params)),
                "clipboard.paste_complete" => clipboard_paste_complete(&state, params).await,
                other => Err(RpcError {
                    code: ERR_METHOD_NOT_FOUND,
                    message: format!("method not found: {other}"),
                    data: None,
                }),
            }
        })
    }
}

/// 设备字段:未登录为 null;session.json 无设备名字段,name 置 null
/// (名字权威在服务器目录,Task 6 在线循环经 devices 查询时再补)。
fn device_value(session: Option<&Session>) -> Value {
    match session {
        None => Value::Null,
        Some(s) => json!({ "device_id": s.device_id, "name": Value::Null }),
    }
}

/// `hello`:握手/探活,报协议版本与登录态。
fn hello(state: &DaemonState) -> Value {
    let session = state.session();
    json!({
        "version": RPC_VERSION,
        "logged_in": state.logged_in(),
        "device": device_value(session.as_ref()),
    })
}

/// r50 #1:有界等信令在线(kick 后重连装回;已在线即零等,真离线烧至
/// 预算即返)。轮询面(state.online 由 mark_online/mark_offline 维护,
/// 100ms 步进)——刻意不引 watch:等在线只是自愈体感的 best-effort 面,
/// 不值得为它给 hub 加一代际通知原语。
async fn wait_online_bounded(state: &Arc<DaemonState>, budget: Duration) {
    let deadline = std::time::Instant::now() + budget;
    while !state.online() {
        if std::time::Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// `network.changed` → `{"ok": true}`(r50 #1:宿主 OS 网络变化通知——
/// iOS NWPathMonitor / 安卓 NetworkCallback 桥;桌面不接 = 零行为变化)。
/// 自愈三连:①hub kick(退避回 1s 首跳,新代际 ~1-2s 装回 + 重拉目录);
/// ②ctrl 池全量驱逐(显式 close = 在飞发送即败,预览块重试/ctrl 重打
/// 接管,静默死连不再烧 pool-hit 预算——切网后「打开什么都秒失败」根);
/// ③小预算 best-effort 等在线再返。纯通知面:无参、幂等、离线态安全
/// (kick 无代际时为无害空操作)。
async fn network_changed(state: &Arc<DaemonState>) -> Result<Value, RpcError> {
    tracing::info!("宿主网络变化通知:kick 信令重连 + ctrl 池全量驱逐");
    state.hub().kick();
    state.ctrl().evict_all();
    wait_online_bounded(state, NETWORK_HEAL_WAIT).await;
    Ok(json!({ "ok": true }))
}

/// `status` 的 recv_dir 投影(v2-P3 T6 平台参数化):android = 收件箱
/// 哨兵(收件目的地固定,UI 呈现「收件箱」);桌面 = 实际接收目录字符串。
/// 参数化本体使契约 golden 能在桌面 host 上钉**双变体**(status 与
/// status.resp.android 的 recv_dir 值同源于此);生产调用点传入编译期
/// 常量 `cfg!`(桌面构建零分支、零行为面变化)。
fn recv_dir_display(android: bool, actual: &std::path::Path) -> String {
    if android {
        mtdss_core::transport::intake::INBOX_SENTINEL.to_string()
    } else {
        actual.to_string_lossy().into_owned()
    }
}

/// `status`:运行态快照。online 取自身连接态(在线循环维护,Task 6 接线)。
fn status(state: &DaemonState) -> Value {
    let session = state.session();
    json!({
        "logged_in": session.is_some(),
        "online": state.online(),
        "server": session.as_ref().map(|s| s.server.clone()),
        "device": device_value(session.as_ref()),
        "recv_dir": recv_dir_display(cfg!(target_os = "android"), &state.recv_dir()),
    })
}

/// `devices`:现拉(Task 7)——REST 目录为权威,5s 超时内命中即更新缓存并
/// 返回 stale=false(顺带刷新枢纽公钥缓存,与在线循环同一投影口径);现拉
/// 失败/超时回退缓存快照 stale=true。未登录无缓存语义,返回空列表
/// stale=false(没有「陈旧」可言)。每台恰含 device_id/name/platform/
/// online,本机条目 online 恒取本地连接态(不取服务器 presence)。
/// M4a Task 5 单飞:并发 RPC 在 memo 锁上排队,队首持锁现拉并落 memo,
/// 后来者醒来见新鲜 memo(age < DEVICES_MEMO_TTL)即复用——一次 REST 拉
/// 取服务整屏并发;失败/超时不落 memo(无负缓存),各调用沿原路径回退。
async fn devices(state: &Arc<DaemonState>) -> Result<Value, RpcError> {
    const FRESH_TIMEOUT: Duration = Duration::from_secs(5);
    let Some(session) = state.session() else {
        return Ok(json!({ "devices": [], "stale": false }));
    };
    // 单飞入口:持 memo 锁完成「查 memo → 过窗则现拉 → 落 memo」。tokio
    // Mutex 因持锁跨 await 而选;现拉撞外层 5s 超时取消本 future 时 guard
    // 随之释放(tokio Mutex 取消安全),排队者获锁重试,无死锁、无半截 memo。
    let memo_arc = state.devices_memo();
    let mut memo = memo_arc.lock().await;
    // 新鲜 memo 直接复用:以当下在线态重投影快照(本机条目 online 取本地
    // 连接态);公钥缓存不必重建——填 memo 的那次现拉已 load_pks,窗口内
    // 目录数据同一份。
    if let Some(raw) = memo
        .as_ref()
        .filter(|m| m.0.elapsed() < DEVICES_MEMO_TTL)
        .map(|(_, raw)| raw.clone())
    {
        drop(memo);
        let snap =
            crate::hub::build_snapshot(&raw, state.self_device_id().as_deref(), state.online());
        return Ok(json!({ "devices": snap, "stale": false }));
    }
    // 401 自愈就地轮换(长连跨 24h 令牌过期):轮换写回与 WS 面同一收口
    // (state.update_session);自愈多一趟 refresh 往返,外层 5s 超时口径不变
    // (超时即回退缓存快照,轮换若已落盘也不白做)。
    match tokio::time::timeout(
        FRESH_TIMEOUT,
        crate::account::fetch_devices_with_refresh(&session, |rotated| {
            state.update_session(rotated.clone())
        }),
    )
    .await
    {
        Ok(Ok(raw)) => {
            *memo = Some((std::time::Instant::now(), raw.clone()));
            drop(memo);
            let snap = crate::hub::build_snapshot(
                &raw,
                state.self_device_id().as_deref(),
                state.online(),
            );
            state.set_devices(snap.clone());
            state.hub().load_pks(&raw);
            Ok(json!({ "devices": snap, "stale": false }))
        }
        Ok(Err(e)) => {
            tracing::warn!(error = format!("{e:#}"), "devices 现拉失败,回退缓存快照");
            Ok(json!({
                "devices": state.devices().unwrap_or_default(),
                "stale": true,
            }))
        }
        Err(_) => {
            tracing::warn!("devices 现拉超时({FRESH_TIMEOUT:?}),回退缓存快照");
            Ok(json!({
                "devices": state.devices().unwrap_or_default(),
                "stale": true,
            }))
        }
    }
}

// ---------- login.*(V3-1 登录状态机:直入/审批/踢选/扫码四路同一收口) ----------

/// 从 params 取字符串字段;缺失或类型错即 -32602。值为字符串即可(允许
/// 空串):list/stat 的 `path` 以空串表示根卷,复用本 helper,不另设变体。
fn need_str(params: &Value, key: &str) -> Result<String, RpcError> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or_else(|| RpcError {
            code: ERR_INVALID_PARAMS,
            message: format!("缺少或非法参数: {key}"),
            data: None,
        })
}

/// 可选字符串路径参数(自签 CA 证书路径)。
fn opt_path(params: &Value, key: &str) -> Option<PathBuf> {
    params.get(key).and_then(|v| v.as_str()).map(PathBuf::from)
}

/// LoginStep → IPC 投影(status 判别面,spec §4.2 全表)。jwt/refresh 恒
/// 不出 IPC(凭据只进会话落盘);`name` 为 ok 形态的终端名(verify 用请求
/// 参数,续接 op 用槽内候选名;缺席为 null);limit 的 devices 即服务器
/// 清单(踢选屏数据源,键序随 serde 字母序)。
fn step_json(step: &crate::account::LoginStep, name: Option<&str>) -> Value {
    use crate::account::LoginStep as S;
    match step {
        S::Ok(ok) => json!({
            "status": "ok",
            "device_id": ok.device_id,
            "name": name,
        }),
        S::Pending { expires_at } => json!({
            "status": "pending",
            "expires_at": expires_at,
        }),
        S::Approval { session_id, expires_at } => json!({
            "status": "approval",
            "session_id": session_id,
            "expires_at": expires_at,
        }),
        S::Limit { enroll_token, devices } => json!({
            "status": "limit",
            "enroll_token": enroll_token,
            "devices": devices,
        }),
        S::Denied => json!({ "status": "denied" }),
        S::Expired => json!({ "status": "expired" }),
    }
}

/// 裁定收口:ok → 会话落盘翻转(续接槽清空)+ ok 投影;其余形态原样投影
/// (approval/limit 的续接凭据已由调用方记入待登录槽)。登录互斥锁由调用
/// 方持(与 verify/logout 同锁,登录态的磁盘与内存翻转原子)。
async fn settle_login(
    state: &DaemonState,
    pending: PendingLogin,
    step: crate::account::LoginStep,
    name: Option<String>,
) -> Result<Value, RpcError> {
    use crate::account::LoginStep as S;
    match step {
        S::Ok(ok) => {
            let device_id = ok.device_id.clone();
            let session = Session {
                server: pending.server,
                jwt: ok.jwt,
                refresh: ok.refresh,
                device_id: device_id.clone(),
                ca: pending.ca,
            };
            state.login(session).map_err(|e| RpcError {
                code: ERR_BUSINESS,
                message: format!("写入会话失败: {e:#}"),
                data: None,
            })?;
            // 收口成功即清槽:登录面结束,残留的中间态凭据不得复用
            // (服务器侧单次凭据亦已消费)。
            state.take_pending();
            let name = name.or(pending.name);
            // ok 投影在此内联(凭据束已被会话消费,只剩 device_id/name 面)
            Ok(json!({
                "status": "ok",
                "device_id": device_id,
                "name": name,
            }))
        }
        step => Ok(step_json(&step, None)),
    }
}

/// `login.request_code {server, email, ca?}` → `{"code":String}` 或 `{}`。
/// dev 回显门开时响应带验证码(本地/e2e 自动预填),产线真实投递响应为
/// `{}`(码走邮件,客户端手输;spec §3.6「有则填」)。server/email/ca 存
/// 入 state 作 pending,verify 阶段按 email 取回。
async fn login_request_code(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let server = need_str(&params, "server")?;
    let email = need_str(&params, "email")?;
    let ca = opt_path(&params, "ca");
    let code = crate::account::request_code(&server, &email, ca.as_deref())
        .await
        .map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("请求验证码失败: {e:#}"),
            data: None,
        })?;
    state.set_pending_login(PendingLogin {
        server,
        email: Some(email),
        ca,
        ..PendingLogin::default()
    });
    Ok(match code {
        Some(c) => json!({ "code": c }),
        None => json!({}),
    })
}

/// `login.verify {email, code, name?}` → status 判别形态:`{"status":"ok",
/// device_id,name}`(直入,会话落盘)/ `{"status":"approval",session_id,
/// expires_at}`(审批挂起,受信终端弹窗或输码)/ `{"status":"limit",
/// enroll_token,devices}`(配额超额,踢选屏)。name 缺省用本机主机名;
/// 身份种子不存在则生成落盘(0600)。旧服务器容错:响应缺 `status` 字段
/// 按 ok 解析(account::parse_login_step)。
///
/// 登录全程持登录互斥锁(身份生成 → REST → 会话落盘翻转原子化);中间态
/// (approval/limit)把续接凭据记回待登录槽——后续 submit_code/status/
/// evict 凭凭据查槽,server/CA 不必重传。
async fn login_verify(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let email = need_str(&params, "email")?;
    let code = need_str(&params, "code")?;
    let name = match params.get("name").and_then(|v| v.as_str()) {
        Some(n) => n.to_string(),
        None => gethostname::gethostname().to_string_lossy().into_owned(),
    };
    let pending = state.pending_login_for(&email).ok_or_else(|| RpcError {
        code: ERR_INVALID_PARAMS,
        message: format!("没有 {email} 的待登录记录,请先调用 login.request_code"),
        data: None,
    })?;

    let _guard = state.lock_login().await;
    let id = crate::account::load_identity(&state.home()).map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("加载本机身份失败: {e:#}"),
        data: None,
    })?;
    let pubkey_hex = hex::encode(id.public_key().as_bytes());

    let step = crate::account::verify(
        &pending.server,
        &email,
        &code,
        &pubkey_hex,
        &name,
        pending.ca.as_deref(),
    )
    .await
    .map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("验证失败: {e:#}"),
        data: None,
    })?;

    // 中间态记槽:审批会话号/踢选凭据 + 候选名(续接 op 的 ok 投影回显)。
    // 槽已被别的登录流覆盖(update_pending_for 返回 false)时仍照常投影
    // ——本 verify 的会话在服务器侧依然有效,客户端可直接轮询(槽重登记后
    // submit_code 才需重验)。
    match &step {
        crate::account::LoginStep::Approval { session_id, expires_at } => {
            state.update_pending_for(&email, |p| {
                p.session_id = Some(session_id.clone());
                p.name = Some(name.clone());
                p.expires_at = Some(*expires_at);
            });
        }
        crate::account::LoginStep::Limit { enroll_token, .. } => {
            state.update_pending_for(&email, |p| {
                p.enroll_token = Some(enroll_token.clone());
                p.name = Some(name.clone());
            });
        }
        _ => {}
    }

    match step {
        // 直入:即落盘翻转(take 沿旧序在落盘成功之后——失败时槽保留,
        // 客户端重试 verify 不至死路)
        step @ crate::account::LoginStep::Ok(_) => {
            settle_login(state, pending, step, Some(name)).await
        }
        step => Ok(step_json(&step, None)),
    }
}

/// `login.submit_code {session_id, code}` → 同 verify 新形态。新终端直接输
/// 受信终端弹窗上的审批码 settle:approve-code 成功(或 409 已被并发他路
/// 裁决)后即时轮询 login-status 单次领票收口——领到 ok 即登录;码错/会话
/// 未知等业务失败 code 1(带 HTTP 上下文)。
async fn login_submit_code(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let session_id = need_str(&params, "session_id")?;
    let code = need_str(&params, "code")?;
    let pending =
        state.pending_by_session(&session_id).ok_or_else(|| RpcError {
            code: ERR_INVALID_PARAMS,
            message: "没有该审批会话的待登录记录,请先调用 login.verify".into(),
            data: None,
        })?;
    let _guard = state.lock_login().await;
    match crate::account::approve_code(&pending.server, &session_id, &code, pending.ca.as_deref())
        .await
    {
        Ok(crate::account::ApproveOutcome::Approved)
        | Ok(crate::account::ApproveOutcome::AlreadySettled) => {
            // settle 后即时领票:approved 单次,并发他路先领时本侧按
            // Expired/Denied 形态呈现(轮询面无错误通道)
            let step = crate::account::login_status(&pending.server, &session_id, pending.ca.as_deref())
                .await
                .map_err(|e| RpcError {
                    code: ERR_BUSINESS,
                    message: format!("审批码已受理但领票失败: {e:#}"),
                    data: None,
                })?;
            settle_login(state, pending, step, None).await
        }
        Err(e) => Err(RpcError {
            code: ERR_BUSINESS,
            message: format!("提交审批码失败: {e:#}"),
            data: None,
        }),
    }
}

/// `login.status {session_id}` → 同 verify 新形态。审批轮询收口(服务端
/// push 不进 V3-1):approval=继续等、ok=领票登录、denied/expired=终态文案、
/// limit=转踢选屏。轮询终态是正常投影,不是 RPC 错误。
async fn login_status(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let session_id = need_str(&params, "session_id")?;
    let pending = state.pending_by_session(&session_id).ok_or_else(|| RpcError {
        code: ERR_INVALID_PARAMS,
        message: "没有该审批会话的待登录记录,请先调用 login.verify".into(),
        data: None,
    })?;
    let _guard = state.lock_login().await;
    let step = crate::account::login_status(&pending.server, &session_id, pending.ca.as_deref())
        .await
        .map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("查询审批状态失败: {e:#}"),
            data: None,
        })?;
    // limit 中间态同样记槽(审批通过但配额超额的转场),踢选凭据可续接
    if let crate::account::LoginStep::Limit { enroll_token, .. } = &step {
        state.update_pending_session(&session_id, |p| {
            p.enroll_token = Some(enroll_token.clone());
        });
    }
    settle_login(state, pending, step, None).await
}

/// `login.evict {enroll_token, device_id}` → 同 verify ok 形态。踢选屏动作:
/// 消费单次 enroll_token 删除所选设备并即时腾位,本机 enroll 收口登录。
async fn login_evict(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let enroll_token = need_str(&params, "enroll_token")?;
    let device_id = need_str(&params, "device_id")?;
    let pending = state.pending_by_enroll(&enroll_token).ok_or_else(|| RpcError {
        code: ERR_INVALID_PARAMS,
        message: "没有该踢选凭据的待登录记录,请先调用 login.verify".into(),
        data: None,
    })?;
    let _guard = state.lock_login().await;
    let step = crate::account::evict(
        &pending.server,
        &enroll_token,
        &device_id,
        pending.ca.as_deref(),
    )
    .await
    .map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("踢选失败: {e:#}"),
        data: None,
    })?;
    settle_login(state, pending, step, None).await
}

/// `login.cancel {}` → `{}`。作废本地待登录续接槽(审批/踢选/扫码中间态
/// 一并清);服务端会话无取消端点,靠自身 TTL 收口(审批 300s/踢选凭据
/// 600s/扫码 120s),到期后原凭据全部失效。
async fn login_cancel(state: &DaemonState) -> Result<Value, RpcError> {
    state.take_pending();
    Ok(json!({}))
}

/// `login.qr_begin {server, ca?, name?}` → `{"qr_url",token,expires_at}`。
/// PC 扫码登录发起:铸 128bit 单次 token(120s),二维码内容由 daemon 拼
/// `https://www.mtdss.top/qr?t=<token>`(spec §3.2,服务端不参与)。身份
/// 种子不存在则生成落盘(0600);server/ca/name 存入待登录槽,qr_status
/// 凭 token 查槽。
async fn login_qr_begin(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let server = need_str(&params, "server")?;
    let ca = opt_path(&params, "ca");
    let name = match params.get("name").and_then(|v| v.as_str()) {
        Some(n) => n.to_string(),
        None => gethostname::gethostname().to_string_lossy().into_owned(),
    };
    let _guard = state.lock_login().await;
    let id = crate::account::load_identity(&state.home()).map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("加载本机身份失败: {e:#}"),
        data: None,
    })?;
    let pubkey_hex = hex::encode(id.public_key().as_bytes());
    let b = crate::account::qr_begin(&server, &pubkey_hex, &name, ca.as_deref())
        .await
        .map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("发起扫码登录失败: {e:#}"),
            data: None,
        })?;
    let token = b.qr_token.clone();
    state.set_pending_login(PendingLogin {
        server,
        ca,
        email: None,
        name: Some(name),
        session_id: None,
        enroll_token: None,
        qr_token: Some(token.clone()),
        expires_at: Some(b.expires_at),
    });
    Ok(json!({
        "qr_url": crate::account::qr_url(&token),
        "token": token,
        "expires_at": b.expires_at,
    }))
}

/// `login.qr_status {token}` → 同 verify 新形态(pending/ok/denied/expired/
/// limit)。PC 轮询收口:ok 单次领票即登录;pending 是正常投影(继续轮询),
/// 不是 RPC 错误。
async fn login_qr_status(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let token = need_str(&params, "token")?;
    let pending = state.pending_by_qr(&token).ok_or_else(|| RpcError {
        code: ERR_INVALID_PARAMS,
        message: "没有该扫码会话的待登录记录,请先调用 login.qr_begin".into(),
        data: None,
    })?;
    let _guard = state.lock_login().await;
    let step = crate::account::qr_status(&pending.server, &token, pending.ca.as_deref())
        .await
        .map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("查询扫码状态失败: {e:#}"),
            data: None,
        })?;
    settle_login(state, pending, step, None).await
}

/// `approval.respond {session_id, allow}` → `{}`。受信终端弹窗应答(Bearer
/// 面须为该账号在线受信设备):allow=false 一票否决。
async fn approval_respond(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let session_id = need_str(&params, "session_id")?;
    let allow = need_bool(&params, "allow")?;
    let session = state.session().ok_or_else(|| RpcError {
        code: ERR_BUSINESS,
        message: "未登录,无法应答审批请求".into(),
        data: None,
    })?;
    crate::account::approval_respond(
        &session.server,
        &session.jwt,
        &session_id,
        allow,
        session.ca.as_deref(),
    )
    .await
    .map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("应答审批失败: {e:#}"),
        data: None,
    })?;
    Ok(json!({}))
}

// ---------- 扫码授权透传(手机侧;Ruling R8) ----------

/// `qr.claim {token}` → `{candidate_name, candidate_platform, expires_at}`。
/// 手机扫后认领(daemon 持本机会话 Bearer 代打服务器 qr-claim,候选对象
/// 拍平投影):成功返回确认弹层面;二维码已死(404,不存在/已过期——服务
/// 端惰性落库同 404)→ typed `not_found`;他端已认领或已 settle(409)→
/// typed `contested`;未登录 code 1。同认领者重扫幂等(回同候选面)。
async fn qr_claim_op(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let token = need_str(&params, "token")?;
    let session = state.session().ok_or_else(|| RpcError {
        code: ERR_BUSINESS,
        message: "未登录,无法授权扫码登录".into(),
        data: None,
    })?;
    match crate::account::qr_claim(&session, &token).await {
        Ok(crate::account::QrClaimOutcome::Claimed(c)) => Ok(json!({
            "candidate_name": c.name,
            "candidate_platform": c.platform,
            "expires_at": c.expires_at,
        })),
        Ok(crate::account::QrClaimOutcome::Gone) => Err(RpcError::with_data(
            ERR_BUSINESS,
            "二维码已失效,请重新扫码".to_string(),
            json!({ "kind": "not_found" }),
        )),
        Ok(crate::account::QrClaimOutcome::Contested) => Err(RpcError::with_data(
            ERR_BUSINESS,
            "该二维码已被其他设备认领".to_string(),
            json!({ "kind": "contested" }),
        )),
        Err(e) => Err(RpcError {
            code: ERR_BUSINESS,
            message: format!("扫码认领失败: {e:#}"),
            data: None,
        }),
    }
}

/// `qr.approve {token, allow}` → `{status}`。认领者裁决(daemon 代打服务器
/// qr-approve)的状态投影:受理(200)→ `ok`(allow=true;票由 PC 轮询单次
/// 领取收口——配额超额时 PC 面落 limit 走踢选,手机侧不轮询、绝不染指单
/// 次票)/ `denied`(allow=false,一票否决终态);已 settle 或过期(409,
/// 单次裁决重放/迟到)→ `expired`(正常投影非 RPC 错,结果行文案面);
/// 非认领者(403,他端先认领)→ typed `forbidden`。`limit` 在契约全集内
/// (UI 文案映射为防御面),本 op 当前不投影。
async fn qr_approve_op(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let token = need_str(&params, "token")?;
    let allow = need_bool(&params, "allow")?;
    let session = state.session().ok_or_else(|| RpcError {
        code: ERR_BUSINESS,
        message: "未登录,无法授权扫码登录".into(),
        data: None,
    })?;
    match crate::account::qr_approve(&session, &token, allow).await {
        Ok(crate::account::QrApproveOutcome::Accepted) => Ok(json!({
            "status": if allow { "ok" } else { "denied" },
        })),
        Ok(crate::account::QrApproveOutcome::Dead) => Ok(json!({ "status": "expired" })),
        Ok(crate::account::QrApproveOutcome::Forbidden) => Err(RpcError::with_data(
            ERR_BUSINESS,
            "该二维码已由其他设备认领".to_string(),
            json!({ "kind": "forbidden" }),
        )),
        Err(e) => Err(RpcError {
            code: ERR_BUSINESS,
            message: format!("扫码裁决失败: {e:#}"),
            data: None,
        }),
    }
}

// ---------- 账号数据 KV 透传(spec §3.8;V3-3 消费值语义) ----------

/// `kv.get {key}` → `{"value":String}`。404 = 合法未命(无此键)→
/// typed 错误 `data.kind = "not_found"`(操作端类型化判定,同 fs 稳定码
/// 房风);其余失败 code 1。
async fn kv_get(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let key = need_str(&params, "key")?;
    let session = state.session().ok_or_else(|| RpcError {
        code: ERR_BUSINESS,
        message: "未登录,账号数据不可用".into(),
        data: None,
    })?;
    match crate::account::kv_get(&session, &key).await {
        Ok(Some(value)) => Ok(json!({ "value": value })),
        Ok(None) => Err(RpcError::with_data(
            ERR_BUSINESS,
            format!("无此键: {key}"),
            json!({ "kind": "not_found" }),
        )),
        Err(e) => Err(RpcError {
            code: ERR_BUSINESS,
            message: format!("读取账号数据失败: {e:#}"),
            data: None,
        }),
    }
}

/// `kv.put {key, value}` → `{"ok":true}`。UPSERT 本账号 KV(value ≤256KiB
/// 由服务端校验);成功后同账号其他在线端收 data_changed 通告(服务端推)。
async fn kv_put(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let key = need_str(&params, "key")?;
    let value = need_str(&params, "value")?;
    let session = state.session().ok_or_else(|| RpcError {
        code: ERR_BUSINESS,
        message: "未登录,账号数据不可用".into(),
        data: None,
    })?;
    crate::account::kv_put(&session, &key, &value)
        .await
        .map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("写入账号数据失败: {e:#}"),
            data: None,
        })?;
    Ok(json!({ "ok": true }))
}

// ---------- 授权根热注册(V3-4 §4.1;Windows §5-2 共用) ----------

/// `roots.set {roots:[{name,path,source,visible}]} → {"ok":true}`(V3-4
/// §4.1):整单替换授权根集并即时生效(热注册,免「重启生效」窗);空数
/// 组 = 恢复直通(全局约束:不调用 roots.set 或空集 = 守卫直通,桌面行
/// 为零回归)。`source`:"fs"(真实本机路径,check 按平台绝对形态关 +
/// 词法前缀)| "bridge"(App 应答式合成 vpath,check 纯词法前缀;应答桥
/// 本体在 §4.1 桥面接线)。`visible:false` = 隐藏根:守卫照常放行,对端
/// 根列表不出现(暂存区可授权不可见语义)。非法根**不报错**——服务端
/// 丢弃留痕 fail-closed(沿 `RootGuard::new` 语义,部分成功由留痕日志呈
/// 现;参数形态错才 -32602);**非空集全部非法被丢 = 守卫零根启用(对端
/// 全面拒绝,不回直通)**。
async fn roots_set(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let specs = need_root_specs(&params)?;
    state.set_roots(specs);
    Ok(json!({ "ok": true }))
}

/// roots 数组解析(need_bridge_items 同款手法):`[{name,path,source,
/// visible}]` → Vec<RootSpec>;壳缺/非数组、条目缺键/类型错/source 取值
/// 非法一律 -32602(带上标)。空数组合法(= 直通)。
fn need_root_specs(params: &Value) -> Result<Vec<crate::roots::RootSpec>, RpcError> {
    let arr = params
        .get("roots")
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError {
            code: ERR_INVALID_PARAMS,
            message: "缺少或非法参数: roots 须为数组".into(),
            data: None,
        })?;
    let bad = |i: usize, what: &str| RpcError {
        code: ERR_INVALID_PARAMS,
        message: format!("缺少或非法参数: roots[{i}] 的 {what} 缺失或类型不符"),
        data: None,
    };
    let mut specs = Vec::with_capacity(arr.len());
    for (i, v) in arr.iter().enumerate() {
        let name = v
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| bad(i, "name"))?
            .to_owned();
        let path = v
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| bad(i, "path"))?
            .to_owned();
        let source = match v.get("source").and_then(Value::as_str) {
            Some("fs") => crate::roots::RootSource::Fs,
            Some("bridge") => crate::roots::RootSource::Bridge,
            _ => return Err(bad(i, "source(fs|bridge)")),
        };
        let visible = v
            .get("visible")
            .and_then(Value::as_bool)
            .ok_or_else(|| bad(i, "visible"))?;
        specs.push(crate::roots::RootSpec {
            name,
            path,
            source,
            visible,
        });
    }
    Ok(specs)
}

// ---------- 预览回环面(V4-1 T4) ----------

/// `preview_open {device_id?, path, mtime?, size?}` → `{handle, port,
/// token}`(T1 裁定名):把文件标识换**短时回环句柄**——handle 引用计数
/// (同键再开同句柄),port/token 为 daemon 惰性起的 127.0.0.1 回环口凭
/// 据(仅本机进程可达,UI/webview 由此面 GET raw/thumb,spec §2)。路径
/// **不过授权根守卫**(守卫收口对端 ctrl 面;本机 IPC 是用户自己的 UI
/// 面,「本机文件预览走同一面板」spec §1)。远端 handle(device ≠
/// self)= ctrl 按需读源(T3 发起端),须携 size(浏览条目快照;无尺寸
/// 无从做 Range 数学)。
///
/// Ctrl 错误帧 → RPC 业务错(本机臂桥路由的消费面,fix round 1):
/// 路由错误无独立 RPC 码位统一业务错,message 本就面向用户直透。
fn route_err_rpc(frame: mtdss_proto::ctrl::CtrlResponse) -> RpcError {
    let message = match frame.body {
        Some(mtdss_proto::ctrl::ctrl_response::Body::Error(e)) => e.message,
        _ => "桥源路由失败".into(),
    };
    RpcError {
        code: ERR_BUSINESS,
        message,
        data: None,
    }
}

async fn preview_open(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let path = need_str(&params, "path")?;
    if path.is_empty() {
        return Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: "缺少或非法参数: path 不能为空".into(),
            data: None,
        });
    }
    let device_req = params.get("device_id").and_then(Value::as_str);
    if device_req.is_some_and(str::is_empty) {
        return Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: "缺少或非法参数: device_id 不能为空".into(),
            data: None,
        });
    }
    let mtime = params.get("mtime").and_then(Value::as_i64);
    let size = params.get("size").and_then(Value::as_u64);
    // 设备臂:缺省/self = 本机源;远端 = ctrl 按需读源(须携 size)。未
    // 登录本机预览退 "local"(注册表键面,不涉网络)。
    let self_id = state.self_device_id();
    let is_local = match device_req {
        None => true,
        Some(d) => self_id.as_deref() == Some(d),
    };
    let device = device_req
        .map(str::to_owned)
        .or_else(|| self_id.clone())
        .unwrap_or_else(|| "local".into());
    let source: Arc<dyn crate::preview::source::FileSource> = if is_local {
        // 桥面路由先行(V4-1 T22 fix round 1 Important #2;与 ctrl 读三面
        // read_range/rendition/thumb 同款单快照路由):服务桥 vpath →
        // route_bridge(seek fd 直读先行 → 既有导出件回退);照片 vpath →
        // route_photo(seek 先行 → 照片导出回退);其余 = 本机路径 std::fs
        // 主路径。此前直落 open_source——桥/照片 vpath 对 std::fs 恒「源
        // 打开失败」,手机**本机**浏览(收件箱/照片图库)缩略图/预览全缺;
        // 路由对齐后 own-device 面双平台点亮(数据仍由 App 既有 0x0D/
        // 0x09/0x07 桥轨承载,引擎侧零新协议)。
        let opened = match state.guard().bridge_route(&path) {
            Some(hit) => crate::preview::route_bridge(state, &path, &hit).await,
            None if crate::photo::photo_vpath(&path).is_some() => {
                crate::preview::route_photo(state, &path).await
            }
            None => crate::preview::source::open_source(
                &device,
                &path,
                mtime.unwrap_or(0),
                size.unwrap_or(0),
            )
            .map(|s| s as Arc<dyn crate::preview::source::FileSource>)
            .map_err(|e| crate::ctrl::err_response("source_offline", format!("源打开失败: {e}"))),
        };
        match opened {
            Ok(s) => s,
            Err(frame) => return Err(route_err_rpc(frame)),
        }
    } else {
        if size.is_none() {
            return Err(RpcError {
                code: ERR_BUSINESS,
                message: "远端预览须携 size(浏览条目快照)".into(),
                data: None,
            });
        }
        Arc::new(crate::preview::source::RemoteFileSource::new(
            state,
            &device,
            &path,
            mtime.unwrap_or(0),
            size.unwrap_or(0),
        ))
    };
    let gate = state.preview_gate();
    let server = gate.server().await.map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("预览回环口启动失败: {e}"),
        data: None,
    })?;
    // r55 #3 懒健康检查:每次 preview_open 自连当前口(本机 TCP,零成本)
    // ——连不上(挂起/恢复期的「挂而不死」或任何死亡形态)= 快路强制
    // 重绑,同一次调用内返回新口(用户无感知)。
    server.ensure_healthy().await;
    let handle = gate
        .registry()
        .open(&device, &path, mtime, size, source)
        .map_err(|e| match e {
            crate::preview::handles::OpenError::Stale(msg) => RpcError {
                code: ERR_BUSINESS,
                message: msg,
                data: None,
            },
        })?;
    Ok(json!({
        "handle": handle,
        "port": server.port(),
        "token": server.token().to_owned(),
    }))
}

/// `preview_close {handle}` → `{}`。幂等:未知/已过期 handle 同样成功
/// (UI 收口面不探测生命周期差异)。视频装配(V4-1 T15)同面摘除:后台
/// detach 源端转码会话(spec §7「关预览=会话随 handle 释放」——手机端
/// 编码器随面板关停,不等源端 60s 空闲回收)。
async fn preview_close(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let handle = need_str(&params, "handle")?;
    let gate = state.preview_gate();
    gate.registry().close(&handle);
    gate.detach_video(&handle);
    Ok(json!({}))
}

/// `login.logout {}` → `{}`。幂等:未登录同样返回成功(删不存在的
/// session.json 不算错);磁盘删除失败才报业务错。与 verify 同锁:串行化
/// 登录态翻转,登出不插队在途 verify 的落盘中间。
async fn login_logout(state: &DaemonState) -> Result<Value, RpcError> {
    let _guard = state.lock_login().await;
    state.logout().map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("登出失败: {e:#}"),
        data: None,
    })?;
    Ok(json!({}))
}

// ---------- 传输面(send / set_recv_dir) ----------

/// 从 params 取字符串数组字段(逐项必须为字符串)。
fn need_array<'a>(params: &'a Value, key: &str) -> Result<&'a Vec<Value>, RpcError> {
    params.get(key).and_then(Value::as_array).ok_or_else(|| RpcError {
        code: ERR_INVALID_PARAMS,
        message: format!("参数 {key} 缺失或不是数组"),
        data: None,
    })
}

fn need_str_array(params: &Value, key: &str) -> Result<Vec<String>, RpcError> {
    let items: Option<Vec<String>> = params
        .get(key)
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        });
    match items {
        Some(v) if !v.is_empty() => Ok(v),
        _ => Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: format!("缺少或非法参数: {key} 须为非空字符串数组"),
            data: None,
        }),
    }
}

/// 可选字符串参数(存在且为字符串才取;空串按未提供处理,与「缺省 =
/// 旧行为」同义)。
fn opt_str(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|s| !s.is_empty())
}

/// `send {files:[String], to:String, dir?:String}` → `{}`。在 RPC 内长调用
/// 跑完整发送编排(ipc 分派对每请求各自 await,长调用合法;同连接后续请求
/// 排队,并发调用方另开连接)。`dir` 为可选定向落盘目录(M3c Task 5,随
/// ConnectRequest 走密封信封;缺省/空 = 旧行为,合法性由接收方判定,非法
/// 回退默认收件目录)。并发第二传经发送互斥 try_lock 立即拒绝 code=2
/// 「传输进行中」,不排队不打断在途第一传。out_report 每行一条
/// event.send_log 广播;成功 `{}`,失败 code=1 且 message 为失败报告全文。
async fn send(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let files = need_str_array(&params, "files")?;
    let to = need_str(&params, "to")?;
    let Some(session) = state.session() else {
        return Err(RpcError {
            code: ERR_BUSINESS,
            message: "未登录,请先 login.verify".into(),
            data: None,
        });
    };
    // 互斥先于编排:占用即拒,长传输期间不累积排队请求
    let Some(_permit) = state.try_send_permit() else {
        return Err(RpcError {
            code: ERR_BUSY,
            message: "传输进行中".into(),
            data: None,
        });
    };

    let home = state.home();
    let paths: Vec<PathBuf> = files.into_iter().map(PathBuf::from).collect();
    // 源表物化(v2-P3 T4):顶层输入展开成 (SourceFile::Path, rel) 表
    // (collect_items 自 §15.3 起对空目录发目录行,其余口径与泛化前一致;
    // bridge 形态不进本 RPC——走 transfer.start 的作业面)
    let sources = match crate::flow::path_sources(&paths).await {
        Ok(v) => v,
        Err(e) => {
            return Err(RpcError {
                code: ERR_BUSINESS,
                message: format!("{e:#}"),
                data: None,
            })
        }
    };
    let opts = state.send_opts();
    let events = state.events();
    let report = move |line: &str| {
        let _ = events.send(EventFrame {
            method: EV_SEND_LOG.into(),
            params: json!({ "line": line }),
        });
    };
    // 定向规格:本任务只接 dir(其余接线:job_id 留空——Task 6/7 的 jobs
    // 面经 jobs RPC 携带后再填;空表策略线上不携带,legacy 等价;
    // display_name(V3-1 §6)按代表名规则现算——遗留 send 无作业卡,同一
    // 规则保证新接收端会话行与 jobs 面传输两端同名)
    let spec = crate::flow::SendSpec {
        target_dir: opt_str(&params, "dir").unwrap_or_default(),
        job_id: String::new(),
        display_name: crate::jobs::representative_name(
            &paths[0].to_string_lossy(),
            paths.len(),
        ),
        policy: Default::default(),
        // R6g:遗留 send 无预扫合计(发送前不 stat 全集)——0 不托,清单
        // 到达后接收端自然填。
        total_bytes: 0,
    };
    // 遗留 send 无暂停/取消/中继标记面(SendCtl 全空——含 on_relay None,
    // 零行为差;作业化传输走 transfer.start,由 jobs 驱动注入 ctl)
    let ctl = crate::flow::SendCtl::default();
    crate::flow::run_send_with(
        state, &session, &home, state.hub(), sources, &to, &spec, &report, &opts, &ctl,
    )
    .await
    .map(|()| json!({}))
    .map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("{e:#}"),
        data: None,
    })
}

/// `set_recv_dir {dir}` → `{}`。state 即时更新 + settings.json 持久化;
/// 常驻接收的当前等待轮被通知打断重进,下一轮即用新目录。只持久化字符串
/// 不落盘目录——目录可用性由接收落盘时兜底,坏路径走传输失败报告。
///
/// android(v2-P3 T6):收件箱固定(目的地是 provider 侧 fd 桥,spec
/// §5.2)——改收件目录的业务在安卓端不存在,业务错误回绝;桌面路径与
/// 文案零变化(`inbox_fixed()` 桌面恒 false,编译期折叠)。文案常量经
/// lib.rs `#[doc(hidden)]` 导出,契约 golden 据此在桌面 host 生成
/// android 变体帧(set_recv_dir.resp.android.json)。
async fn set_recv_dir(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let dir = need_str(&params, "dir")?;
    if inbox_fixed() {
        return Err(RpcError {
            code: ERR_BUSINESS,
            message: crate::ANDROID_SET_RECV_DIR_ERR.into(),
            data: None,
        });
    }
    if dir.trim().is_empty() {
        return Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: "缺少或非法参数: dir 不能为空".into(),
            data: None,
        });
    }
    state
        .set_recv_dir(PathBuf::from(&dir))
        .map(|()| json!({}))
        .map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("设置接收目录失败: {e:#}"),
            data: None,
        })
}

/// 平台判定:android = 收件箱固定(true);桌面 = false。编译期常量
/// (`cfg!`),桌面构建零分支开销。
fn inbox_fixed() -> bool {
    cfg!(target_os = "android")
}

// ---------- 传输作业面(transfer.*) ----------

/// 可选字符串数组参数(transfer.start 的 skip/overwrite):缺省/Null →
/// 空表;存在则逐项必须为字符串。
fn opt_str_list(params: &Value, key: &str) -> Result<Vec<String>, RpcError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str().map(str::to_owned).ok_or_else(|| RpcError {
                    code: ERR_INVALID_PARAMS,
                    message: format!("缺少或非法参数: {key} 须为字符串数组"),
                    data: None,
                })
            })
            .collect(),
        Some(_) => Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: format!("缺少或非法参数: {key} 须为字符串数组"),
            data: None,
        }),
    }
}

/// `transfer.start` upload(bridge)的 items 条目解析(v2-P3 T4):
/// `[{ref:String, rel:String, size:u64, mtime:i64}]` →
/// [`crate::jobs::BridgeItem`](字段缺失/类型不符 → -32602;语义校验
/// [rel 合法/重复/ref 空]在 jobs 注册表收口,与路径形态的预扫校验同位)。
fn need_bridge_items(params: &Value) -> Result<Vec<crate::jobs::BridgeItem>, RpcError> {
    let arr = params
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| RpcError {
            code: ERR_INVALID_PARAMS,
            message: "缺少或非法参数: items 须为数组".into(),
            data: None,
        })?;
    let bad = |i: usize, what: &str| RpcError {
        code: ERR_INVALID_PARAMS,
        message: format!("缺少或非法参数: items[{i}] 的 {what} 缺失或类型不符"),
        data: None,
    };
    let mut items = Vec::with_capacity(arr.len());
    for (i, v) in arr.iter().enumerate() {
        let r#ref = v
            .get("ref")
            .and_then(Value::as_str)
            .ok_or_else(|| bad(i, "ref"))?
            .to_owned();
        let rel = v
            .get("rel")
            .and_then(Value::as_str)
            .ok_or_else(|| bad(i, "rel"))?
            .to_owned();
        let size = v
            .get("size")
            .and_then(Value::as_u64)
            .ok_or_else(|| bad(i, "size"))?;
        let mtime = v
            .get("mtime")
            .and_then(Value::as_i64)
            .ok_or_else(|| bad(i, "mtime"))?;
        items.push(crate::jobs::BridgeItem {
            r#ref,
            rel,
            size,
            mtime,
        });
    }
    Ok(items)
}

/// `transfer.start` → `{"job_id":"<u64 字符串>"}`。M3c Task 6 起作业化
/// 传输:upload 形态 `{kind:"upload",files,dir,skip?,overwrite?,cut?}`
/// 或(v2-P3 T4)`{kind:"upload",source:"bridge",items:[{ref,rel,size,
/// mtime}],dir,skip?,overwrite?,cut?}`(fd 桥:元数据先行,驱动起步
/// 逐文件 fs.request_source 懒解析 fd);
/// download 形态 `{kind:"download",device,paths,dir,skip?,overwrite?,cut?}`
/// (device = 源设备,paths = 远端绝对路径,dir = 本机落盘目录;下载源不能
/// 是本机,本机复制请用 local_copy);local_copy 形态
/// `{kind:"local_copy",paths,dir,cut?,skip?,overwrite?}`(纯本地,不要求
/// 登录;M4b 移交债①起收冲突策略,skip/overwrite 经
/// [`policy_from_params`]——自带 limits 校验);remote_copy
/// 形态 `{kind:"remote_copy","from":dev_id,"paths":[…],"to":dev_id,
/// "dir":abs@to,"skip":[],"overwrite":[],"cut":false}`(Task 8:from 设备
/// 把 paths 直传给 to 设备的 dir,数据不经本机落地;IPC 契约字段面钉死)。
/// 语义校验(device≠本机、paths 非空、dir 合法、策略上限、预扫为空、未登
/// 录)在 jobs 注册表收口,Err → code 1。作业不经遗留 send 互斥(并发合法;
/// code 2 只属遗留 send)。
async fn transfer_start(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let kind = need_str(&params, "kind")?;
    match kind.as_str() {
        "upload" => {
            // 源形态判别(v2-P3 T4):缺省或 "files" = 路径形态(桌面,
            // 语义零变——files/to/dir 校验次序与泛化前一致);
            // "bridge" = fd 桥形态(items 元数据 + 懒 fd,Android
            // 客户端)。其余值显式拒(契约面防静默走错形态)。
            let started: Result<String, RpcError> = match params
                .get("source")
                .and_then(Value::as_str)
            {
                None | Some("files") => {
                    let files = need_str_array(&params, "files")?;
                    let to = need_str(&params, "to")?;
                    let dir = need_str(&params, "dir")?;
                    let policy = mtdss_core::transport::intake::TransferPolicy {
                        skip: opt_str_list(&params, "skip")?,
                        overwrite: opt_str_list(&params, "overwrite")?,
                    };
                    let cut = params.get("cut").and_then(Value::as_bool).unwrap_or(false);
                    let paths: Vec<PathBuf> =
                        files.into_iter().map(PathBuf::from).collect();
                    state
                        .jobs()
                        .start_upload(state, paths, &to, &dir, policy, cut)
                        .await
                        .map_err(|m| RpcError {
                            code: ERR_BUSINESS,
                            message: m,
                            data: None,
                        })
                }
                Some("bridge") => {
                    let items = need_bridge_items(&params)?;
                    let to = need_str(&params, "to")?;
                    let dir = need_str(&params, "dir")?;
                    let policy = mtdss_core::transport::intake::TransferPolicy {
                        skip: opt_str_list(&params, "skip")?,
                        overwrite: opt_str_list(&params, "overwrite")?,
                    };
                    let cut = params.get("cut").and_then(Value::as_bool).unwrap_or(false);
                    state
                        .jobs()
                        .start_upload_bridge(state, items, &to, &dir, policy, cut)
                        .await
                        .map_err(|m| RpcError {
                            code: ERR_BUSINESS,
                            message: m,
                            data: None,
                        })
                }
                Some(other) => Err(RpcError {
                    code: ERR_INVALID_PARAMS,
                    message: format!("缺少或非法参数: 未知 source 形态: {other}"),
                    data: None,
                }),
            };
            started
                .map(|id| json!({ "job_id": id }))
        }
        "download" => {
            let device = need_str(&params, "device")?;
            let paths = need_str_array(&params, "paths")?;
            let dir = need_str(&params, "dir")?;
            let policy = mtdss_core::transport::intake::TransferPolicy {
                skip: opt_str_list(&params, "skip")?,
                overwrite: opt_str_list(&params, "overwrite")?,
            };
            let cut = params.get("cut").and_then(Value::as_bool).unwrap_or(false);
            // R6f:可选 bytes_total_hint(发起端已知精确总量时携——移动端
            // 剪切板「保存」按条目/claim 大小表回填):download 起卡 meta
            // 恒 0(路径发起无尺寸),hint 经 seed_total_floor 托起快照/
            // 活动帧分母,清单到达后取真值(max 语义不回退)。
            let total_hint = params.get("bytes_total_hint").and_then(Value::as_u64);
            state
                .jobs()
                // old_rels 恒空:重发编排携旧 rel 集的入口只在 jobs::
                // reinitiate(transfer.reinitiate),transfer.start 是首发面
                .start_download(state, &device, paths, &dir, policy, cut, &[])
                .map(|id| {
                    if let Some(h) = total_hint.filter(|v| *v > 0) {
                        state.jobs().seed_total_floor(&id, h);
                    }
                    json!({ "job_id": id })
                })
                .map_err(|m| RpcError {
                    code: ERR_BUSINESS,
                    message: m,
                    data: None,
                })
        }
        "local_copy" => {
            let paths = need_str_array(&params, "paths")?;
            let dir = need_str(&params, "dir")?;
            let cut = params.get("cut").and_then(Value::as_bool).unwrap_or(false);
            // 冲突策略(M4b 移交债①):policy_from_params 自带 limits 校验
            // (超限 code 1,与 upload/download/remote_copy 臂同口径)。
            let policy = policy_from_params(&params)?;
            let local: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
            state
                .jobs()
                .start_local_copy(state, local, &dir, cut, policy)
                .await
                .map(|id| json!({ "job_id": id }))
                .map_err(|m| RpcError {
                    code: ERR_BUSINESS,
                    message: m,
                    data: None,
                })
        }
        "remote_copy" => {
            let from = need_str(&params, "from")?;
            let paths = need_str_array(&params, "paths")?;
            let to = need_str(&params, "to")?;
            let dir = need_str(&params, "dir")?;
            let policy = mtdss_core::transport::intake::TransferPolicy {
                skip: opt_str_list(&params, "skip")?,
                overwrite: opt_str_list(&params, "overwrite")?,
            };
            let cut = params.get("cut").and_then(Value::as_bool).unwrap_or(false);
            state
                .jobs()
                // old_rels 恒空:同 download 臂,重发编排入口只在 reinitiate
                .start_remote_copy(state, &from, paths, &to, &dir, policy, cut, &[])
                .map(|id| json!({ "job_id": id }))
                .map_err(|m| RpcError {
                    code: ERR_BUSINESS,
                    message: m,
                    data: None,
                })
        }
        other => Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: format!("缺少或非法参数: 未知或未支持的 kind: {other}"),
            data: None,
        }),
    }
}

/// 作业快照 → list 条目 JSON(字段面与 event.transfer 一致,另带 src/dst
/// 与显示名 name——v2-P2 Task 4,UI 任务名列数据源)。
fn job_json(j: &crate::jobs::JobSnap) -> Value {
    json!({
        "id": j.id,
        "kind": j.kind,
        "name": j.name,
        "state": j.state,
        "files_done": j.files_done,
        "files_total": j.files_total,
        "bytes_done": j.bytes_done,
        "bytes_total": j.bytes_total,
        "speed_bps": j.speed_bps,
        "transferring": j.transferring,
        "skipped": j.skipped,
        // 中继兜底标记(v2-P1c):与 event.transfer 同面,UI 角标数据源。
        "relay": j.relay,
        "src": j.src,
        "dst": j.dst,
        "error": j.error,
    })
}

/// 持久记录 → list 条目 JSON(与 job_json 同形;speed_bps/skipped/relay
/// 是 live 独有面,store 历史行以零值/默认补位。src/dst 按各 kind 建卡时
/// 的投影规则重建:upload 源端 = 本机路径不带设备前缀,download/incoming
/// 目标端 = 本机目录不带前缀;incoming(v3p6 §5.1-4 匿名卡恢复行)与
/// live 面同形 = src 来源设备裸 id、dst 本机收件目录;其余带 from/to
/// 前缀)。
fn task_rec_json(r: &crate::taskstore::TaskRec) -> Value {
    let joined = r.src_paths.join(", ");
    let src = if r.kind == "upload" {
        joined
    } else if r.kind == "incoming" {
        // 匿名卡恢复行:被动收件无路径面,src = 来源设备(裸 id,与 live
        // 卡的 meta.src 同形,不拼「dev:」前缀缀余)
        r.from_dev.clone()
    } else {
        format!("{}:{joined}", r.from_dev)
    };
    let dst = if r.kind == "download" || r.kind == "incoming" {
        // 接收端视角:本机落地目录(与 live 卡的 meta.dst 同形)
        r.target_dir.clone()
    } else {
        format!("{}:{}", r.to_dev, r.target_dir)
    };
    // 终态行携带全程平均速度(2026-11-16 用户裁定):bytes/(finished-
    // created);未终态/旧记录(无 finished_ms)缺席,UI 保留前值
    let avg = crate::jobs::rec_avg_bps(r);
    json!({
        "id": r.id,
        "kind": r.kind,
        "name": r.name,
        "state": r.state,
        "files_done": r.files_done,
        "files_total": r.files_total,
        "bytes_done": r.bytes_done,
        "bytes_total": r.bytes_total,
        "speed_bps": 0,
        // 传输相位(2026-12-03 field B;持久层无实时相位——live 快照
        // 覆盖时由 snap 注入真值,持久行 false 兜底)
        "transferring": r.first_byte_ms.is_some(),
        "speed_avg_bps": avg,
        "skipped": 0,
        "relay": false,
        "src": src,
        "dst": dst,
        "error": r.error,
    })
}

/// `transfer.list {}` → `{"jobs":[…]}`(v2-P2 Task 4:持久层打底 + live
/// 快照按 id 覆盖合并——live 权威盖掉同 id 的陈旧持久态,store 独有行
/// (重启中断/历史)照常出现;按 id 序号升序)。
pub(crate) fn transfer_list(state: &DaemonState) -> Value {
    // (行 JSON, 真序键) 并行收集:created_ms 只进排序不进帧(2026-11-16
    // 金铸教训——活建卡时刻是真时钟,进帧即非确定;UI 排序在服务端完成
    // 也无需下发)
    let mut rows: Vec<(Value, u64)> = state
        .tasks()
        .list()
        .into_iter()
        .map(|r| {
            let k = r.created_ms;
            (task_rec_json(&r), k)
        })
        .collect();
    for snap in state.jobs().snapshot() {
        match rows.iter().position(|(j, _)| j["id"].as_str() == Some(snap.id.as_str())) {
            Some(i) => {
                // live 权威盖掉 store 行,但均速只在 store 行(finished_ms
                // 随终态落盘)——终态 live 行继承之,非终态不带(与事件帧
                // 缺省面一致);序键取 live 建卡时刻(session 卡 None →
                // u64::MAX = 最新,UI 置顶与到达序一致)
                let avg = rows[i].0.get("speed_avg_bps").cloned();
                let key = snap.created_ms.unwrap_or(u64::MAX);
                rows[i].0 = job_json(&snap);
                if let Some(v) = avg {
                    if rows[i].0.get("speed_avg_bps").map(Value::is_null).unwrap_or(true) {
                        rows[i].0["speed_avg_bps"] = v;
                    }
                }
                rows[i].1 = key;
            }
            None => rows.push((job_json(&snap), snap.created_ms.unwrap_or(u64::MAX))),
        }
    }
    // 真时间序(2026-11-16 用户裁定「最新在上」):job_seq 跨 id 命名空间
    // 不可比(发起端 <dev>:<seq> 各自从 1 起 vs 收件卡持久水位计数),
    // 重启加载历史时序乱。按 created_ms 升序(daemon 契约「老在前」不
    // 变,UI 前插反转即最新在上)。同毫秒稳定排序保确定。
    rows.sort_by_key(|(_, k)| *k);
    // 行序号(2026-11-16 用户裁定「插入序号」的 golden 安全实现):排序
    // 后按位注入 seq(0=最老)——序号由顺序决定而非时钟,契约 golden 恒
    // 确定;UI 渲染期按 seq 倒序排(Map 插入序彻底无关,合并折叠不再能
    // 把旧任务插到新任务上方)。事件帧不带 seq(纯事件行=最新,置顶)。
    for (i, (j, _)) in rows.iter_mut().enumerate() {
        j["seq"] = json!(i);
    }
    json!({
        "jobs": rows.into_iter().map(|(j, _)| j).collect::<Vec<_>>(),
    })
}

/// `transfer.pause|resume {id}` → `{}`。作业缺失或已终态 → code 1
/// (不可再暂停/恢复)。
async fn transfer_set_paused(
    state: &Arc<DaemonState>,
    params: Value,
    paused: bool,
) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    if state.jobs().set_paused(&id, paused) {
        Ok(json!({}))
    } else {
        Err(RpcError {
            code: ERR_BUSINESS,
            message: format!(
                "任务不存在或已终态,无法{}: {id}",
                if paused { "暂停" } else { "恢复" }
            ),
            data: None,
        })
    }
}

/// `transfer.cancel {id}` → `{}`。语义:置 watch + abort 驱动任务(重试
/// 循环一并杀,不复活);作业缺失或已终态 → code 1。
async fn transfer_cancel(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    if state.jobs().cancel(&id) {
        Ok(json!({}))
    } else {
        Err(RpcError {
            code: ERR_BUSINESS,
            message: format!("任务不存在或已终态,无法取消: {id}"),
            data: None,
        })
    }
}

/// `transfer.wait {id}` →
/// `{state,error,files_done,files_total,bytes_total,skipped}`
/// 终态长轮询(Notify 唤醒,作业终态落定即返回)。任务不存在 → code 1
/// (报文「作业不存在: <id>」,立即返回不长轮询)。
async fn transfer_wait(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    let snap = state.jobs().wait(&id).await.map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: e,
        data: None,
    })?;
    Ok(json!({
        "state": snap.state,
        "error": snap.error,
        "files_done": snap.files_done,
        "files_total": snap.files_total,
        "bytes_total": snap.bytes_total,
        "skipped": snap.skipped,
    }))
}

/// `transfer.reinitiate {id}` → `{}`(v2-P2 Task 6/8):失败/中断任务翻新
/// 重发——upload 为本地部分预检 + dropped 残留清理;download/remote_copy
/// 为重发编排(orchestrate 携 old_rels,源端同一 partial 机制预检,dropped
/// 由源端统一清接收端残留,spec §5.1)。校验(不存在/种类/状态面/幂等门)
/// 在 jobs 注册表收口,Err → code 1。
async fn transfer_reinitiate(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    state
        .jobs()
        .reinitiate(state, &id)
        .await
        .map(|_new_id| json!({}))
        .map_err(|m| RpcError {
            code: ERR_BUSINESS,
            message: m,
            data: None,
        })
}

/// `transfer.clear {id}` → `{}`(v2-P2 Task 7,spec §5.2「各清各的」):
/// download 本地清目标目录 `.mtdss` 残留(不依赖对端);upload/remote_copy
/// 对端清理回执 Ok 才删记录(对端离线 code 3,任务保留可重试);终态均可
/// 清(v2-P5 T5b,Ruling K:done 拒清与 spec「清除已完成」冲突,引擎侧放
/// 开),live 态(queued/running/paused/publishing)仍拒清(先取消或等终
/// 态)。语义与码位收口在 jobs 的 `ClearErr`。
async fn transfer_clear(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    state
        .jobs()
        .clear(state, &id)
        .await
        .map(|()| json!({}))
        .map_err(|e| {
            let (code, message) = e.rpc();
            RpcError::new(code, message)
        })
}

// ---------- 远程浏览(list / stat) ----------

/// `list {device, path}` → `{"entries":[DirEntry...],"truncated":bool}`。
/// device/path 皆必填(-32602),path 允许空串 = 根卷。本机 device_id 短路
/// 直调 core fs(不经网络);其余经 CtrlPool 打洞——对端离线 code 3,
/// 对端 FsError/打洞失败等其余错误 code 1(映射收口在 CtrlErr::rpc)。
/// 可选 `counts`(缺省 true):false 时本机面跳过目录子项计数(首开提速,
/// V3-6b 实机发现;桌面 UI 不显示「N 项」,恒传 false;远端臂忽略)。
async fn ctrl_list(
    state: &Arc<DaemonState>,
    ctrl: &Arc<CtrlPool>,
    params: Value,
) -> Result<Value, RpcError> {
    let device = need_str(&params, "device")?;
    let path = need_str(&params, "path")?;
    let counts = params.get("counts").and_then(Value::as_bool).unwrap_or(true);
    match ctrl.list(state, &device, &path, counts).await {
        Ok(out) => Ok(json!({
            "entries": out.entries.iter().map(dir_entry_json).collect::<Vec<_>>(),
            "truncated": out.truncated,
        })),
        Err(e) => Err(ctrl_rpc_err(&e)),
    }
}

/// `stat {device, path}` → `{"entry": DirEntry}`。参数与错误映射同
/// [`ctrl_list`](无截断概念,单条查询)。
async fn ctrl_stat(
    state: &Arc<DaemonState>,
    ctrl: &Arc<CtrlPool>,
    params: Value,
) -> Result<Value, RpcError> {
    let device = need_str(&params, "device")?;
    let path = need_str(&params, "path")?;
    match ctrl.stat(state, &device, &path).await {
        Ok(d) => Ok(json!({ "entry": dir_entry_json(&d) })),
        Err(e) => Err(ctrl_rpc_err(&e)),
    }
}

// ---------- 同机操作面(delete / move / copy) ----------

/// 跨设备移动/复制目标的拒绝文案(钉死):跨设备走复制/传输面(download/
/// orchestrate,Task 7/8),不是 ctrl 同机操作面。
const CROSS_DEVICE_REJECTED: &str = "跨设备请用复制/传输";

/// 可选目标设备参数 `to_device` 的同机守卫(move/copy):缺省或等于
/// `device` 放行;不同设备直接 code 1 拒绝——同机操作面不接受跨设备,
/// 在任何 fs 动作之前短路(拒绝即无副作用)。
fn guard_same_device(params: &Value, device: &str) -> Result<(), RpcError> {
    match params.get("to_device").and_then(Value::as_str) {
        None => Ok(()),
        Some(td) if td == device => Ok(()),
        Some(_) => Err(RpcError {
            code: ERR_BUSINESS,
            message: CROSS_DEVICE_REJECTED.into(),
            data: None,
        }),
    }
}

/// move 的 `pairs` 参数:[{"from","to"}…] 非空对象数组 → [(from, to)];
/// 缺键/类型错/空数组一律 -32602。
fn need_move_pairs(params: &Value, key: &str) -> Result<Vec<(String, String)>, RpcError> {
    let items: Option<Vec<(String, String)>> = params
        .get(key)
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .map(|v| {
                    let from = v.get("from").and_then(Value::as_str)?;
                    let to = v.get("to").and_then(Value::as_str)?;
                    Some((from.to_string(), to.to_string()))
                })
                .collect()
        });
    match items {
        Some(v) if !v.is_empty() => Ok(v),
        _ => Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: format!("缺少或非法参数: {key} 须为非空 {{from,to}} 对象数组"),
            data: None,
        }),
    }
}

/// PathOpFailure → JSON 投影(字段名与 proto PathOpFailure 一一对应)。
fn failure_json(f: &mtdss_proto::ctrl::PathOpFailure) -> Value {
    json!({ "path": f.path, "code": f.code, "message": f.message })
}

/// `delete {device, paths:[], force:bool}` →
/// `{"deleted":n,"recycled":bool,"failed":[{path,code,message}]}`。
/// 回收优先(force=false),设施级回收不可用沿 CtrlError 透传
/// (code 1,`data.kind = RECYCLE_UNAVAILABLE`,操作端类型化判定确认后
/// force 重发);逐条失败随 failed 表,批不半途弃废。
async fn ctrl_delete(
    state: &Arc<DaemonState>,
    ctrl: &Arc<CtrlPool>,
    params: Value,
) -> Result<Value, RpcError> {
    let device = need_str(&params, "device")?;
    let paths = need_str_array(&params, "paths")?;
    let force = need_bool(&params, "force")?;
    let r = ctrl
        .delete(state, &device, &paths, force)
        .await
        .map_err(|e| ctrl_rpc_err(&e))?;
    Ok(json!({
        "deleted": r.deleted,
        "recycled": r.recycled,
        "failed": r.failed.iter().map(failure_json).collect::<Vec<_>>(),
    }))
}

/// `move {device, pairs:[{from,to}], skip?, overwrite?, to_device?}` →
/// `{"moved":n,"failed":[…],"skipped":[…]}`。仅同设备(to_device 缺省 =
/// device;不同设备 code 1 拒绝,见 [`guard_same_device`])。skip/overwrite
/// 为可选冲突策略表(M4a-3,缺省空 = legacy),经 [`check_policy_limits`]
/// 限流(超限 code 1,与 transfer.* 策略校验同口径)。
async fn ctrl_move(
    state: &Arc<DaemonState>,
    ctrl: &Arc<CtrlPool>,
    params: Value,
) -> Result<Value, RpcError> {
    let device = need_str(&params, "device")?;
    let pairs = need_move_pairs(&params, "pairs")?;
    let policy = policy_from_params(&params)?;
    guard_same_device(&params, &device)?;
    let r = ctrl
        .move_(state, &device, &pairs, &policy)
        .await
        .map_err(|e| ctrl_rpc_err(&e))?;
    Ok(json!({
        "moved": r.moved,
        "failed": r.failed.iter().map(failure_json).collect::<Vec<_>>(),
        "skipped": r.skipped,
    }))
}

/// `copy {device, paths:[], dir, skip?, overwrite?, to_device?}` →
/// `{"copied":n,"failed":[…],"skipped":[…]}`。同设备远端复制
/// (fs::copy_paths_with,不经网络传输面);to_device 守卫同
/// [`ctrl_move`];skip/overwrite 策略面同 [`ctrl_move`]。
async fn ctrl_copy(
    state: &Arc<DaemonState>,
    ctrl: &Arc<CtrlPool>,
    params: Value,
) -> Result<Value, RpcError> {
    let device = need_str(&params, "device")?;
    let paths = need_str_array(&params, "paths")?;
    let dir = need_str(&params, "dir")?;
    let policy = policy_from_params(&params)?;
    guard_same_device(&params, &device)?;
    let r = ctrl
        .copy(state, &device, &paths, &dir, &policy)
        .await
        .map_err(|e| ctrl_rpc_err(&e))?;
    Ok(json!({
        "copied": r.copied,
        "failed": r.failed.iter().map(failure_json).collect::<Vec<_>>(),
        "skipped": r.skipped,
    }))
}

/// 可选冲突策略表(skip/overwrite;M4a-3):缺键/null → 空策略(legacy,
/// 线上不带 policy 字段——旧端互通面);类型错逐项 -32602;合计条数与
/// 单条长度经 [`check_policy_limits`] 限流(超限 code 1,与 transfer.*
/// 策略校验同口径)。
fn policy_from_params(params: &Value) -> Result<mtdss_core::transport::intake::TransferPolicy, RpcError> {
    let skip = opt_str_array(params, "skip")?;
    let overwrite = opt_str_array(params, "overwrite")?;
    let policy = mtdss_core::transport::intake::TransferPolicy { skip, overwrite };
    check_policy_limits(&policy).map_err(|m| RpcError {
        code: ERR_BUSINESS,
        message: m,
        data: None,
    })?;
    Ok(policy)
}

/// 从 params 取可选字符串数组(缺键/null → 空表;逐项必须为字符串)。
fn opt_str_array(params: &Value, key: &str) -> Result<Vec<String>, RpcError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(v) => match v.as_array() {
            Some(a) => a
                .iter()
                .map(|x| {
                    x.as_str().map(str::to_owned).ok_or_else(|| RpcError {
                        code: ERR_INVALID_PARAMS,
                        message: format!("缺少或非法参数: {key} 须为字符串数组"),
                        data: None,
                    })
                })
                .collect(),
            None => Err(RpcError {
                code: ERR_INVALID_PARAMS,
                message: format!("缺少或非法参数: {key} 须为字符串数组"),
                data: None,
            }),
        },
    }
}

/// DirEntryData → JSON 投影(字段名与 proto DirEntry 一一对应;children
/// 为 v2-P5 T5b 增量可选面——目录项在场的直接子项数,文件项/未知**整键
/// 缺省**,与 proto3 optional 线上语义一致,客户端缺键即退化纯日期副文;
/// duration_secs 为 V4-1 T21 增量可选面——媒体时长秒,未知(≤0)**整键
/// 缺省**,UI 时长角标有则显无则不显)。
fn dir_entry_json(d: &mtdss_core::fs::DirEntryData) -> Value {
    let mut v = json!({
        "name": d.name,
        "path": d.path,
        "size": d.size,
        "mtime_ms": d.mtime_ms,
        "is_dir": d.is_dir,
    });
    // V4-1 field 增量:仅非零携带(缺键 = UI 显「—」;旧对端恒缺)
    if d.atime_ms > 0 {
        v["atime_ms"] = json!(d.atime_ms);
    }
    if d.ctime_ms > 0 {
        v["ctime_ms"] = json!(d.ctime_ms);
    }
    if let Some(c) = d.children {
        v["children"] = json!(c);
    }
    if d.duration_secs > 0.0 {
        v["duration_secs"] = json!(d.duration_secs);
    }
    // V4-1b T10:像素宽/高可选面(>0 才携;缺键 = UI 不显分辨率行)
    if d.width > 0 && d.height > 0 {
        v["width"] = json!(d.width);
        v["height"] = json!(d.height);
    }
    v
}

/// CtrlErr → RPC 错误:离线 code 3;其余 code 1;对端错误 message 加
/// 「远端: 」前缀(码位与前缀收口在 CtrlErr::rpc)。FsError 驱动的错误
/// (CtrlErr::Peer,code 即 fs 稳定码)附 `data = {"kind": code}`——操作端
/// 类型化判定面(确认梯 RECYCLE_UNAVAILABLE、冲突预扫 NOT_FOUND),标记串
/// 子串匹配已废。
fn ctrl_rpc_err(e: &CtrlErr) -> RpcError {
    let (code, message) = e.rpc();
    match e {
        CtrlErr::Peer { code: kind, .. } => {
            RpcError::with_data(code, message, json!({ "kind": kind }))
        }
        _ => RpcError::new(code, message),
    }
}

// ---------- 开机自启(autostart.*) ----------

/// 从 params 取布尔字段;缺失或类型错即 -32602。
fn need_bool(params: &Value, key: &str) -> Result<bool, RpcError> {
    params
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| RpcError {
            code: ERR_INVALID_PARAMS,
            message: format!("缺少或非法参数: {key}"),
            data: None,
        })
}

/// `autostart.get {}` → `{"enabled":bool}`。读 settings.autostart(设置面
/// 权威);Windows 上 set 成功后注册表与该值同步。
fn autostart_get(state: &DaemonState) -> Value {
    json!({ "enabled": state.autostart() })
}

/// `autostart.set {enabled}` → `{}`。先落系统面(Windows=HKCU Run 注册
/// 表;unix=XDG .desktop/LaunchAgent,autostart_unix;失败即整体回退,
/// 设置不动),再更新 settings 并持久化。托盘「开机自启」勾选走
/// 同一 state.set_autostart 路径,语义完全一致。
async fn autostart_set(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let enabled = need_bool(&params, "enabled")?;
    state
        .set_autostart(enabled)
        .map(|()| json!({}))
        .map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("设置开机自启失败: {e:#}"),
            data: None,
        })
}

// ---------- 更新偏好(update.prefs.*) ----------

/// 可选布尔参数(存在且为布尔才取;缺省/Null/类型不符一律按未提供处理,
/// opt_str 同形——「缺省 = 不动」)。
fn opt_bool(params: &Value, key: &str) -> Option<bool> {
    params.get(key).and_then(Value::as_bool)
}

/// `update.prefs.get {}` → `{"auto_check":bool,"auto_install":bool}`。
/// 读 settings(D8 默认:检查开/安装关;老 settings.json 前向兼容同值)。
fn update_prefs_get(state: &DaemonState) -> Value {
    json!({
        "auto_check": state.update_auto_check(),
        "auto_install": state.update_auto_install(),
    })
}

/// `update.prefs.set {auto_check?, auto_install?}` → `{}`(Option 字段缺省
/// 不动)。D4 父子耦合收口:关检查连带落安装(state.set_update_check);
/// 任何「检查关 + 安装开」的组合——同帧矛盾,或检查已关时跨帧单开安装
/// (Task 11 收口的 D4 残面)——按落定后的生效检查开关统一 -32602 拒绝,
/// 不落半程态。
fn update_prefs_set(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let check = opt_bool(&params, "auto_check");
    let install = opt_bool(&params, "auto_install");
    let effective_check = check.unwrap_or_else(|| state.update_auto_check());
    if install == Some(true) && !effective_check {
        return Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: "检查已关闭时不得开启 auto_install(D4 父子耦合)".into(),
            data: None,
        });
    }
    if let Some(c) = check {
        state.set_update_check(c).map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("设置更新偏好失败: {e:#}"),
            data: None,
        })?;
    }
    if let Some(i) = install {
        state.set_update_install(i).map_err(|e| RpcError {
            code: ERR_BUSINESS,
            message: format!("设置更新偏好失败: {e:#}"),
            data: None,
        })?;
    }
    Ok(json!({}))
}

// ---------- 设置面(settings.*;V3-4 §5:Windows 设置对话框读写) ----------

/// settings.get 投影(纯函数,键名与 ui 侧 V34Settings 逐字对齐):
/// 五字段全量;device_name None 投影 null(非缺键——TS 侧按 null 还原
/// 「无覆盖」)。既有字段(autostart/recv_dir/update.prefs)各有专属
/// 读写面,不并入本投影。
fn settings_json(s: &Settings) -> Value {
    json!({
        "allow_remote_delete": s.allow_remote_delete,
        "show_hidden": s.show_hidden,
        "trust_mode": s.trust_mode,
        "trusted_roots": s.trusted_roots,
        "device_name": s.device_name,
    })
}

/// settings.set 补丁(缺省 = 不动,update.prefs.set 同款口径)。
/// device_name 双层 Option:`None` = 缺键不动;`Some(None)` = 显式 null
/// 清空(回落主机名);`Some(Some(s))` = 设置。
#[derive(Debug)]
struct SettingsPatch {
    allow_remote_delete: Option<bool>,
    show_hidden: Option<bool>,
    trust_mode: Option<bool>,
    trusted_roots: Option<Vec<String>>,
    device_name: Option<Option<String>>,
}

/// 补丁解析(纯函数):字符串目录表逐项校验(非串 -32602 带上标);
/// 布尔键类型错 -32602。
fn parse_settings_patch(params: &Value) -> Result<SettingsPatch, RpcError> {
    let opt_bool_field = |key: &str| -> Result<Option<bool>, RpcError> {
        match params.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_bool().map(Some).ok_or_else(|| RpcError {
                code: ERR_INVALID_PARAMS,
                message: format!("缺少或非法参数: {key}"),
                data: None,
            }),
        }
    };
    let allow_remote_delete = opt_bool_field("allow_remote_delete")?;
    let show_hidden = opt_bool_field("show_hidden")?;
    let trust_mode = opt_bool_field("trust_mode")?;
    let trusted_roots = match params.get("trusted_roots") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let arr = v.as_array().ok_or_else(|| RpcError {
                code: ERR_INVALID_PARAMS,
                message: "缺少或非法参数: trusted_roots 须为数组".into(),
                data: None,
            })?;
            let mut out = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                let s = item.as_str().ok_or_else(|| RpcError {
                    code: ERR_INVALID_PARAMS,
                    message: format!("缺少或非法参数: trusted_roots[{i}] 须为字符串"),
                    data: None,
                })?;
                out.push(s.to_owned());
            }
            Some(out)
        }
    };
    let device_name = match params.get("device_name") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(
            v.as_str()
                .ok_or_else(|| RpcError {
                    code: ERR_INVALID_PARAMS,
                    message: "缺少或非法参数: device_name 须为字符串或 null".into(),
                    data: None,
                })?
                .to_owned(),
        )),
    };
    Ok(SettingsPatch {
        allow_remote_delete,
        show_hidden,
        trust_mode,
        trusted_roots,
        device_name,
    })
}

/// `settings.get {}` → 五字段投影。未登录可用(登录表单取名需读
/// device_name,先于登录)。
fn settings_get(state: &DaemonState) -> Value {
    settings_json(&state.settings_snapshot())
}

/// `settings.set {allow_remote_delete?, show_hidden?, trust_mode?,
/// trusted_roots?, device_name?}` → `{}`。补丁缺省键不动;先落盘后翻
/// 内存(set_recv_dir 同款写序,落盘失败整体 Err 内存不动)。**信任段
/// 的热生效不在本 op**——切换由 ui 侧随后调 roots.set 热注册(T1 op,
/// 收件箱+所选目录 / 空集直通),免「重启生效」窗;本 op 只管持久化。
async fn settings_set(state: &DaemonState, params: Value) -> Result<Value, RpcError> {
    let patch = parse_settings_patch(&params)?;
    let mut next = state.settings_snapshot();
    if let Some(v) = patch.allow_remote_delete {
        next.allow_remote_delete = v;
    }
    if let Some(v) = patch.show_hidden {
        next.show_hidden = v;
    }
    if let Some(v) = patch.trust_mode {
        next.trust_mode = v;
    }
    if let Some(v) = patch.trusted_roots {
        next.trusted_roots = v;
    }
    if let Some(v) = patch.device_name {
        next.device_name = v;
    }
    state.update_settings(next).map_err(|e| RpcError {
        code: ERR_BUSINESS,
        message: format!("设置保存失败: {e:#}"),
        data: None,
    })?;
    Ok(json!({}))
}

// ---------- 剪切板(clipboard.*;V4-2 T7;R1 动作拆分) ----------

use crate::clipboard::autosync::ClipChangeOrigin;
use crate::clipboard::{emit_changed, write_cmd_for, ClipCmd, ClipEntry, ClipTomb, FILES_PER_ENTRY_CAP, TEXT_CAPTURE_CAP};

/// list 缺省页长与帽(spec:default 60,cap 200;超出钳到帽不报错)。
const CLIP_LIST_LIMIT_DEFAULT: u64 = 60;
const CLIP_LIST_LIMIT_CAP: u64 = 200;

/// list 双页(current = 每 last_device 最新投影;history = 全量过滤面)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipListTab {
    Current,
    History,
}

/// list 类型过滤(history 页;current 页不作用——投影语义,见
/// [`clipboard_list`])。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipListFilter {
    All,
    Text,
    Files,
}

/// list 参数解析(纯函数):tab/filter 枚举字面校验(未知字面 -32602)、
/// q 字符串、offset/limit 非负整数(负数/浮点/字符串 -32602);缺省
/// tab=history、filter=all、q=""、offset=0、limit=60(帽 200)。
fn parse_clip_list_params(
    params: &Value,
) -> Result<(ClipListTab, ClipListFilter, String, u64, u64), RpcError> {
    let invalid = |key: &str, why: &str| RpcError {
        code: ERR_INVALID_PARAMS,
        message: format!("缺少或非法参数: {key}({why})"),
        data: None,
    };
    let tab = match params.get("tab") {
        None | Some(Value::Null) => ClipListTab::History,
        Some(Value::String(s)) => match s.as_str() {
            "current" => ClipListTab::Current,
            "history" => ClipListTab::History,
            other => return Err(invalid("tab", &format!("current|history 之外: {other}"))),
        },
        Some(_) => return Err(invalid("tab", "须为字符串")),
    };
    let filter = match params.get("filter") {
        None | Some(Value::Null) => ClipListFilter::All,
        Some(Value::String(s)) => match s.as_str() {
            "all" => ClipListFilter::All,
            "text" => ClipListFilter::Text,
            "files" => ClipListFilter::Files,
            other => return Err(invalid("filter", &format!("all|text|files 之外: {other}"))),
        },
        Some(_) => return Err(invalid("filter", "须为字符串")),
    };
    let q = match params.get("q") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err(invalid("q", "须为字符串")),
    };
    let offset = opt_u64(params, "offset")?.unwrap_or(0);
    let limit = opt_u64(params, "limit")?
        .unwrap_or(CLIP_LIST_LIMIT_DEFAULT)
        .min(CLIP_LIST_LIMIT_CAP);
    Ok((tab, filter, q, offset, limit))
}

/// 可选非负整数参数(缺省/Null = None;类型错 -32602)。
fn opt_u64(params: &Value, key: &str) -> Result<Option<u64>, RpcError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| RpcError {
            code: ERR_INVALID_PARAMS,
            message: format!("缺少或非法参数: {key}"),
            data: None,
        }),
    }
}

/// 本机时钟(Unix 毫秒;时钟回拨退 0,store 同款口径)。
fn clipboard_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 条目 JSON 投影(**全文形态**,clipboard.get 臂形态):id/kind/chars/
/// files[{name,size}]/total_size/origin_device/last_device/last_copied_ms/
/// thumbs_n 恒在;text 仅文字条目且**完整无帽**(文件条目整键缺省,kind
/// 已判别);truncated_total 仅截断时(未截断整键缺省,与 dir_entry
/// children 同 optional 语义)。键序走 serde_json Value 字母序(与
/// contract golden 同一实现序列化)。
fn clipboard_entry_json(e: &ClipEntry) -> Value {
    let mut v = json!({
        "id": e.id,
        "kind": if e.is_files { "files" } else if e.is_image { "image" } else { "text" },
        "chars": e.chars,
        "files": e
            .files
            .iter()
            .map(|f| json!({
                "name": f.name,
                "size": f.size,
                // R4n 图标统一面(list/claim 同口径):path 供 EntryThumb
                // 取缩略图,is_dir 由尾分隔符推得(目录行形态)。
                "path": f.path,
                "is_dir": f.path.ends_with('/') || f.path.ends_with('\\'),
            }))
            .collect::<Vec<_>>(),
        "total_size": e.total_size,
        "origin_device": e.origin_device,
        "last_device": e.last_device,
        "last_copied_ms": e.last_copied_ms,
        "thumbs_n": e.thumbs.len(),
    });
    if !e.is_files {
        v["text"] = json!(e.text);
    }
    if let Some(t) = e.truncated_total {
        v["truncated_total"] = json!(t);
    }
    v
}

/// list 页 text 预览帽(4 KiB,**字节面**):超帽在字符边界切(不劈
/// UTF-8 多字节),截断附 `text_truncated:true`。list 是列表行/卡片预览
/// 面,巨型文字整段入行既拖 IPC 又拖渲染;展开行的全文经 clipboard.get
/// 取(控制器裁定,T8)。
const CLIP_TEXT_PREVIEW_BYTES: usize = 4096;

/// 预览切面:(前缀, 是否截断)。恰帽/帽内原样(false);超帽取前
/// 4096 字节的字符边界收缩位(true)。
fn clip_text_preview(text: &str) -> (&str, bool) {
    if text.len() <= CLIP_TEXT_PREVIEW_BYTES {
        return (text, false);
    }
    let mut cut = CLIP_TEXT_PREVIEW_BYTES;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    (&text[..cut], true)
}

/// 条目 JSON 投影(list 页形态):全文投影 + text 预览帽(仅文字条目;
/// 截断附 text_truncated 键,未截断整键缺省——truncated_total 同 optional
/// 语义)。
fn clipboard_entry_list_json(e: &ClipEntry) -> Value {
    let mut v = clipboard_entry_json(e);
    if !e.is_files {
        let (preview, cut) = clip_text_preview(&e.text);
        v["text"] = json!(preview);
        if cut {
            v["text_truncated"] = json!(true);
        }
    }
    v
}

/// current 页投影(纯函数):每 last_device 最新一条——entries() 降序
/// (平局 id 升序)保序去重,首见即该设备最新(平局取 id 小者,确定性);
/// 出序即整体降序。
fn clipboard_project_current(entries: Vec<ClipEntry>) -> Vec<ClipEntry> {
    let mut seen = std::collections::HashSet::new();
    entries
        .into_iter()
        .filter(|e| seen.insert(e.last_device.clone()))
        .collect()
}

/// history 页过滤(纯函数):filter 选 kind;q 不区分大小写子串(文字条
/// 目对 text 内容,文件条目对任一文件名;路径不参与——UI 搜索按可见面)。
/// 两闸取交(filter 先行,q 后行)。
fn clipboard_filter_entries(
    mut entries: Vec<ClipEntry>,
    filter: ClipListFilter,
    q: &str,
) -> Vec<ClipEntry> {
    match filter {
        ClipListFilter::Text => entries.retain(|e| !e.is_files),
        ClipListFilter::Files => entries.retain(|e| e.is_files),
        ClipListFilter::All => {}
    }
    if !q.is_empty() {
        let needle = q.to_lowercase();
        entries.retain(|e| {
            if e.is_files {
                e.files.iter().any(|f| f.name.to_lowercase().contains(&needle))
            } else {
                e.text.to_lowercase().contains(&needle)
            }
        });
    }
    entries
}

/// `clipboard.list {tab?, filter?, q?, offset?, limit?}` → `{entries:[…],
/// total}`。history 页 = 全量(降序)过 filter/q 再分页,total = 过滤后
/// 计数;current 页 = 每 last_device 最新投影,**filter/q 不作用**(投影
/// 语义:卡片是「各设备最新一条」的实况,q 过滤会把设备整卡摘掉而该设
/// 备旧条目可能命中,误导),total = 卡片数。分页在过滤+排序之后,
/// offset 越界 = 空窗 total 不减。
async fn clipboard_list(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let (tab, filter, q, offset, limit) = parse_clip_list_params(&params)?;
    let entries = state.clipboard().entries();
    let page_entries = match tab {
        ClipListTab::Current => clipboard_project_current(entries),
        ClipListTab::History => clipboard_filter_entries(entries, filter, &q),
    };
    let total = page_entries.len();
    let entries_page: Vec<Value> = page_entries
        .into_iter()
        // u64 → usize:64 位目标无损;越界值(理论不可达,参数面已校验
        // 非负)钳到 usize::MAX = 全跳,语义仍是空窗
        .skip(usize::try_from(offset).unwrap_or(usize::MAX))
        .take(usize::try_from(limit).unwrap_or(CLIP_LIST_LIMIT_CAP as usize))
        .map(|e| clipboard_entry_list_json(&e))
        .collect();
    Ok(json!({ "entries": entries_page, "total": total }))
}

/// `clipboard.get {id}` → 条目全文 JSON(text 完整无预览帽;文件条目与
/// list 同形,files 全列 ≤64)。list 页 text 有 4 KiB 预览帽(UI 展开行
/// 经本臂取全文,控制器裁定 T8)。未知 id = 业务错(状态相关,非参数错)。
async fn clipboard_get(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    let entry = state
        .clipboard()
        .get(&id)
        .ok_or_else(|| RpcError::new(ERR_BUSINESS, format!("条目不存在: {id}")))?;
    Ok(clipboard_entry_json(&entry))
}

/// `clipboard.thumb {id, index}` → `{jpeg_b64}`。index 须落在条目缩略图
/// 张数内(越界 = 业务错);blob 缺席(退役/悬空引用)= 业务错「缩略图
/// 缺席」——UI 回退类型图标的判据文案。未知 id 同业务错(状态相关,非
/// 参数错)。
async fn clipboard_thumb(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    let index = opt_u64(&params, "index")?.ok_or_else(|| RpcError {
        code: ERR_INVALID_PARAMS,
        message: "缺少或非法参数: index".into(),
        data: None,
    })?;
    let store = state.clipboard();
    let entry = store.get(&id).ok_or_else(|| {
        RpcError::new(ERR_BUSINESS, format!("条目不存在: {id}"))
    })?;
    // u64 → usize 一致性(T8 评审携带;32 位目标下巨下标即参数错,不截断)
    let index =
        usize::try_from(index).map_err(|_| RpcError::new(ERR_INVALID_PARAMS, "非法参数: index"))?;
    let r = entry.thumbs.get(index).ok_or_else(|| {
        RpcError::new(ERR_BUSINESS, format!("缩略图下标越界: {index}"))
    })?;
    let bytes = store.thumb_bytes(r).ok_or_else(|| {
        RpcError::new(ERR_BUSINESS, "缩略图缺席".to_string())
    })?;
    use base64::Engine as _;
    Ok(json!({
        "jpeg_b64": base64::engine::general_purpose::STANDARD.encode(bytes),
    }))
}

/// 本机变更收口四连(V4-2 T7 三连;R1 起加 autosync 收口;store 变更返
/// 回 true 后调):脏集记账 → 对端增量推(在线对端 clipboard_push)→
/// IPC 事件广播 → 自动同步引擎入账(`origin` 标来源,引擎按边沿/豁免
/// 判写;`MakeNewest` 可写,`LocalMutation` 豁免)。无变更不推不发(幂
/// 等重放静默,serve push 臂同口径)。
fn clip_notify_changed(state: &Arc<DaemonState>, id: &str, origin: ClipChangeOrigin) {
    let ids = [id.to_string()];
    crate::clipboard::sync::note_dirty(state, &ids);
    crate::clipboard::sync::broadcast_mutation(state);
    emit_changed(state, &ids);
    crate::clipboard::autosync::note_store_change(state, origin, &ids);
}

/// `clipboard.make_newest {id}` → `{ok:true}`(**R1 重命名** = 原
/// clipboard.confirm;「设为最新」):置顶面 = 翻 last_device(本机;未
/// 登录 fallback 空串)+推 last_copied_ms 入 store(max-wins 折叠,同文
/// 同 id 不重复)→ 本机变更四连(含 autosync,`MakeNewest` 来源)。**本
/// 臂不再写系统剪切板**(R1 拆分:写入面 = clipboard.copy 手动 / autosync
/// 引擎自动——开关开时本臂翻 newest 即边沿触发自动写)。**事件/增量推
/// 无条件发**(同毫秒重置顶折叠无变更时也发——置顶动作每次都发生,UI
/// 刷新面必须到;对端 push 同载荷幂等折叠,冗余无害;delete 臂与此不同
/// :幂等重删无动作,无变更不发)。
async fn clipboard_make_newest(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    let store = state.clipboard();
    let mut entry = store
        .get(&id)
        .ok_or_else(|| RpcError::new(ERR_BUSINESS, format!("条目不存在: {id}")))?;
    // R4s 用户钦定:置顶**不翻 last_device**——卡面归属(设备)是内容
    // 来源的记录,不得随手改;只翻 last_copied_ms(纯换序:叠堆按时刻
    // 排,分组归属不动;历史旧条置顶=顶替该设备代表位,语义自洽)。
    entry.last_copied_ms = clipboard_now_ms();
    store.upsert(&entry);
    clip_notify_changed(state, &id, ClipChangeOrigin::MakeNewest);
    Ok(json!({ "ok": true }))
}

/// `clipboard.copy {id}` → `{ok:true}`(**R1 新增**,「复制」):**仅写
/// 系统剪切板**(文字 SetText / 文件 SetDeferredFiles 延迟渲染壳,沿
/// write_cmd_for 同一装配面与 autosync 自动写同缝——防回声自动覆盖),
/// **零 store 变更、零置顶、零同步、零事件**(列表顺序不动,引擎无变更
/// 事件可看,copy 永不被自动同步波及)。未知 id = 业务错(状态相关)。
/// **Linux 离线门**(终审 Important#2):文件条目 + 远端源 + 源设备离线
/// = 业务错、文件不入板(`copy_source_offline`,unix cfg 门);非 Linux
/// 不设门。
async fn clipboard_copy(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    let store = state.clipboard();
    let entry = store
        .get(&id)
        .ok_or_else(|| RpcError::new(ERR_BUSINESS, format!("条目不存在: {id}")))?;
    // 位图臂 DIB blob 缺失 → None = 静默跳过(不覆写用户现行板,cmd 注)
    if let Some(cmd) = write_cmd_for(&store, &entry) {
        // 复制离线门(V4-3 终审 Important#2,spec §6.4 失败语义「复制时
        // 源离线 = 文件不入板 + toast」):文件条目 + 远端源 + 源设备按
        // 目录快照离线 → 复制即业务错(UI toast),文件不入板——失败不
        // 滞后到粘贴 EIO。残余窗(复制时在线 → 粘贴时离线)仍滞后粘贴面
        // 有界 EIO(零预下载流式设计的诚实失败,spec §6.4 注记)。非
        // Linux 构建恒不设门(Windows 传输窗/mac 退路各自守门,本臂零改)。
        if copy_source_offline(state, &entry) {
            return Err(RpcError::new(
                ERR_BUSINESS,
                "源设备离线,文件未入板(待源设备上线后可再复制)",
            ));
        }
        state.clip_cmd_send(cmd);
    }
    Ok(json!({ "ok": true }))
}

/// clipboard.copy 的复制离线门(判定纯函数在 clipboard::cmd,本位只做
/// state 读取装配;unix cfg 门双臂,同 clip_mode_word 口径):仅 Linux
/// 查目录快照源设备在线态,非 Linux 恒 false 不设门——Windows/macOS 既有
/// 语义(复制恒入板,失败滞后粘贴面)零改。
#[cfg(target_os = "linux")]
fn copy_source_offline(state: &Arc<DaemonState>, entry: &ClipEntry) -> bool {
    crate::clipboard::cmd::remote_files_source_offline(
        &entry.origin_device,
        state.self_device_id().as_deref(),
        state.device_online(&entry.origin_device),
        entry.is_files,
    )
}

#[cfg(not(target_os = "linux"))]
fn copy_source_offline(_state: &Arc<DaemonState>, _entry: &ClipEntry) -> bool {
    false
}

/// `clipboard.delete {id}` → `{ok:true}`(墓碑 + 广播 + 清 clip-cache;
/// store.delete 摘条目/清 blob 与粘贴缓存,条目不在场也录墓碑——压制
/// 对账回灌,幂等恒 ok)。无变更(同墓碑重放)不推不发。
async fn clipboard_delete(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let id = need_str(&params, "id")?;
    let tomb = ClipTomb {
        id: id.clone(),
        deleted_ms: clipboard_now_ms(),
        deleted_by: state.self_device_id().unwrap_or_default(),
    };
    if state.clipboard().delete(&tomb) {
        // LocalMutation 来源:删除驱动的 newest 回退不自动写(autosync
        // 豁免臂;悄悄改写用户剪切板不成体统),引擎只入账 newest。
        clip_notify_changed(state, &id, ClipChangeOrigin::LocalMutation);
    }
    Ok(json!({ "ok": true }))
}

/// `clipboard.capture_get {}` → `{enabled, mode?}`(settings 权威;**R1
/// 重裁定默认开**,无首启提示)。`mode` 为 V4-3 T9 增可选键(仅 Linux
/// 且装配层在场时):"auto" = 自动捕获层在场(X11/桥/DataControl),
/// "manual" = Wayland 降级形态(自动捕获缺席,UI 据此显「导入当前系统
/// 剪切板」钮);未装配(测试 daemon/--no-tray)与非 Linux 构建整键缺
/// 省 = 契约 golden 零漂移的空面。
fn clipboard_capture_get(state: &Arc<DaemonState>) -> Value {
    let mut v = json!({ "enabled": state.clipboard_capture() });
    if let Some(mode) = clip_mode_word() {
        v["mode"] = json!(mode);
    }
    v
}

/// capture_get 的 `mode` 字面(Linux = 活动层裁定;非 Linux = None——键
/// 整缺省的空面,平台 cfg 门双臂,免 cfg 块内 mutation 的 unused_mut 分
/// 歧)。
#[cfg(target_os = "linux")]
fn clip_mode_word() -> Option<&'static str> {
    crate::clipboard::clipwayland::mode_word()
}

#[cfg(not(target_os = "linux"))]
fn clip_mode_word() -> Option<&'static str> {
    None
}

/// `clipboard.capture_now {}` → `{ok:true, id}`(V4-3 T9 手动导入;经
/// **活动层**同步读当前系统板 → 捕获纯核入板 → 变更四连,X11/桥 =
/// clipx11 一次性同步读,DataControl/Manual = wl 直读):事件无条件发
/// (导入动作每次都发生,capture_text 同口径);id = 入板条目 id(同文
/// 重导折叠幂等)。读失败/无可导入 = 业务错(明确词面;Manual 模式读不
/// 中的主呈现面)。读半程 spawn_blocking 隔离(X 往返/wl 连接是阻塞域,
/// 不占异步 worker)。非 Linux 构建 = 业务错(手动导入面是 Linux Wayland
/// 降级形态;Windows/macOS 恒自动捕获层)。
async fn clipboard_capture_now(state: &Arc<DaemonState>) -> Result<Value, RpcError> {
    #[cfg(target_os = "linux")]
    {
        let st = Arc::clone(state);
        let id = tokio::task::spawn_blocking(move || {
            crate::clipboard::clipwayland::read_snapshot_via_active_layer()
        })
        .await
        .map_err(|e| RpcError::new(ERR_BUSINESS, format!("手动导入失败: {e}")))?
        .map_err(|e| RpcError::new(ERR_BUSINESS, format!("{e:#}")))?;
        let id = crate::clipboard::clipwayland::capture_commit_snapshot(&st, id)
            .map_err(|e| RpcError::new(ERR_BUSINESS, format!("{e:#}")))?;
        Ok(json!({ "ok": true, "id": id }))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = state;
        Err(RpcError::new(
            ERR_BUSINESS,
            "手动导入不可用:本平台剪切板为自动捕获层".to_string(),
        ))
    }
}

/// system_files 的 mac 单次读死线(泵拍 150ms 档,两三拍内应答;T9 评审
/// 死线口径 2s → 超时 = 空表)。
#[cfg(target_os = "macos")]
const SYSTEM_FILES_DEADLINE: Duration = Duration::from_secs(2);

/// `clipboard.system_files {}` → `{files:["<path>",…]}`(V4-3 T11:UI 主
/// 窗「Nautilus/Finder 复制 → 粘贴上传」的 unix 系统板读面;**扁平字符
/// 串数组 = Windows 桥 clipboard_files 既定契约**(CF_HDROP 直读
/// `Vec<String>`),App.tsx/daemon.ts 零改)。**本 RPC 不 Err**:读不到
/// (headless/托盘缺席/超时/读败)一律空表——空 = 粘贴 no-op,不放大为
/// 错误(Windows 桥语义对齐)。分臂:
/// - Linux:活动层同步读(X11 直读/DataControl/Manual = wl 直读;未装配
///   = Err → 空表),读半程 spawn_blocking(capture_now 同款,阻塞域不占
///   异步 worker);files 臂已过 clip_parse copy-only 门,不二道过滤;
/// - macOS:ClipCmd::ReadBoardFiles 经命令缝入泵拍(主线程 AppKit 亲和
///   域)单次读文件臂,2s 有界应答;托盘宿主缺席(测试/--no-tray)= 命
///   令滞留缓冲,超时 = 空表;
/// - 其余(Windows):恒空表——UI 走桥的 shell 直读臂,从不调本 RPC;
///   常量空保 golden 契约跨主机逐字节确定。
async fn clipboard_system_files(state: &Arc<DaemonState>) -> Result<Value, RpcError> {
    #[cfg(target_os = "linux")]
    {
        // 读面 = 活动层直驱,不触 state(Linux 臂无消费;`let _` 免 unused)
        let _ = state;
        let files = tokio::task::spawn_blocking(|| {
            crate::clipboard::clipwayland::read_snapshot_via_active_layer()
                .map(|snap| snap.files)
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default();
        let flat: Vec<String> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        Ok(json!({ "files": flat }))
    }
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        state.clip_cmd_send(ClipCmd::ReadBoardFiles(crate::clipboard::cmd::BoardFilesReply(tx)));
        let files = match tokio::time::timeout(SYSTEM_FILES_DEADLINE, rx).await {
            Ok(Ok(paths)) => paths,
            // 超时(泵缺席/滞留)或应答端弃置(通道满/非 mac 泵臂)= 读
            // 不可用 → 空表
            _ => Vec::new(),
        };
        let flat: Vec<String> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        Ok(json!({ "files": flat }))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = state;
        Ok(json!({ "files": [] }))
    }
}

/// `clipboard.system_set_text {text}` → `{ok:true}`(V4-3 T11:UI「复制
/// 路径」兜底的 unix 正身——桥 copy_text 在 navigator.clipboard 不可用
/// 时落此,经既有 SetText 命令缝写系统板〔autosync 远端文字写回同缝〕,
/// 泵拍执行毫秒级)。语义 = **best-effort 入队**:通道满/剪切板层缺席 =
/// 静默弃(T7 cmd 口径,留痕不报错),不加应答面(应答即 `ok:true` 入
/// 队收据;若加执行回执就把缝变成了同步面,违背 fire-and-forget 语义)。
/// 全平台同臂:Windows 泵臂消费 SetText(防回声记 seq)同语义,unix 为
/// clipx11/clipmac 泵臂。
async fn clipboard_system_set_text(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, RpcError> {
    let text = need_str(&params, "text")?;
    state.clip_cmd_send(ClipCmd::SetText(text));
    Ok(json!({ "ok": true }))
}

/// `clipboard.sync_get {}` → `{enabled}`(**R1 新增**;settings 权威,默
/// 认关)。自动同步 = 历史 newest 变更时自动写系统剪切板(边沿触发、本
/// 地捕获豁免,语义见 clipboard::autosync)。
fn clipboard_sync_get(state: &Arc<DaemonState>) -> Value {
    json!({ "enabled": state.clipboard_sync_to_system() })
}

/// `clipboard.sync_set {enabled}` → `{ok:true}`(**R1 新增**;落 settings
/// 持久化)。引擎逐变更读权威值,无通知面(与 capture_set 的 Listen 沿
/// 不同——自动同步没有挂/摘动作)。
async fn clipboard_sync_set(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, RpcError> {
    let enabled = need_bool(&params, "enabled")?;
    state
        .set_clipboard_sync_to_system(enabled)
        .map_err(|e| RpcError::new(ERR_BUSINESS, format!("设置自动同步失败: {e:#}")))?;
    Ok(json!({ "ok": true }))
}

/// `clipboard.note_copy {device, paths}` → `{ok:true}`(V4-2 T10,in-Synshu
/// Ctrl+C 的显式记条面;spec §3 的「同时记一条文件条目(显式插入,不走
/// 捕获)且写延迟渲染壳」——与超级剪切板共用同一条延迟渲染+下载链)。
/// 本臂也是 e2e 造远端 origin 条目的注入面(不经 Explorer)。
///
/// - **origin_device = device(路径坐标系设备,spec §1#10 不可变)**:
///   paths 是 device 盘上的绝对路径,条目的拉取链永远指回该坐标系;
/// - 本机源(device == 自己):`build_files_entry`——存在性过滤(缺席/
///   目录剔除)+ 本机缩略图;剔空(全缺席)→ ERR_BUSINESS;
/// - 远端源:`remote_thumbs` 尽力拉对端缩略图(离线/源端提不出 = 空表,
///   合法降级不拦记条)+ 合成文件 meta(size/mtime 恒 0 =「不可得」
///   proto 口径;拉取坐标以 path 为准,字节面在下载时核对)→ 纯核心
///   `build_files_entry_with_thumbs`,时刻面由本臂补(核心拆分裁定,
///   capture.rs 注);
/// - 入库 + 变更四连(note_dirty→broadcast→emit→autosync,LocalMutation
///   豁免臂:本臂已显式挂壳,autosync 不重复写)+
///   `SetDeferredFiles` 挂壳(壳即时可粘:in-Synshu 复制 → Explorer
///   粘贴转正面,spec §1#4;无 clipwin 在场时命令缓冲/满弃,无害)。
async fn clipboard_note_copy(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let device = need_str(&params, "device")?;
    let paths = need_str_array(&params, "paths")?;
    let store = state.clipboard();
    let now = clipboard_now_ms();
    let self_device = state.self_device_id().unwrap_or_default();
    let pathbufs: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let entry = if device == self_device {
        crate::clipboard::capture::build_files_entry(&store, &device, &pathbufs, now)
    } else {
        // 远端臂同截帽(T10 评审携带):本地 builder 先截 FILES_PER_ENTRY_CAP
        // 帽再选缩略图;远端臂此前漏截,paths 超帽时全量合成 meta 并全量进
        // 缩略图拉取扫描。同口径修:截帽先行,缩略图拉取与条目构建同在截后
        // 面上;截前真实总数以 truncated_total 披露(build_files_entry 包装
        // 同款——Some 恒 ≥ 帽+1)。
        let total = pathbufs.len();
        let capped = &pathbufs[..total.min(FILES_PER_ENTRY_CAP)];
        let thumbs = crate::clipboard::capture::remote_thumbs(state, &device, capped).await;
        let files_meta: Vec<crate::clipboard::ClipFile> = capped
            .iter()
            .map(|p| crate::clipboard::ClipFile {
                path: p.to_string_lossy().into_owned(),
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                // 远端无 stat 面:恒 0 =「不可得」proto 口径(capture.rs
                // remote_thumbs 注同源);total_size 随之为 0。
                size: 0,
                mtime: 0,
            })
            .collect();
        let mut e =
            crate::clipboard::capture::build_files_entry_with_thumbs(&store, &device, files_meta, thumbs);
        // 截断可见面(本地 builder 同款)+ 时刻面归调用方(核心拆分裁定,
        // capture.rs 注);last_device = 本机
        // (复制动作发生地,make_newest 臂同口径——origin 保持坐标系设备
        // 不动,spec §1#10;id 不含 last_*,同集合跨端折叠仍单条,max-wins
        // 记「谁最近复制」)。
        e.last_copied_ms = now;
        e.origin_ms = now;
        e.last_device = self_device;
        e.truncated_total = (total > FILES_PER_ENTRY_CAP)
            .then(|| u32::try_from(total).unwrap_or(u32::MAX));
        Some(e)
    };
    let entry = entry.ok_or_else(|| RpcError {
        code: ERR_BUSINESS,
        message: "无可收录文件(路径全部缺席或为目录,或为空表)".to_string(),
        data: None,
    })?;
    let id = entry.id.clone();
    store.upsert(&entry);
    // LocalMutation 来源(autosync 豁免臂):本臂已显式 SetDeferredFiles
    // 挂壳(内容已在系统剪切板),自动同步不重复写。
    clip_notify_changed(state, &id, ClipChangeOrigin::LocalMutation);
    state.clip_cmd_send(ClipCmd::SetDeferredFiles { entry_id: id });
    Ok(json!({ "ok": true }))
}

/// `clipboard.arm_shell {device, files:[{path,name,size}]}` -> {ok:true}
/// (R4d:Synshu 内部 Ctrl=C 只挂壳;R4i 载荷 paths → files——远端臂把
/// 清单存 direct claim 单槽,传输窗口 claim 面要文件名/大小;本机臂
/// 只用 path。文件数收口同条目面 FILES_PER_ENTRY_CAP)。
async fn clipboard_arm_shell(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let device = need_str(&params, "device")?;
    let arr = need_array(&params, "files")?;
    if arr.is_empty() {
        return Err(RpcError { code: ERR_INVALID_PARAMS, message: "files 不得为空".into(), data: None });
    }
    let total = arr.len();
    let capped = &arr[..total.min(FILES_PER_ENTRY_CAP)];
    let mut files: Vec<crate::clipboard::cmd::ClipShellFile> = Vec::with_capacity(capped.len());
    for (i, v) in capped.iter().enumerate() {
        let path = v.get("path").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if path.is_empty() {
            return Err(RpcError {
                code: ERR_INVALID_PARAMS,
                message: format!("files[{i}].path 不得为空"),
                data: None,
            });
        }
        let mut name = v.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if name.is_empty() {
            name = std::path::Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        let size = v.get("size").and_then(Value::as_u64).unwrap_or(0);
        let is_dir = v.get("is_dir").and_then(Value::as_bool).unwrap_or(false);
        files.push(crate::clipboard::cmd::ClipShellFile { path, name, size, is_dir });
    }
    if files.is_empty() {
        return Err(RpcError { code: ERR_INVALID_PARAMS, message: "files 不得为空".into(), data: None });
    }
    state.clip_cmd_send(ClipCmd::ArmShellDirect { device, files });
    Ok(json!({ "ok": true }))
}

/// `clipboard.capture_set {enabled}` → `{ok:true}`(落 settings 持久化,
/// 开关沿命令缝通知 clipwin 挂/摘 WM_CLIPBOARDUPDATE 监听——持久化失败
/// 即不发,开关与监听不劈叉;托盘「自动接收剪切板内容」同一接线)。
async fn clipboard_capture_set(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, RpcError> {
    let enabled = need_bool(&params, "enabled")?;
    state
        .set_clipboard_capture(enabled)
        .map_err(|e| RpcError::new(ERR_BUSINESS, format!("设置自动捕获失败: {e:#}")))?;
    state.clip_cmd_send(ClipCmd::Listen { on: enabled });
    Ok(json!({ "ok": true }))
}

/// `clipboard.capture_text {text}` → `{ok:true}`(v4p2m 移动端前台捕获入
/// 库面,Kotlin 前台捕获经此入引擎库;Task 2 消费):入库装配镜像桌面
/// capture——`build_text_entry`(id=sha256(text)、chars=UTF-16 码元、
/// total_size=UTF-8 字节;origin/last 同源 = 捕获设备即本机,时刻 = now;
/// echo 语义钉死:捕获**不翻归属**,R4s make-newest 同裁定)→ store.upsert
/// → 变更四连,来源标 `LocalCapture`(WM_CLIPBOARDUPDATE 同标:autosync
/// 只入账 newest 不回写,豁免臂)。**事件无条件发**(同文重捕同 id 折叠
/// 可能无变更,捕获动作每次都发生,UI 刷新面必须到——make_newest 臂同
/// 口径;对端 push 同载荷幂等折叠,冗余无害)。空串 -32602(need_str 允
/// 许空串是路径面惯例,入库面文字必须非空);超 [`TEXT_CAPTURE_CAP`] 业
/// 务错——桌面 capture 口径是**拒收不截断**(build_text_entry 超帽 None,
/// capture.rs 注),恰帽必收。纯 store/通知面,零 windows 依赖,全平台可跑。
async fn clipboard_capture_text(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, RpcError> {
    let text = need_str(&params, "text")?;
    if text.is_empty() {
        return Err(RpcError {
            code: ERR_INVALID_PARAMS,
            message: "text 不得为空".into(),
            data: None,
        });
    }
    let device = state.self_device_id().unwrap_or_default();
    let entry = crate::clipboard::capture::build_text_entry(&device, &text, clipboard_now_ms())
        .ok_or_else(|| {
            RpcError::new(
                ERR_BUSINESS,
                format!("文字超出捕获帽: {} > {} 字节", text.len(), TEXT_CAPTURE_CAP),
            )
        })?;
    let id = entry.id.clone();
    state.clipboard().upsert(&entry);
    clip_notify_changed(state, &id, ClipChangeOrigin::LocalCapture);
    Ok(json!({ "ok": true }))
}

/// `clipboard.transfer_claim {entry_id}` → `{files:[{name,size}…],
/// total_size, truncated_total?, origin_device, origin_name, thumbs_n}`
/// (**R3 新增**,粘贴传输窗口的条目清单面):窗口据它渲染文件列表/总量/
/// 来源名(缩略图另经既有 clipboard.thumb 取)。origin_name = 设备目录的
/// 显示名(目录缺席回退 origin_device id 原样)。文件条目才有传输面
/// (文字条目/未知 id = 业务错)。
async fn clipboard_transfer_claim(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let entry_id = need_str(&params, "entry_id")?;
    // R4i 双源:先 store 条目,缺席再试 direct claim 单槽(Synshu Ctrl=C
    // 远端壳——键盘钩子拉窗用的 claim id 走此臂,响应面同形)。
    if let Some(entry) = state.clipboard().get(&entry_id) {
        if !entry.is_files {
            return Err(RpcError::new(
                ERR_BUSINESS,
                format!("条目不是文件类型,无粘贴传输面: {entry_id}"),
            ));
        }
        let origin = &entry.origin_device;
        let mut v = json!({
            "files": entry
                .files
                .iter()
                .map(|f| json!({
                    "name": f.name,
                    "size": f.size,
                    // R4m 图标统一面:path 供 EntryThumb 取缩略图,is_dir
                    // 由尾分隔符推得(V3-3 波 4 目录行=尾斜杠零文件清单条目)。
                    "path": f.path,
                    "is_dir": f.path.ends_with('/') || f.path.ends_with('\\'),
                }))
                .collect::<Vec<_>>(),
            "total_size": entry.total_size,
            "origin_device": origin,
            "origin_name": state.peer_device_name(origin).unwrap_or_else(|| origin.clone()),
            "thumbs_n": entry.thumbs.len(),
        });
        if let Some(t) = entry.truncated_total {
            v["truncated_total"] = json!(t);
        }
        return Ok(v);
    }
    if let Some(claim) = state.clip_direct_claim_get(&entry_id) {
        let total: u64 = claim.files.iter().map(|f| f.size).sum();
        return Ok(json!({
            "files": claim
                .files
                .iter()
                .map(|f| json!({ "name": f.name, "size": f.size, "path": f.path, "is_dir": f.is_dir }))
                .collect::<Vec<_>>(),
            "total_size": total,
            "origin_device": claim.device,
            "origin_name": state
                .peer_device_name(&claim.device)
                .unwrap_or_else(|| claim.device.clone()),
            "thumbs_n": 0,
        }));
    }
    Err(RpcError::new(ERR_BUSINESS, format!("条目不存在: {entry_id}")))
}

/// `clipboard.transfer_start {entry_id, target_dir, skip?, overwrite?}` →
/// `{job_id}`(**R3 新增**,粘贴传输窗口的下载驱动面):从条目的
/// origin_device/文件表建既有 download 作业直落 target_dir(粘贴语义 =
/// 复制,cut 恒 false;策略 skip/overwrite 冲突收口在窗口面,经
/// [`policy_from_params`] 同款校验)。作业化传输:错误(源离线/未登录/
/// dir 非法)在作业面随 transfer.wait 呈现,窗口轮询既有
/// transfer.list/transfer.wait/transfer.cancel(关窗即取消),本波零新
/// 进度 RPC。
async fn clipboard_transfer_start(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let entry_id = need_str(&params, "entry_id")?;
    let target_dir = need_str(&params, "target_dir")?;
    let policy = policy_from_params(&params)?;
    // R4i 双源:store 条目 → direct claim(同 claim 臂取料口径)。
    let (device, paths) = if let Some(entry) = state.clipboard().get(&entry_id) {
        if !entry.is_files {
            return Err(RpcError::new(
                ERR_BUSINESS,
                format!("条目不是文件类型,无粘贴传输面: {entry_id}"),
            ));
        }
        (
            entry.origin_device.clone(),
            entry.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
        )
    } else if let Some(claim) = state.clip_direct_claim_get(&entry_id) {
        (
            claim.device.clone(),
            claim.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
        )
    } else {
        return Err(RpcError::new(ERR_BUSINESS, format!("条目不存在: {entry_id}")));
    };
    // R4k 进度条根修:download 起卡 meta.bytes_total 恒 0(路径发起无尺
    // 寸)→ 快照/帧分母恒 0 → 条恒空。claim 面的精确总量回填 total_floor
    // (条目/直接双源各自求和;条目面 truncated_total 不进——截断的
    // 32MiB 熔断面上显示 100% 封顶比假分母好)。
    let known_total: u64 = if let Some(entry) = state.clipboard().get(&entry_id) {
        entry.total_size
    } else {
        state
            .clip_direct_claim_get(&entry_id)
            .map(|c| c.files.iter().map(|f| f.size).sum())
            .unwrap_or(0)
    };
    match state
        .jobs()
        .start_download(state, &device, paths, &target_dir, policy, false, &[])
    {
        Ok(job_id) => {
            if known_total > 0 {
                state.jobs().seed_total_floor(&job_id, known_total);
            }
            Ok(json!({ "job_id": job_id }))
        }
        Err(m) => Err(RpcError {
            code: ERR_BUSINESS,
            message: m,
            data: None,
        }),
    }
}

/// `clipboard.paste_complete {target_dir, names:[..]}` → `{ok:true}`
/// (**R4i 新增**,多次粘贴面的收口):粘贴传输作业完成后,传输窗口把
/// 落盘文件名表(扣除 skip 裁决)与源 id 交回,daemon 泵臂恰配在场
/// pending 壳才直写**真实本地 HDROP** 并清壳——此后 Ctrl+V = 原生本地
/// 粘贴(与 Explorer 内 Ctrl+C 同语义,可重复粘贴);传输期间用户复制
/// 了别的内容(壳已翻动)则整笔回写跳过,不覆写用户现行剪贴板。写臂
/// 自带存在性过滤(skip/缺席文件自然落选),全缺仅 warn(壳滞留 = 下次
/// Ctrl+V 重开窗口重试,可接受降级)。
async fn clipboard_paste_complete(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let target_dir = need_str(&params, "target_dir")?;
    let names = need_str_array(&params, "names")?;
    let id = need_str(&params, "id")?;
    if names.is_empty() {
        return Ok(json!({ "ok": true }));
    }
    let dir = std::path::PathBuf::from(&target_dir);
    let files: Vec<crate::clipboard::cmd::ClipShellFile> = names
        .into_iter()
        .map(|name| crate::clipboard::cmd::ClipShellFile {
            path: dir.join(&name).to_string_lossy().into_owned(),
            name,
            size: 0,
            is_dir: false,
        })
        .collect();
    // 恰配守卫在泵臂(与壳同线程串行,check+write 原子);此处只透传
    // expected_id。names 空 = 全 skip,直接 ok(壳留在场=再粘重开窗口)。
    state.clip_cmd_send(ClipCmd::PasteBack { expected_id: id, files });
    Ok(json!({ "ok": true }))
}

/// `clipboard.transfer_window_ack {entry_id}` → `{ok:true}`(**R3 新增**,
/// 粘贴传输窗口到点应答):恰配在场武装槽的 entry_id 才引爆泵臂的
/// oneshot(渲染臂的有界等待收口);不配(陈旧窗口迟到 ack)或槽空也
/// 恒 `{ok:true}`——ack 永不报错,泵臂有自己的超时收口,迟到 ack 无
/// 额外语义(state::clip_transfer_ack_resolve 注)。
fn clipboard_transfer_window_ack(state: &Arc<DaemonState>, params: Value) -> Value {
    if let Ok(entry_id) = need_str(&params, "entry_id") {
        let matched = state.clip_transfer_ack_resolve(&entry_id);
        tracing::debug!(id = %entry_id, matched, "传输窗口 ack 应答");
    }
    json!({ "ok": true })
}

// ---------- 更新面(update.*;Task 11 M4 Windows 起家,V4-3 T5 桌面三平台) ----------

/// 移动端垫片(android/ios 编译单元):更新面不进移动端(update 模块整体
/// 剔除,spec §8 桌面三平台),update.* 全臂以类型化错误回绝
/// (`data.kind=UNSUPPORTED_PLATFORM`,code 1)——操作端据此隐藏更新入口,
/// 而不是收到未知方法。桌面三平台真身(check-only/安装臂见 update.rs)。
#[cfg(any(target_os = "android", target_os = "ios"))]
fn update_unsupported() -> RpcError {
    RpcError::with_data(
        ERR_BUSINESS,
        "M4 更新仅支持桌面端",
        json!({ "kind": "UNSUPPORTED_PLATFORM" }),
    )
}

/// `update.check {}` → 强制检查(`{base}/manifest.json`)→ 状态 JSON
/// (桌面三平台公共核;unix = check-only 同一 check 面)。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn update_check(state: &Arc<DaemonState>) -> Result<Value, RpcError> {
    state.update().check(true).await
}

/// 移动端垫片。
#[cfg(any(target_os = "android", target_os = "ios"))]
async fn update_check(_state: &Arc<DaemonState>) -> Result<Value, RpcError> {
    Err(update_unsupported())
}

/// `update.state {}` → 状态 JSON(idle/available/downloading/ready/
/// pending_install/…/failed;事件同形)。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn update_state(state: &Arc<DaemonState>) -> Result<Value, RpcError> {
    Ok(state.update().state())
}

/// 移动端垫片。
#[cfg(any(target_os = "android", target_os = "ios"))]
fn update_state(_state: &Arc<DaemonState>) -> Result<Value, RpcError> {
    Err(update_unsupported())
}

/// `update.apply {version?}` → 状态 JSON(ready)。version 缺省 = 已检得
/// 的清单缓存;显式 version 走钉扎 URL(M4 无防回滚)。Windows = 全量
/// 安装臂;unix = check-only 拒绝(Err 词面引导「请到下载页手动更新」,
/// V4-3 B 档)。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn update_apply(state: &Arc<DaemonState>, params: Value) -> Result<Value, RpcError> {
    let version = opt_str(&params, "version");
    state.update().apply(version, state).await
}

/// 移动端垫片。
#[cfg(any(target_os = "android", target_os = "ios"))]
async fn update_apply(_state: &Arc<DaemonState>, _params: Value) -> Result<Value, RpcError> {
    Err(update_unsupported())
}

/// HKCU 开机自启 Run 键路径(Windows 用户级,无需提权)。
#[cfg(windows)]
pub(crate) const AUTOSTART_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Run 键里代表 Synshu 的值名(V3-2 品牌切换由「MTDSS」更名;旧名残留
/// 由启动清扫迁移删除,见 [`sweep_legacy_autostart_registry`])。
#[cfg(windows)]
pub(crate) const AUTOSTART_RUN_VALUE: &str = "Synshu";

/// Windows:把当前 exe(带引号完整路径)写入 HKCU Run 的 MTDSS 值;
/// 关闭即删除该值(不存在视为幂等成功)。删除不回滚:Run 键本身保留。
#[cfg(windows)]
pub(crate) fn registry_set_autostart(enabled: bool) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use winreg::enums::HKEY_CURRENT_USER;
    let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
    // create_subkey 已存在即打开(带读写权限),键缺失则建(Run 键常规在场)
    let run = hkcu
        .create_subkey(AUTOSTART_RUN_KEY)
        .with_context(|| format!("打开注册表键 HKCU\\{AUTOSTART_RUN_KEY} 失败"))?
        .0;
    if enabled {
        let exe =
            std::env::current_exe().context("定位当前可执行文件失败(current_exe)")?;
        let quoted = format!("\"{}\"", exe.display());
        run.set_value(AUTOSTART_RUN_VALUE, &quoted)
            .with_context(|| format!("写入 Run 值 {AUTOSTART_RUN_VALUE} 失败"))?;
    } else {
        match run.delete_value(AUTOSTART_RUN_VALUE) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(anyhow::Error::new(err)
                    .context(format!("删除 Run 值 {AUTOSTART_RUN_VALUE} 失败")));
            }
        }
    }
    Ok(())
}

/// 非 Windows·unix 桌面:真身(V4-3 T4)——Linux=XDG .desktop(AppImage
/// 抽取 `~/.local/opt/synshu/mtdssd` 稳定路径+版本戳),macOS=LaunchAgent
/// plist;真身与纯函数见 [`crate::autostart_unix`]。测试构建内写动作
/// 剔除、恒 no-op(副作用不进测试进程),RPC settings 面照常闭环。
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn registry_set_autostart(enabled: bool) -> anyhow::Result<()> {
    crate::autostart_unix::registry_set_autostart_unix(enabled)
}

/// 非 Windows·mobile(android/ios):无自启系统面,仅随 settings.json
/// 持久化;RPC 语义保持一致(set/get 仍闭环)。
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) fn registry_set_autostart(_enabled: bool) -> anyhow::Result<()> {
    Ok(())
}

/// V3-2 旧自启值清扫决策(纯函数,跨平台可测):旧名「MTDSS」且数据指向
/// mtdssd.exe 的值 → 进删除清单;新名/异名/异目标一律不动(他软件恰好
/// 同名的「MTDSS」值不误删——只认指向 mtdssd 的)。编译面:Windows(消费
/// 者在场)+ 任意测试构建(单测);Linux 非测试构建无消费者,不编译
/// (clippy --all-targets -D warnings 的 dead_code 门)。
#[cfg(any(windows, test))]
pub(crate) fn sweep_legacy_autostart(entries: &[(String, String)]) -> Vec<String> {
    entries
        .iter()
        .filter(|(name, data)| name == "MTDSS" && data.contains("mtdssd"))
        .map(|(name, _)| name.clone())
        .collect()
}

/// 启动期注册表清扫(V3-2):值名 MTDSS→Synshu 更名后,旧值若不清将与
/// 新值并存成双自启项(且指向旧目录)。枚举 HKCU Run,删除决策清单内的
/// 残留;best-effort——失败只 warn,不拦启动。测试构建不调用(调用点
/// cfg(not(test)) 门),attr 豁免 dead_code 以过 clippy --all-targets。
#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn sweep_legacy_autostart_registry() {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
    let Ok(run) = hkcu.open_subkey_with_flags(AUTOSTART_RUN_KEY, KEY_READ | KEY_SET_VALUE)
    else {
        return; // Run 键不存在 = 无残留
    };
    let entries: Vec<(String, String)> = run
        .enum_values()
        .flatten()
        .map(|(name, v)| (name, v.to_string()))
        .collect();
    for name in sweep_legacy_autostart(&entries) {
        match run.delete_value(&name) {
            Ok(()) => tracing::info!(value = %name, "已清扫旧自启 Run 值(V3-2 更名迁移)"),
            Err(err) => {
                tracing::warn!(value = %name, %err, "旧自启 Run 值清扫失败(不影响启动)")
            }
        }
    }
}

/// 非 Windows:unix 桌面(V4-3 T4)= 启动期自启条目失效清扫+版本刷新
/// (AppImage 挂载点跨会话失效/应用被移动 → 删条目+warn;真身
/// autostart_unix::sweep_and_refresh_at_startup,同样 best-effort 不拦
/// 启动);mobile 无面。测试构建同为空操作(调用点 lib.rs cfg(not(test))
/// 门,豁免同上)。
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn sweep_legacy_autostart_registry() {
    #[cfg(not(test))]
    crate::autostart_unix::sweep_and_refresh_at_startup();
}

/// 非 Windows·mobile:无自启系统面,清扫为空操作(测试构建同样不调用,
/// 豁免同上)。
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn sweep_legacy_autostart_registry() {}

#[cfg(test)]
mod tests {
    use super::*;

    /// V3-2 旧自启值清扫决策:值名「MTDSS」且指向 mtdssd.exe → 进删除清单;
    /// 新名「Synshu」与任何异名/异目标值一律不动。
    #[test]
    fn sweep_legacy_autostart_selects_only_old_mtdss_mtdssd_values() {
        let entries = vec![
            ("MTDSS".to_string(), "\"C:\\x\\mtdssd.exe\"".to_string()),
            ("Synshu".to_string(), "\"C:\\x\\mtdssd.exe\"".to_string()),
            ("MTDSS".to_string(), "\"C:\\别的程序.exe\"".to_string()),
            ("别的软件".to_string(), "\"C:\\y\\mtdssd.exe\"".to_string()),
        ];
        let to_remove = sweep_legacy_autostart(&entries);
        assert_eq!(
            to_remove,
            vec!["MTDSS".to_string()],
            "仅旧名且指向 mtdssd 的值进删除清单;新名/异目标/异名不动"
        );
    }

    /// v2-P3 T6(recv_dir 双变体):android 投影恒收件箱哨兵,桌面投影
    /// 原样透传——契约 golden 的 status.resp.android 变体与桌面 status
    /// 同源于本函数(桌面 host 上钉死两形态)。
    #[test]
    fn recv_dir_display_pins_both_variants() {
        assert_eq!(
            recv_dir_display(true, std::path::Path::new("/mtdss/任意目录")),
            mtdss_core::transport::intake::INBOX_SENTINEL,
            "android 投影恒哨兵(目录参数被忽略)"
        );
        assert_eq!(
            recv_dir_display(false, std::path::Path::new("/mtdss/任意目录")),
            "/mtdss/任意目录",
            "桌面投影原样透传"
        );
        // android set_recv_dir 文案锚(与 lib.rs 导出的契约常量同一份)
        assert_eq!(crate::ANDROID_SET_RECV_DIR_ERR, "安卓端收件箱固定");
    }

    /// dir_entry_json 的 children 投影(v2-P5 T5b):目录项带整数键,文件
    /// 项/未知(None)整键缺省——与 proto3 optional 线上语义一致;其余
    /// 字段面不变。serde_json 键序字母序,children 落首(与 golden 样本
    /// 同一实现序列化,逐字节可比)。
    #[test]
    fn dir_entry_json_children_optional_key() {
        let dir = mtdss_core::fs::DirEntryData {
            name: "文档 目录".into(),
            path: "/远端/文档 目录".into(),
            size: 0,
            mtime_ms: 1_760_000_000_000,
            atime_ms: 0,
            ctime_ms: 0,
            is_dir: true,
            children: Some(2),
            duration_secs: 0.0,
            width: 0,
            height: 0,
        };
        assert_eq!(
            dir_entry_json(&dir),
            json!({
                "name": "文档 目录", "path": "/远端/文档 目录", "size": 0,
                "mtime_ms": 1_760_000_000_000i64, "is_dir": true, "children": 2,
            }),
            "目录项带 children 整数"
        );
        let file = mtdss_core::fs::DirEntryData {
            children: None,
            ..dir
        };
        assert_eq!(
            dir_entry_json(&file),
            json!({
                "name": "文档 目录", "path": "/远端/文档 目录", "size": 0,
                "mtime_ms": 1_760_000_000_000i64, "is_dir": true,
            }),
            "children 为 None 时整键缺省(非 null)"
        );
    }

    /// dir_entry_json 的 duration_secs 投影(V4-1 T21):媒体条目时长在场
    /// 携浮点键;未知(0/桌面扫描)**整键缺省**——UI 角标有则显无则不显,
    /// 与 children 同一 optional 语义。
    /// V4-1b T10:像素宽/高可选面——>0 才携双键;未知整键缺省(UI 不显
    /// 分辨率行);旧对端恒缺。
    #[test]
    fn dir_entry_json_width_height_optional_key() {
        let photo = mtdss_core::fs::DirEntryData {
            name: "契约 照片.jpg".into(),
            path: "/照片图库/相册/契约 照片.jpg".into(),
            size: 1 << 20,
            mtime_ms: 1_760_000_000_000,
            atime_ms: 0,
            ctime_ms: 0,
            is_dir: false,
            children: None,
            duration_secs: 0.0,
            width: 4032,
            height: 3024,
        };
        assert_eq!(
            dir_entry_json(&photo),
            json!({
                "name": "契约 照片.jpg", "path": "/照片图库/相册/契约 照片.jpg",
                "size": 1i64 << 20, "mtime_ms": 1_760_000_000_000i64,
                "is_dir": false, "width": 4032, "height": 3024,
            }),
            "照片条目携像素双键"
        );
        let unknown = mtdss_core::fs::DirEntryData {
            name: "桌面 文档.txt".into(),
            path: r"C:\桌面 文档.txt".into(),
            size: 3,
            mtime_ms: 1_760_000_000_000,
            atime_ms: 0,
            ctime_ms: 0,
            is_dir: false,
            children: None,
            duration_secs: 0.0,
            width: 0,
            height: 3024,
        };
        assert_eq!(
            dir_entry_json(&unknown),
            json!({
                "name": "桌面 文档.txt", "path": r"C:\桌面 文档.txt",
                "size": 3, "mtime_ms": 1_760_000_000_000i64,
                "is_dir": false,
            }),
            "半未知(w=0/h>0)= 整对缺省(UI 不显)"
        );
    }

    #[test]
    fn dir_entry_json_duration_secs_optional_key() {
        let video = mtdss_core::fs::DirEntryData {
            name: "契约 视频.mp4".into(),
            path: "/远端/契约 视频.mp4".into(),
            size: 1 << 20,
            mtime_ms: 1_760_000_000_000,
            atime_ms: 0,
            ctime_ms: 0,
            is_dir: false,
            children: None,
            duration_secs: 91.5,
            width: 0,
            height: 0,
        };
        assert_eq!(
            dir_entry_json(&video),
            json!({
                "name": "契约 视频.mp4", "path": "/远端/契约 视频.mp4",
                "size": 1i64 << 20, "mtime_ms": 1_760_000_000_000i64,
                "is_dir": false, "duration_secs": 91.5,
            }),
            "视频条目携 duration_secs 浮点键"
        );
        let unknown = mtdss_core::fs::DirEntryData {
            name: "桌面 文档.txt".into(),
            path: "C:\\桌面 文档.txt".into(),
            size: 10,
            mtime_ms: 0,
            atime_ms: 0,
            ctime_ms: 0,
            is_dir: false,
            children: None,
            duration_secs: 0.0,
            width: 0,
            height: 0,
        };
        assert_eq!(
            dir_entry_json(&unknown),
            json!({
                "name": "桌面 文档.txt", "path": "C:\\桌面 文档.txt",
                "size": 10, "mtime_ms": 0, "is_dir": false,
            }),
            "未知时长整键缺省(非 null 非 0)"
        );
    }

    /// settings.get 投影键面(V3-4 §5):五字段全量,键名与 ui 侧
    /// V34Settings 逐字对齐;device_name None 投影为 null(非缺键)。
    #[test]
    fn settings_json_projects_five_fields() {
        let s = Settings {
            device_name: Some("台式机".into()),
            trusted_roots: vec![r"D:\媒体库".into()],
            allow_remote_delete: true,
            ..Settings::default()
        };
        let v = settings_json(&s);
        assert_eq!(
            v,
            json!({
                "allow_remote_delete": true,
                "show_hidden": false,
                "trust_mode": false,
                "trusted_roots": [r"D:\媒体库"],
                "device_name": "台式机",
            })
        );
        let v2 = settings_json(&Settings::default());
        assert_eq!(v2["device_name"], json!(null), "无设备名投影 null");
        assert_eq!(v2["trusted_roots"], json!([]));
    }

    /// settings.set 补丁解析矩阵(V3-4 §5):缺省全不动;布尔/目录表/
    /// 设备名各键缺省与显式值;device_name 显式 null = 清空(双层
    /// Option);类型错一律 -32602。
    #[test]
    fn settings_patch_parse_matrix() {
        // 空对象 = 全不动
        let p = parse_settings_patch(&json!({})).unwrap();
        assert!(p.allow_remote_delete.is_none() && p.show_hidden.is_none()
            && p.trust_mode.is_none() && p.trusted_roots.is_none() && p.device_name.is_none());
        // 显式值逐键落位
        let p = parse_settings_patch(&json!({
            "allow_remote_delete": true, "show_hidden": true, "trust_mode": true,
            "trusted_roots": [r"C:\a", r"D:\b"],
        }))
        .unwrap();
        assert_eq!(p.allow_remote_delete, Some(true));
        assert_eq!(p.show_hidden, Some(true));
        assert_eq!(p.trust_mode, Some(true));
        assert_eq!(p.trusted_roots, Some(vec![r"C:\a".to_string(), r"D:\b".to_string()]));
        assert!(p.device_name.is_none());
        // device_name 三态:字符串 = 设置;显式 null = 清空;缺键 = 不动
        let p = parse_settings_patch(&json!({ "device_name": "台式机" })).unwrap();
        assert_eq!(p.device_name, Some(Some("台式机".to_string())));
        let p = parse_settings_patch(&json!({ "device_name": null })).unwrap();
        assert_eq!(p.device_name, Some(None), "显式 null = 清空设备名");
        // 类型错 → -32602
        for bad in [
            json!({"allow_remote_delete": "yes"}),
            json!({"trusted_roots": "C:\\a"}),
            json!({"trusted_roots": [1, 2]}),
            json!({"device_name": 3}),
        ] {
            let e = parse_settings_patch(&bad).unwrap_err();
            assert_eq!(e.code, ERR_INVALID_PARAMS, "类型错应 -32602: {bad}");
        }
    }

    // ---------- 剪切板投影(V4-2 T7;golden 帧同源纯函数) ----------

    /// 文字条目速造(id 随文,store 单测同款)。
    fn clip_text(text: &str, ts: u64, dev: &str) -> ClipEntry {
        ClipEntry {
            id: crate::clipboard::text_entry_id(text),
            is_files: false,
            text: text.to_string(),
            chars: text.chars().count() as u32,
            origin_device: dev.into(),
            last_device: dev.into(),
            last_copied_ms: ts,
            origin_ms: ts,
            ..Default::default()
        }
    }

    /// 条目 JSON 形状(键面/可选键语义;**全文投影** = clipboard.get 臂
    /// 形态):文字条目带 text(完整)、无 truncated_total;文件条目带
    /// truncated_total、text 整键缺省;files 元素恰 {name,size};键名
    /// snake_case(UI/契约面)。serde_json Value 键序字母序,与 contract
    /// golden 同一实现序列化。
    #[test]
    fn clipboard_entry_json_shapes() {
        let t = clip_text("契约 Hello", 42, "dev-a");
        let v = clipboard_entry_json(&t);
        assert_eq!(
            v,
            json!({
                "id": t.id,
                "kind": "text",
                "text": "契约 Hello",
                "chars": 8,
                "files": [],
                "total_size": 0,
                "origin_device": "dev-a",
                "last_device": "dev-a",
                "last_copied_ms": 42,
                "thumbs_n": 0,
            }),
            "文字条目形状(truncated_total 整键缺省): {v}"
        );
        let f = ClipEntry {
            id: "file-id".into(),
            is_files: true,
            text: String::new(), // 文件条目无文字
            chars: 0,
            files: vec![crate::clipboard::ClipFile {
                path: "C:\\x\\a.png".into(),
                name: "a.png".into(),
                size: 9,
                mtime: 5,
            }],
            thumbs: vec![crate::clipboard::ThumbRef { file: "t.jpg".into() }],
            total_size: 9,
            origin_device: "dev-b".into(),
            last_device: "dev-b".into(),
            last_copied_ms: 7,
            origin_ms: 7,
            truncated_total: Some(7),
            is_image: false,
            image_dib: None,
        };
        let v = clipboard_entry_json(&f);
        assert_eq!(
            v,
            json!({
                "id": "file-id",
                "kind": "files",
                "chars": 0,
                "files": [{ "name": "a.png", "size": 9, "path": "C:\\x\\a.png", "is_dir": false }],
                "total_size": 9,
                "origin_device": "dev-b",
                "last_device": "dev-b",
                "last_copied_ms": 7,
                "thumbs_n": 1,
                "truncated_total": 7,
            }),
            "文件条目形状(text 整键缺省): {v}"
        );
    }

    /// list 预览帽(T8 评审裁定,4 KiB 字节面):短文原样无标记键;恰
    /// 4096 字节不截;超帽字符边界切 + text_truncated:true(多字节不劈
    /// ——切点收缩到边界);文件条目整键不受影响;get 投影(全文)不戴帽。
    #[test]
    fn clipboard_list_text_preview_cap() {
        // 短文:list = 全文,无 text_truncated 键
        let short = clip_text("契约 Hello", 42, "dev-a");
        let v = clipboard_entry_list_json(&short);
        assert_eq!(v["text"], json!("契约 Hello"));
        assert!(v.get("text_truncated").is_none(), "未截断整键缺省");
        // 恰帽(4096 ASCII 字节):不截
        let exact = clip_text(&"a".repeat(CLIP_TEXT_PREVIEW_BYTES), 1, "dev-a");
        let v = clipboard_entry_list_json(&exact);
        assert_eq!(v["text"].as_str().map(str::len), Some(CLIP_TEXT_PREVIEW_BYTES));
        assert!(v.get("text_truncated").is_none(), "恰帽不截");
        // 超帽(4097 ASCII):切 4096 + 标记
        let over = clip_text(&"a".repeat(CLIP_TEXT_PREVIEW_BYTES + 1), 1, "dev-a");
        let v = clipboard_entry_list_json(&over);
        assert_eq!(v["text"].as_str().map(str::len), Some(CLIP_TEXT_PREVIEW_BYTES));
        assert_eq!(v["text_truncated"], json!(true));
        // 多字节边界:3 字节汉字排满切点附近——切点必须落在字符边界
        // (4096 = 1365×3 + 1 → 收缩到 4095 = 恰 1365 个整字)
        let mb = "\u{6587}".repeat(2000); // 6000 字节
        let v = clipboard_entry_list_json(&clip_text(&mb, 1, "dev-a"));
        let preview = v["text"].as_str().unwrap();
        assert!(preview.len() < CLIP_TEXT_PREVIEW_BYTES, "切点收缩: {}", preview.len());
        assert_eq!(preview.len() % 3, 0, "整字边界: {}", preview.len());
        assert_eq!(preview, "\u{6587}".repeat(1365), "4095 字节 = 1365 整字");
        assert_eq!(v["text_truncated"], json!(true));
        // get 投影(全文形态)对同条目不截、无标记键
        let g = clipboard_entry_json(&clip_text(&mb, 1, "dev-a"));
        assert_eq!(g["text"].as_str().map(str::len), Some(6000));
        assert!(g.get("text_truncated").is_none());
        // 文件条目:list 投影不进 text 预览面(text 整键缺省保持)
        let f = ClipEntry {
            id: "f".into(),
            is_files: true,
            ..clip_text("ignored", 1, "dev-a")
        };
        let v = clipboard_entry_list_json(&f);
        assert!(v.get("text").is_none());
        assert!(v.get("text_truncated").is_none());
    }

    /// current 投影:每 last_device 恰一条(最新;输入降序时首见即最新,
    /// 平局 id 升序取小者),出序整体降序。
    #[test]
    fn clipboard_project_current_keeps_latest_per_device() {
        let entries = vec![
            clip_text("f", 100, "dev-b"),
            clip_text("a2", 90, "dev-a"), // dev-a 最新
            clip_text("a1", 80, "dev-a"), // dev-a 旧(出局)
            clip_text("b-old", 70, "dev-b"), // dev-b 旧(出局)
            clip_text("c", 70, "dev-c"),  // 平局时刻在列
        ];
        let cards = clipboard_project_current(entries);
        let ids: Vec<String> = cards.iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids.len(), 3, "三设备三卡");
        assert_eq!(ids[0], crate::clipboard::text_entry_id("f"));
        assert_eq!(ids[1], crate::clipboard::text_entry_id("a2"), "dev-a 取最新");
        assert_eq!(ids[2], crate::clipboard::text_entry_id("c"), "dev-c 首见保留");
    }

    /// history 过滤:filter 双臂;q 子串不区分大小写(文字对内容、文件对
    /// 文件名,路径不参与);filter+q 取交;空 q 不过。
    #[test]
    fn clipboard_filter_matrix() {
        let mk_files = |name: &str, ts: u64| ClipEntry {
            id: format!("f-{name}-{ts}"),
            is_files: true,
            files: vec![crate::clipboard::ClipFile {
                path: format!("C:\\deep\\{name}"),
                name: name.into(),
                size: 1,
                mtime: ts as i64,
            }],
            last_copied_ms: ts,
            ..Default::default()
        };
        let entries = vec![
            clip_text("Hello World", 30, "a"),
            clip_text("契约文本", 20, "b"),
            mk_files("照片.PNG", 10),
        ];
        // filter 双臂
        let t = clipboard_filter_entries(entries.clone(), ClipListFilter::Text, "");
        assert_eq!(t.len(), 2);
        let f = clipboard_filter_entries(entries.clone(), ClipListFilter::Files, "");
        assert_eq!(f.len(), 1);
        // q:大写命中小写文本;文件名不区分大小写;路径不参与
        let q = clipboard_filter_entries(entries.clone(), ClipListFilter::All, "HELLO");
        assert_eq!(q.len(), 1);
        let q = clipboard_filter_entries(entries.clone(), ClipListFilter::All, "照片.png");
        assert_eq!(q.len(), 1, "文件名 q 不区分大小写");
        let q = clipboard_filter_entries(entries.clone(), ClipListFilter::All, "deep");
        assert_eq!(q.len(), 0, "路径不参与 q");
        // filter+q 取交
        let q = clipboard_filter_entries(entries.clone(), ClipListFilter::Text, "契约");
        assert_eq!(q.len(), 1);
        let q = clipboard_filter_entries(entries.clone(), ClipListFilter::Files, "契约");
        assert_eq!(q.len(), 0);
    }

    /// list 参数解析矩阵:缺省面(history/all/空 q/0/60);limit 钳帽 200;
    /// 非法字面与类型错 -32602。
    #[test]
    fn clipboard_list_params_parse_matrix() {
        let (tab, filter, q, offset, limit) =
            parse_clip_list_params(&json!({})).unwrap();
        assert_eq!(tab, ClipListTab::History);
        assert_eq!(filter, ClipListFilter::All);
        assert_eq!(q, "");
        assert_eq!((offset, limit), (0, 60));
        let (tab, _, _, _, limit) = parse_clip_list_params(&json!({
            "tab": "current", "filter": "files", "q": "x", "offset": 3, "limit": 500,
        }))
        .unwrap();
        assert_eq!(tab, ClipListTab::Current);
        assert_eq!(limit, 200, "limit 钳帽(不报错)");
        for bad in [
            json!({"tab": "最新"}),
            json!({"tab": 1}),
            json!({"filter": "kind"}),
            json!({"q": 1}),
            json!({"offset": -1}),
            json!({"offset": 1.5}),
            json!({"limit": "60"}),
        ] {
            let e = parse_clip_list_params(&bad).unwrap_err();
            assert_eq!(e.code, ERR_INVALID_PARAMS, "应 -32602: {bad}");
        }
    }
}
