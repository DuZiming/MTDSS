//! 守护进程运行时状态:home、会话、设置与生效接收目录。
//!
//! 读路径(hello/status/devices)无锁化透过接口;写路径(Task 4 登录链路)
//! 经内部互斥锁翻转,锁内不做长阻塞操作。在线循环(Task 6)另经 watch 通知
//! 感知登录翻转、维护目录快照与在线标志,status/devices 直读。传输面
//! (Task 7):send RPC 经发送互斥拒绝并发第二传,recv_dir 可更新并持久化,
//! 编排选项由启动时 apply_test_env 一次性注入。

use anyhow::Result;
use mtdss_ipc::EventFrame;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use crate::ctrl::CtrlPool;
use crate::flow::{RecvOpts, SendOpts};
use crate::hub::SignalHub;
use crate::jobs::Jobs;
use crate::roots::{RootGuard, RootSource, RootSpec};
use crate::session::Session;
use crate::settings::Settings;
use crate::taskstore::TaskStore;

/// 事件方法名:登录态翻转成功后广播(logout 幂等成功也发,UI 据此回引导态)。
const EV_LOGIN: &str = "event.login";

/// devices 单飞备忘的新鲜窗口(M4a Task 5):窗口内并发 devices RPC 直接
/// 复用上一次现拉结果——同屏并发扇出折叠为一次 REST;过窗即重拉。取 1s:
/// 目录变更可见性延迟与 UI 并发节奏同级,远小于现拉 5s 超时,单次过窗成
/// 本可忽略。
pub(crate) const DEVICES_MEMO_TTL: std::time::Duration = std::time::Duration::from_secs(1);

/// devices 单飞备忘槽:(落账时刻, 原始目录列表);None = 尚无可用 memo。
/// 列表存 fetch_devices 的原始返回(非投影快照),复用路径以当下在线态
/// 重投影。
type DevicesMemoSlot = Option<(std::time::Instant, Vec<Value>)>;

/// 待登录暂存(单槽:同一时刻只跟踪一次进行中的登录;重复发起覆盖旧记录)。
/// `login.request_code` 记 server/email/ca;verify 落 Approval/Limit 时把
/// 审批会话号/踢选凭据/候选名记回同槽(V3-1 续接 op——submit_code/status/
/// evict——凭凭据查槽,server 与 CA 不必重传,客户端无感);`login.qr_begin`
/// 记扫码会话。任一凭据(email/session_id/enroll_token/qr_token)都能查回。
#[derive(Debug, Clone, Default)]
pub(crate) struct PendingLogin {
    pub(crate) server: String,
    pub(crate) ca: Option<PathBuf>,
    pub(crate) email: Option<String>,
    /// 候选名(ok 投影回显用;request_code/qr_begin/verify 请求自带)。
    pub(crate) name: Option<String>,
    /// 审批会话号(verify → Approval 时记入)。
    pub(crate) session_id: Option<String>,
    /// 踢选凭据(verify → Limit 时记入)。
    pub(crate) enroll_token: Option<String>,
    /// 扫码会话号(qr_begin 时记入)。
    pub(crate) qr_token: Option<String>,
    /// 中间态到期时刻(审批 300s / 踢选凭据 600s / 扫码 120s)。
    pub(crate) expires_at: Option<i64>,
}

/// 更新服务句柄的跨平台别名(Task 11;V4-3 T5 扩桌面三平台):桌面 =
/// 真服务(Arc<UpdateService>,Windows 安装臂 + unix check-only 同一公共
/// 核);mobile = 单元占位(update 模块整体剔除,update.* RPC 在 api 层回
/// UNSUPPORTED_PLATFORM,占位永不被调用)。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) type UpdateSvc = std::sync::Arc<crate::update::UpdateService>;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) type UpdateSvc = ();

/// 守护进程共享状态:IPC 分派层经 `Arc<DaemonState>` 访问。
pub(crate) struct DaemonState {
    /// 设备数据目录(MTDSS_HOME 或 `$HOME/.mtdss`)。
    home: PathBuf,
    /// 已登记会话;None = 未登录。登录/登出写路径经互斥锁翻转。
    session: Mutex<Option<Session>>,
    /// settings.json 内容(读写经互斥锁;set_recv_dir 更新 recv_dir 字段
    /// 并持久化,set_autostart 同理接 autostart 字段,set_update_check/
    /// set_update_install 接 update_* 字段)。
    settings: Mutex<Settings>,
    /// 生效接收目录(RPC set_recv_dir 可更新;常驻接收每轮现读,不捕获一次)。
    recv_dir: Mutex<PathBuf>,
    /// 收件私有暂存区根(v2-P5 T8,spec §5.2;start 一次解析:iOS 注入
    /// `{home}/.mtdss` 或默认 `{home}/inbox-staging`;收件面全经它)。
    inbox_staging: PathBuf,
    /// 收件箱发布面在场(v2-P5 T5b,Ruling J;DaemonOpts 注入,缺省按
    /// 编译目标 android/iOS):哨兵来件的 InboxDestIo 路由资格面。读取点
    /// 在 flow 的常驻接收(unix 门),Windows 编译单元按平台保留 allow
    /// (同 UpdateSvc 先例)。
    #[cfg_attr(not(unix), allow(dead_code))]
    inbox_publish: bool,
    /// 发送互斥:send RPC try_lock,占用即拒(并发第二传 code 2),不排队。
    send_lock: tokio::sync::Mutex<()>,
    /// daemon 启动时由 apply_test_env 一次性注入的发送编排选项
    /// (MTDSS_TEST_* 面收口;send RPC 每次取用)。
    send_opts: SendOpts,
    /// 同上的接收编排选项(常驻接收循环每轮取用)。
    recv_opts: RecvOpts,
    /// 事件广播发送端(与 Daemon/ipc serve 共享同一 channel;send RPC 的
    /// event.send_log 经它广播)。
    events: tokio::sync::broadcast::Sender<EventFrame>,
    /// 待登录暂存(单槽:同一时刻只跟踪一次进行中的登录;重复 request_code
    /// 覆盖旧记录)。
    pending_login: Mutex<Option<PendingLogin>>,
    /// 登录互斥:login.verify 全程(身份生成/加载 → REST → 会话落盘翻转)
    /// 与 logout 串行化。并发 verify 在无 seed 的 home 上各自生成身份会让
    /// 磁盘 identity.seed 与 session.json 分歧(后写者胜),持锁全程闭合。
    /// 用 tokio Mutex:verify 体内有 await,std Mutex 的 guard 不能跨 await。
    login_lock: tokio::sync::Mutex<()>,
    /// 设备目录快照缓存(在线循环维护:连接建立全量 + Presence 增量;
    /// devices RPC 直读,None = 尚无快照)。
    devices: Mutex<Option<Vec<Value>>>,
    /// devices 单飞备忘(1s TTL,DEVICES_MEMO_TTL):并发 devices RPC 在
    /// 锁上排队,队首持锁现拉并落 memo,后来者醒来见新鲜 memo 即复用
    /// (一次 REST 服务整屏并发)。存原始目录列表而非投影快照:复用路径
    /// 以当下在线态重投影(本机条目 online 恒取本地连接态)。失败/超时不
    /// 落 memo(无负缓存,下一调用重试现拉)。tokio Mutex:持锁跨 await,
    /// 现拉撞外层 5s 超时被取消时 guard 随之释放,排队者不死锁。Arc:经
    /// 访问器克隆句柄出借,guard 不借 &self。
    devices_memo: Arc<tokio::sync::Mutex<DevicesMemoSlot>>,
    /// 信令在线标志(status 读;在线循环翻转)。
    online: AtomicBool,
    /// 登录态变更通知:登录/登出翻转时 send,在线循环据此上线/回等。
    /// watch 无丢唤醒问题(send 标记全部接收端,迟到的 changed() 立即返回)。
    login_tx: tokio::sync::watch::Sender<bool>,
    login_rx: tokio::sync::watch::Receiver<bool>,
    /// 信令枢纽:全进程唯一信令连接的代际与公钥缓存(在线循环独占建连,
    /// 发送流/常驻接收经它复用 relay/订阅/STUN 通告)。
    hub: SignalHub,
    /// 控制通道连接池(全进程唯一,构造期建):RPC list/stat/delete/
    /// move/copy 的远端面经它打洞;登出成功路径 reset 清池拆卸(端点随
    /// 条目 drop,连接一并关闭——登出后旧连接/旧打洞会话不得复用)。
    /// 池不反持 state(无 Arc 环),生命周期随 state。直连调优(V3-5:
    /// 15s 心跳保活)随 DaemonOpts.ctrl_tuning 注入(None=默认)。
    ctrl: Arc<CtrlPool>,
    /// 暖传输槽登记簿(V3-5 Stage B T4):接收端暖传输轮 register(按
    /// 设备键单槽)等 TAG_TRANSFER 移交,mux serve 分派 take 移交连接+
    /// 流(rendezvous,语义与生命周期见 mux::XferSlots)。无锁竞争面
    /// (std Mutex 即返,register/take 均不跨 await),随 state 常驻。
    xfer_slots: crate::mux::XferSlots,
    /// 传输打洞编舞计数(V3-5 Stage B T5,口径同 CtrlPool::dial_count 的
    /// 「真打过洞」):`send_round` 打洞尾段入口与接收端 `recv_handshake`
    /// 入口各 +1([`Self::note_xfer_dial`]);暖臂(暖连接复用)与池命中
    /// 不计——计数即「免打洞」验收线的观测面,经
    /// [`crate::Daemon::transfer_dial_count`] 透出。
    xfer_dials: AtomicU64,
    /// 每对端打洞失败记忆(V3-6 T1,spec §4.1):传输轮打洞穷尽/直连成功
    /// 的记账面(armed 阈值 1、TTL 15min 惰性衰减)与活跃中继轮登记(探
    /// 洞豁免/回切轮换判据)。std Mutex 不跨 await,随 state 常驻;语义与
    /// 生命周期见 [`crate::relaymem::PunchMemory`]。
    punch_memory: crate::relaymem::PunchMemory,
    /// 传输作业注册表(M3c Task 6):transfer.* RPC 与驱动任务的控制面。
    /// 作业不经 send 互斥(并发合法);驱动任务自持 state 的 Arc,注册表
    /// 只持句柄,无环。
    jobs: Jobs,
    /// 传输任务记录持久层(v2-P2 Task 4):三类网络作业建卡/翻转/进度
    /// 节流镜像进 `{home}/tasks.json`,transfer.list 以它打底历史面;
    /// `TaskStore::load` 起机整载时已把非终态标 interrupted(重启恢复
    /// 语义,无需额外恢复代码)。
    tasks: Arc<TaskStore>,
    /// 剪切板本地存储(V4-2 T5):内存权威 + 250ms 去抖原子写 + 轮换/
    /// 保险丝 + blob(语义见 clipboard::store)。构造即 `start(home)`
    /// (读镜像入内存 + 拉专属写线程);serve 三臂(T5 digest/fetch/push)
    /// 与 Task 6 sync / Task 7 api / Task 8 capture 共享本单份;shutdown
    /// 走 flush 屏障(见 lib.rs Daemon::shutdown)。
    clipboard: Arc<crate::clipboard::ClipboardStore>,
    /// 剪切板同步 actor(V4-2 T6):连接即对账/在线增量广播/旧端跳过的
    /// 簿记与计数单份(语义见 clipboard::sync)。随 state 常驻(进程内
    /// 单份,双 daemon 测试态各持独立实例互不串扰)。
    clipboard_sync: Arc<crate::clipboard::sync::ClipboardSyncActor>,
    /// 剪切板自动同步引擎(V4-2 R1 重裁定):remembered newest 的进程内
    /// 单份(语义见 clipboard::autosync;不持久化,构造期从 store 播种
    /// 不写)。
    clipboard_autosync: Arc<crate::clipboard::autosync::AutosyncActor>,
    /// 跨端回声抑制记录(R4;进程内,重启即空)。
    clipboard_echo: Arc<crate::clipboard::echo::ClipboardEcho>,
    /// 剪切板 serve 旧端形态注错(V4-2 T6 e2e 专用,生产恒 false):
    /// 置位即剪切板三臂回「缺 body INTERNAL」单帧(旧端线上形态),
    /// sync 跳过集的实机断言面;经 doc(hidden) Daemon 缝翻转。
    clipboard_old_peer_fault: AtomicBool,
    /// 剪切板命令通道发送端(V4-2 T7,语义见 clipboard::cmd):确认/
    /// 导入/捕获开关沿的 daemon → clipwin(Task 9)桥。构造期开好
    /// (容量 [`crate::clipboard::CLIP_CMD_CAP`]),api 七臂 best-effort
    /// try_send——无窗在场时命令缓冲/满弃,无害空转。
    clip_cmd_tx: tokio::sync::mpsc::Sender<crate::clipboard::ClipCmd>,
    /// 命令通道接收端单槽(V4-2 T7):Task 9 的 clipwin::start 经
    /// [`Self::clip_cmd_take`] **恰一次**领走(单槽 Mutex<Option<_>>,
    /// 二次 take 即 None)。领走前命令照常缓冲,接线瞬间不丢。
    clip_cmd_rx_slot:
        std::sync::Mutex<Option<tokio::sync::mpsc::Receiver<crate::clipboard::ClipCmd>>>,
    /// 粘贴传输窗口 ack 单槽(V4-2 R3):WM_RENDERFORMAT 远端臂武装
    /// `(entry_id, oneshot::Sender)` 后有界等待,`clipboard.transfer_
    /// window_ack` api 臂恰配 entry_id 才引爆。arm 即置换(新渲染顶掉
    /// 旧槽——迟到的旧窗口 ack 因 entry_id 不配落空),无显式超时清扫
    /// (泵臂超时后 rx 弃置,迟到 ack 的 send 落空无观察面;下一 arm
    /// 重置槽)。见 [`Self::clip_transfer_ack_arm`]。
    clip_transfer_ack:
        std::sync::Mutex<Option<(String, tokio::sync::oneshot::Sender<()>)>>,
    /// 远端直接壳的 claim 单槽(R4i):ArmShellDirect 远端臂在泵里存入
    /// (id + device + 文件清单),键盘钩子 Ctrl+V 用 id 拉起传输窗口,
    /// clipboard.transfer_claim/transfer_start 的 direct 形态从此槽取料
    /// (不经 store)。单槽 = 最新一次远端 arm 胜出;pending 槽被清后
    /// 旧 claim 不可达(钩子不再触发),留在槽内无害。见
    /// [`Self::clip_direct_claim_set`]。
    clip_direct_claim:
        std::sync::Mutex<Option<crate::clipboard::cmd::ClipDirectClaim>>,
    /// 更新服务(M4b Task 11):update.* RPC 的执行体与后台检查循环的状态。
    /// Windows = 真服务;非 Windows 单元占位(见 [`UpdateSvc`])。配置由
    /// Daemon::start 装配(生产 env 推导 / 测试注入),此处只持句柄。
    /// 非 Windows 占位无读取点(消费面全在 Windows),按平台保留 allow。
    #[cfg_attr(not(windows), allow(dead_code))]
    update: UpdateSvc,
    /// 授权根守卫(v2-P5 T2,spec §3):ctrl 浏览/操作与 jobs 发送源的
    /// 路径收口;None 注入 = 直通(桌面默认,行为不变)。V3-4 §4.1 起
    /// **可换**:`RwLock<Arc<RootGuard>>` 读端 clone Arc 出借(与
    /// `ctrl()`/`tasks()` 同共享句柄模式——消费面 `state.guard().check()`
    /// 经 Deref 照旧),`set_roots` 写端整根换入(roots.set 热注册):换
    /// 守卫原子(读端拿旧或新整根,无撕裂面),在途请求持旧 Arc 至用毕
    /// 自弃。读多写少,读锁无争用面。
    guard: RwLock<Arc<RootGuard>>,
    /// 照片图库桥(R7 Ruling P):Some = `/照片图库` 虚拟根路由与 fs.photo_*
    /// 桥事件在场(DaemonOpts::photo_serve,iOS/android 引擎进程注入,bin
    /// 形态恒关);None = 桌面缺省,ctrl/jobs 照片臂整体不进(行为逐字节
    /// 不变)。android 侧权限即数据面,应答器在 App(Kotlin PhotoResponder)。
    photo: Option<Arc<crate::photo::PhotoBridge>>,
    /// 服务桥(V3-4 §4.1 安卓服务桥):任一 bridge 根经 `roots.set` 注册
    /// 即在场;全 fs 根集(或空集直通)→ 撤。共享槽(`Arc<RwLock<..>>`):
    /// ctrl/jobs 消费面与 fdpass 交付面(FdBridgeHandler,构造期一次取槽)
    /// 同一实例;实例跨 roots.set 调用**保持**(在途请求的等待面不因换根
    /// 而断,换根只换守卫的桥根集)。
    serve: Arc<std::sync::RwLock<Option<Arc<crate::serve::ServeBridge>>>>,
    /// 预览独立限流(V4-1 T3):令牌桶三档(浏览>预览>批量传输;语义与
    /// 常量见 preview::limiter)。随 state 常驻(进程内单份;测试态独立
    /// 构造互不串扰)。
    preview: Arc<crate::preview::limiter::PreviewLimiter>,
    /// 预览回环口门(V4-1 T4):句柄注册表 + 惰性起的 127.0.0.1 HTTP
    /// 服务(首枚 preview_open 才 bind;语义见 preview::loopback)。
    /// 随 state 常驻,进程内单例。
    preview_gate: crate::preview::loopback::PreviewGate,
    /// 预览落盘缓存(V4-1 T5):`{home}/preview-tmp` + 全局 4 GiB 磁盘
    /// LRU(office 整取等全文件预览面;语义见 preview::cache)。构造即
    /// 完成缓存目录初始化与记账对账清扫(挂 daemon 启动);在预览豁免
    /// 与本结构的 preview_gate 注册表联动。
    preview_cache: Arc<crate::preview::cache::PreviewDiskCache>,
    /// 源端缩略图缓存(V4-1 T7):`{home}/thumb-tmp` + 全局 512 MiB 磁盘
    /// LRU(语义见 preview::thumb)。构造即完成目录初始化与对账清扫
    /// (挂 daemon 启动);消费面 = thumb 引擎面(ctrl 应答臂与回环口
    /// /thumb 本机臂共用本结构单份)。
    preview_thumb_cache: Arc<crate::preview::thumb::ThumbCache>,
    /// 源端转码会话管理器(V4-1 T12):rendition 三 op 的源端实现面
    /// (open/segment/cancel + 空闲 60s 回收,语义见 preview::rendition)。
    /// 随 state 常驻(进程内单份);v1 桌面后端缺席 = open 恒回
    /// unsupported,Android/iOS 桥后端 T13/T14 挂入后承载真会话。
    rendition_sessions: Arc<crate::preview::rendition::RenditionSessionMgr>,
}

impl DaemonState {
    /// 从 home 加载 session.json 与 settings.json:两者缺失即取默认
    /// (全新 home = 未登录 + 默认设置),存在但损坏则硬错误。编排选项、
    /// 事件广播发送端、更新服务与授权根集由 Daemon::start 构造后传入。
    #[allow(clippy::too_many_arguments)] // 装配面一次性注入(jobs start_* 同款口径)
    pub(crate) fn load(
        home: &Path,
        recv_dir: PathBuf,
        authorized_roots: Option<Vec<PathBuf>>,
        inbox_staging: PathBuf,
        inbox_publish: bool,
        photo_serve: bool,
        send_opts: SendOpts,
        recv_opts: RecvOpts,
        ctrl_tuning: mtdss_core::transport::endpoint::TransportTuning,
        events: tokio::sync::broadcast::Sender<EventFrame>,
        update: UpdateSvc,
    ) -> Result<Self> {
        let session = if home.join("session.json").exists() {
            Some(Session::load(home)?)
        } else {
            None
        };
        let settings = Settings::load(home)?;
        let logged_in = session.is_some();
        let (login_tx, login_rx) = tokio::sync::watch::channel(logged_in);
        // 先整载任务记录再构造注册表:Jobs 的 id 计数器从持久层水位播种
        // (持久字段 ∪ 记录推导,v3p6 §5.1-4——重启后新会话不复用已持久
        // 化的 id,评审 Important + Review Focus 4)。
        let tasks = Arc::new(TaskStore::load(home));
        // 剪切板存储随 state 常驻(V4-2 T5):start 读镜像入内存 + 拉专属
        // 写线程(损坏从空重开自愈走对端对账,不拦 daemon 启动)。
        let clipboard = crate::clipboard::ClipboardStore::start(home);
        // 自动同步引擎(V4-2 R1):构造期播种 store 现行 newest(不写——
        // 重启不倒写系统剪切板,首个真变更按边沿出手)。
        let clipboard_autosync = Arc::new(crate::clipboard::autosync::AutosyncActor::new());
        let clipboard_echo = Arc::new(crate::clipboard::echo::ClipboardEcho::new());
        clipboard_autosync.seed(clipboard.newest().map(|e| e.id.clone()));
        // 命令通道缝(V4-2 T7):构造期开好,发送端进 state、接收端收单槽
        // 等 Task 9 的 clipwin 领走(无窗在场时七臂命令缓冲/满弃,无害)。
        let (clip_cmd_tx, clip_cmd_rx) =
            tokio::sync::mpsc::channel(crate::clipboard::CLIP_CMD_CAP);
        // jobs 注册表持有 events 克隆(bridge 源解析器 fs.request_source
        // 的广播出口,v2-P3 T4)——先克隆再进结构体(events 字段随后搬移)
        let jobs = Jobs::new(&tasks, events.clone(), home);
        // 照片桥(R7):启用即随状态常驻(等待面/缓存在内存;桥不可用由
        // 每次请求的应答窗自然呈现,无连接态)——events 先克隆再进结构体。
        let photo = photo_serve.then(|| Arc::new(crate::photo::PhotoBridge::new(events.clone())));
        // 预览回环口门(V4-1 T4)先造,落盘缓存(V4-1 T5)挂其注册表
        // (在预览豁免联动);缓存构造即完成 preview-tmp 目录初始化与
        // 记账对账清扫(daemon 启动语义,preview::cache 模块注)。缓存
        // 随后注入回环门(T6 /jpeg 转码结果面;首枚 preview_open 前必已
        // 注入——preview_open 走本 state,装配完成前不可达)。
        let preview_gate = crate::preview::loopback::PreviewGate::new();
        let preview_cache = Arc::new(crate::preview::cache::PreviewDiskCache::new(
            home,
            preview_gate.registry(),
        ));
        preview_gate.set_disk_cache(Arc::clone(&preview_cache));
        let preview_thumb_cache = Arc::new(crate::preview::thumb::ThumbCache::new(home));
        let rendition_sessions =
            Arc::new(crate::preview::rendition::RenditionSessionMgr::new());
        Ok(Self {
            home: home.to_path_buf(),
            session: Mutex::new(session),
            settings: Mutex::new(settings),
            recv_dir: Mutex::new(recv_dir),
            inbox_staging,
            inbox_publish,
            send_lock: tokio::sync::Mutex::new(()),
            send_opts,
            recv_opts,
            events,
            pending_login: Mutex::new(None),
            login_lock: tokio::sync::Mutex::new(()),
            devices: Mutex::new(None),
            devices_memo: Arc::new(tokio::sync::Mutex::new(None)),
            online: AtomicBool::new(false),
            login_tx,
            login_rx,
            hub: SignalHub::new(),
            ctrl: Arc::new(CtrlPool::new(ctrl_tuning)),
            xfer_slots: Default::default(),
            xfer_dials: AtomicU64::new(0),
            punch_memory: Default::default(),
            jobs,
            tasks,
            clipboard,
            clipboard_sync: Arc::new(crate::clipboard::sync::ClipboardSyncActor::new()),
            clipboard_autosync,
            clipboard_echo,
            clipboard_old_peer_fault: AtomicBool::new(false),
            clip_cmd_tx,
            clip_cmd_rx_slot: std::sync::Mutex::new(Some(clip_cmd_rx)),
            clip_transfer_ack: std::sync::Mutex::new(None),
            clip_direct_claim: std::sync::Mutex::new(None),
            update,
            guard: RwLock::new(Arc::new(RootGuard::new(authorized_roots))),
            photo,
            serve: Arc::new(std::sync::RwLock::new(None)),
            preview: Arc::new(crate::preview::limiter::PreviewLimiter::new()),
            preview_gate,
            preview_cache,
            preview_thumb_cache,
            rendition_sessions,
        })
    }

    /// 是否已登录(session.json 存在且解析成功)。
    pub(crate) fn logged_in(&self) -> bool {
        self.session.lock().unwrap().is_some()
    }

    /// 已登记会话副本;None = 未登录。
    pub(crate) fn session(&self) -> Option<Session> {
        self.session.lock().unwrap().clone()
    }

    /// 生效接收目录。
    pub(crate) fn recv_dir(&self) -> PathBuf {
        self.recv_dir.lock().unwrap().clone()
    }

    /// 收件私有暂存区根(v2-P5 T8):收件目的地/发布协调器/清除回收/
    /// 重发分区的统一磁盘面。
    pub(crate) fn inbox_staging(&self) -> PathBuf {
        self.inbox_staging.clone()
    }

    /// 收件箱发布面在场(v2-P5 T5b,Ruling J):哨兵来件是否路由
    /// InboxDestIo(mobile 形态);false = unix 桌面,哨兵按非法回退
    /// 默认收件目录(与 Windows 同语义)。
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn inbox_publish(&self) -> bool {
        self.inbox_publish
    }

    /// 授权根守卫(v2-P5 T2):ctrl 面(handle_ctrl_request)与 jobs 面
    /// (start_upload_internal 的 Paths 源)经它收口本机路径;未配置直通。
    /// V3-4 §4.1 起返回 Arc 快照句柄(守卫可换:roots.set 换入新守卫后,
    /// 在途旧句柄用毕即弃,check 语义不受后换影响)。
    pub(crate) fn guard(&self) -> Arc<RootGuard> {
        self.guard.read().unwrap().clone()
    }

    /// roots.set 热注册(V3-4 §4.1):spec 集整根重建守卫并原子换入;
    /// 显式空集 = 直通 None,非空集全非法被丢 = 零根启用(全面拒绝,
    /// fail-closed,见 [`RootGuard::from_specs`])。桥根登记即守卫条目
    /// 本身(source=Bridge 的 vpath 前缀判定);任一 bridge 根在场 → 服务
    /// 桥(§4.1 桥面)在场(实例保持,见 `serve` 字段注),全 fs 根集 →
    /// 撤桥。桥先于守卫落位:守卫放行桥路径时桥必已在。
    pub(crate) fn set_roots(&self, specs: Vec<RootSpec>) {
        let has_bridge = specs.iter().any(|s| s.source == RootSource::Bridge);
        if has_bridge {
            let mut slot = self.serve.write().unwrap();
            if slot.is_none() {
                *slot = Some(Arc::new(crate::serve::ServeBridge::new(self.events.clone())));
            }
        } else {
            *self.serve.write().unwrap() = None;
        }
        let swapped = Arc::new(RootGuard::from_specs(specs));
        *self.guard.write().unwrap() = swapped;
    }

    /// 照片图库桥(R7):Some = `/照片图库` 虚拟根路由在场(ctrl 列根/
    /// stat/list 臂、jobs 照片源解析、fdpass 0x06/0x07 交付);None =
    /// 桌面/Android(照片臂整体不进,行为不变)。
    pub(crate) fn photo(&self) -> Option<Arc<crate::photo::PhotoBridge>> {
        self.photo.clone()
    }

    /// 服务桥(V3-4 §4.1):Some = bridge vpath 的 list/stat/delete/download
    /// 源解析与 fs.serve_* 事件桥在场(ctrl 列根探针/List/Stat/Delete 臂、
    /// jobs 服务源解析、fdpass 0x08/0x09/0x0A 交付);None = 无 bridge 根
    /// 注册(桥臂整体不进,行为不变)。
    pub(crate) fn serve(&self) -> Option<Arc<crate::serve::ServeBridge>> {
        self.serve.read().unwrap().clone()
    }

    /// 服务桥共享槽(fdpass 交付面取用:roots.set 运行时建桥,FdBridgeHandler
    /// 构造期一次取槽、逐消息现读——桥的热注册对交付面透明)。
    #[cfg_attr(not(unix), allow(dead_code))] // 消费面 = fdpass 装配(unix 门;同 photo 先例)
    pub(crate) fn serve_slot(
        &self,
    ) -> Arc<std::sync::RwLock<Option<Arc<crate::serve::ServeBridge>>>> {
        self.serve.clone()
    }

    /// 预览独立限流句柄(V4-1 T3;消费面 = preview::read_range_reply 的
    /// 读源令牌面)。
    pub(crate) fn preview_limiter(&self) -> Arc<crate::preview::limiter::PreviewLimiter> {
        Arc::clone(&self.preview)
    }

    /// 预览回环口门(V4-1 T4;消费面 = api 的 preview_open/preview_close
    /// IPC 面:注册表开/关句柄,惰性起服务取 port/token)。
    pub(crate) fn preview_gate(&self) -> &crate::preview::loopback::PreviewGate {
        &self.preview_gate
    }

    /// 预览落盘缓存句柄(V4-1 T5;消费面 = T6/T15/T17/T18 的整取与段缓
    /// 存面,本波后续任务挂入;目录初始化已随本构造完成)。
    // 非测试构建暂无读取点(消费面后续任务挂入),沿 update 占位同款
    // 「按需保留 allow」口径。
    #[allow(dead_code)]
    pub(crate) fn preview_cache(&self) -> Arc<crate::preview::cache::PreviewDiskCache> {
        Arc::clone(&self.preview_cache)
    }

    /// 源端缩略图缓存句柄(V4-1 T7;消费面 = thumb 引擎面——ctrl 应答
    /// 臂与回环口 /thumb 本机臂;目录初始化已随本构造完成)。
    pub(crate) fn preview_thumb_cache(&self) -> Arc<crate::preview::thumb::ThumbCache> {
        Arc::clone(&self.preview_thumb_cache)
    }

    /// 源端转码会话管理器句柄(V4-1 T12;消费面 = rendition 三 op 的
    /// ctrl 应答臂 + daemon 启动的清扫 ticker 与收口回收)。
    pub(crate) fn rendition_sessions(
        &self,
    ) -> Arc<crate::preview::rendition::RenditionSessionMgr> {
        Arc::clone(&self.rendition_sessions)
    }

    /// 更新接收目录:先以更新副本落盘,成功后才翻转内存(settings 与
    /// recv_dir 一起换)——落盘失败即整体 Err,内存两处均不动,真正消除
    /// 「内存已改、磁盘仍旧值」的半程态(旧实现先换内存后落盘,注释却声称
    /// 一致,实为相反;写序硬化即修此)。常驻接收每轮现读目录,下一来件
    /// 自然用新目录(单连接收敛后无重启通知机制)。
    pub(crate) fn set_recv_dir(&self, dir: PathBuf) -> Result<()> {
        {
            let mut guard = self.settings.lock().unwrap();
            let updated = {
                let mut u = guard.clone();
                u.recv_dir = Some(dir.to_string_lossy().into_owned());
                u
            };
            // 落盘失败:Err 直接出栈,guard 所指内存未翻转
            updated.save(&self.home)?;
            *guard = updated;
        }
        let mut guard = self.recv_dir.lock().unwrap();
        *guard = dir;
        Ok(())
    }

    /// 当前开机自启设置(settings 为权威;Windows 上 set 成功后注册表同步)。
    pub(crate) fn autostart(&self) -> bool {
        self.settings.lock().unwrap().autostart
    }

    /// 设置开机自启:先落注册表(Windows;失败即整体回退,设置不动),
    /// 再更新 settings 并持久化。RPC `autostart.set` 与托盘「开机自启」
    /// 勾选共用此路径,语义完全一致。
    pub(crate) fn set_autostart(&self, enabled: bool) -> Result<()> {
        crate::api::registry_set_autostart(enabled)?;
        {
            let mut settings = self.settings.lock().unwrap();
            settings.autostart = enabled;
            settings.save(&self.home)?;
        }
        Ok(())
    }

    /// 当前更新自动检查开关(D8 默认开;settings 为权威)。
    pub(crate) fn update_auto_check(&self) -> bool {
        self.settings.lock().unwrap().update_auto_check
    }

    /// 当前更新自动安装开关(D8 默认关;仅在 auto_check 开启时有意义)。
    pub(crate) fn update_auto_install(&self) -> bool {
        self.settings.lock().unwrap().update_auto_install
    }

    /// 设置快照(V3-4 §5 设置面 settings.get 投影源;克隆即出,锁外零持有)。
    pub(crate) fn settings_snapshot(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// 设置面五字段更新(settings.set):先落盘后翻内存(set_recv_dir
    /// 同款写序——落盘失败整体 Err,内存不动,不留半程态)。信任段的
    /// 热生效不在本方法(切换走 roots.set 热注册,ui 侧装配载荷)。
    pub(crate) fn update_settings(&self, next: Settings) -> Result<()> {
        let mut guard = self.settings.lock().unwrap();
        next.save(&self.home)?;
        *guard = next;
        Ok(())
    }

    /// 设置更新自动检查:仅持久化(set_autostart 的注册表面在此不涉及)。
    /// D4 父子耦合收口在 daemon 一处:关闭检查连带强制 auto_install=false
    /// ——内存与磁盘一次落定,不留「检查已关、安装仍开」的半程态。
    pub(crate) fn set_update_check(&self, enabled: bool) -> Result<()> {
        let mut settings = self.settings.lock().unwrap();
        settings.update_auto_check = enabled;
        if !enabled {
            settings.update_auto_install = false;
        }
        settings.save(&self.home)?;
        Ok(())
    }

    /// 设置更新自动安装:仅持久化。耦合方向单向(关检查 ⇒ 关安装),开启
    /// 安装不反向拉起检查——UI 只在检查开启时暴露该开关,RPC 面的矛盾组合
    /// 由 api 层先拒(update.prefs.set)。unix check-only(V4-3 B 档,
    /// spec §8:无应用内安装面)= 幂等 no-op + warn(不落盘不生效,RPC
    /// 不 Err——设置面单一消费面;托盘 unix 菜单本就无此项)。
    pub(crate) fn set_update_install(&self, enabled: bool) -> Result<()> {
        // 运行时门(cfg! 不触发 unreachable_code;mobile 编译单元整块剔除)
        #[cfg(unix)]
        if !cfg!(any(target_os = "android", target_os = "ios")) {
            tracing::warn!(enabled, "unix 平台无应用内安装面,auto_install 偏好按 no-op 忽略");
            return Ok(());
        }
        let mut settings = self.settings.lock().unwrap();
        settings.update_auto_install = enabled;
        settings.save(&self.home)?;
        Ok(())
    }

    /// 剪切板自动捕获开关(V4-2;R1 重裁定默认开)。
    pub(crate) fn clipboard_capture(&self) -> bool {
        self.settings.lock().unwrap().clipboard_capture
    }

    /// 设置剪切板自动捕获:仅持久化(先翻内存后落盘,set_update_install
    /// 同款写序——落盘失败内存已翻,读面即时生效;开关可重入,重启读盘
    /// 回旧值,无危害半程态)。监听挂/摘的 clipwin 通知不在本方法——api
    /// 臂与托盘在成功返回后沿命令通道发 Listen(纯持久化失败即不发,开
    /// 关与监听不劈叉)。
    pub(crate) fn set_clipboard_capture(&self, enabled: bool) -> Result<()> {
        let mut settings = self.settings.lock().unwrap();
        settings.clipboard_capture = enabled;
        settings.save(&self.home)?;
        Ok(())
    }

    /// 剪切板自动同步系统剪切板开关(V4-2 R1 新增,默认关)。
    pub(crate) fn clipboard_sync_to_system(&self) -> bool {
        self.settings.lock().unwrap().clipboard_sync_to_system
    }

    /// 设置剪切板自动同步:仅持久化(set_clipboard_capture 同款写序)。
    /// 引擎逐变更读本权威值(autosync::note_store_change),无需通知面。
    pub(crate) fn set_clipboard_sync_to_system(&self, enabled: bool) -> Result<()> {
        let mut settings = self.settings.lock().unwrap();
        settings.clipboard_sync_to_system = enabled;
        settings.save(&self.home)?;
        Ok(())
    }

    /// 自动同步引擎句柄克隆(R1;note_store_change 内部经 state 直取,
    /// 本出借面 = 测试播种/断言)。
    pub(crate) fn clipboard_autosync(
        &self,
    ) -> Arc<crate::clipboard::autosync::AutosyncActor> {
        self.clipboard_autosync.clone()
    }

    /// 跨端回声抑制记录访问器(R4)。
    pub(crate) fn clipboard_echo(&self) -> Arc<crate::clipboard::echo::ClipboardEcho> {
        self.clipboard_echo.clone()
    }

    /// 剪切板命令通道 best-effort 发送(V4-2 T7;语义见 clipboard::cmd):
    /// 满即弃 + debug 留痕(clipwin 滞塞不回压 IPC 面);接收端已被领走且
    /// 弃(窗亡)同路径。无窗在场时命令照常缓冲(Task 9 接线瞬间不丢)。
    pub(crate) fn clip_cmd_send(&self, cmd: crate::clipboard::ClipCmd) {
        if let Err(err) = self.clip_cmd_tx.try_send(cmd) {
            tracing::debug!(%err, "clipwin 命令未送达(通道满或窗亡;无害,Task 9 接线后自愈)");
        }
    }

    /// 领走命令通道接收端(V4-2 T7):Task 9 的 clipwin::start 启动时调,
    /// **恰一次**——单槽 take,二次调用即 None(多窗/误重入 claim 幂等面;
    /// 未领走期间命令照常在通道缓冲,接线瞬间不丢)。
    #[allow(dead_code)] // 消费面 = clipwin::start(Task 9);本任务留缝
    pub(crate) fn clip_cmd_take(
        &self,
    ) -> Option<tokio::sync::mpsc::Receiver<crate::clipboard::ClipCmd>> {
        self.clip_cmd_rx_slot.lock().unwrap().take()
    }

    /// 武装粘贴传输窗口 ack 等待(V4-2 R3;消费面 = clipwin 泵臂,仅
    /// Windows):WM_RENDERFORMAT 远端臂在唤起 ui 前调,拿接收端后
    /// block_on 有界等待;槽是**替换式**——新渲染武装即顶掉旧槽,迟到的
    /// 旧窗口 ack 因 entry_id 不配落空(见 [`Self::clip_transfer_ack_
    /// resolve`])。超时臂走 [`Self::clip_transfer_ack_disarm`] 显式拆槽。
    #[cfg_attr(not(windows), allow(dead_code))]
    /// 存入远端直接壳 claim(R4i):生成 `direct-<millis>-<seq>` id 并
    /// 整槽置换,返回 id(泵的 ArmShellDirect 远端臂调用;pending 槽携
    /// 此 id,键盘钩子据此拉起传输窗口)。seq 计数兜底同毫秒多臂。
    pub(crate) fn clip_direct_claim_set(
        &self,
        device: String,
        files: Vec<crate::clipboard::cmd::ClipShellFile>,
    ) -> String {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let id = format!("direct-{ms}-{n}");
        *self.clip_direct_claim.lock().unwrap() =
            Some(crate::clipboard::cmd::ClipDirectClaim {
                id: id.clone(),
                device,
                files,
            });
        id
    }

    /// 取远端直接壳 claim(R4i):id 恰配才 Some(clipboard.transfer_
    /// claim/transfer_start 的 direct 取料臂;陈旧 id = None 走条目 miss
    /// 口径)。
    pub(crate) fn clip_direct_claim_get(
        &self,
        id: &str,
    ) -> Option<crate::clipboard::cmd::ClipDirectClaim> {
        self.clip_direct_claim
            .lock()
            .unwrap()
            .clone()
            .filter(|c| c.id == id)
    }

    #[cfg_attr(not(windows), allow(dead_code))] // 消费面 = clipwin 渲染臂(仅 Windows)
    pub(crate) fn clip_transfer_ack_arm(&self, entry_id: &str) -> tokio::sync::oneshot::Receiver<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        *self.clip_transfer_ack.lock().unwrap() = Some((entry_id.to_string(), tx));
        rx
    }

    /// 解除 ack 等待(`clipboard.transfer_window_ack` api 臂):entry_id
    /// 恰配才引爆 oneshot(真窗口的 ack);不配(陈旧窗口迟到 ack)或槽
    /// 空即 false。调用方不区分——ack RPC 恒 `{ok:true}`,不配只是无观察
    /// 面的空转(泵臂有自己的超时收口,迟到的 ack 没有额外语义)。
    pub(crate) fn clip_transfer_ack_resolve(&self, entry_id: &str) -> bool {
        let mut slot = self.clip_transfer_ack.lock().unwrap();
        let matched = slot.as_ref().map(|(id, _)| id == entry_id).unwrap_or(false);
        if matched {
            let (_, tx) = slot.take().expect("恰配分支槽必在");
            // rx 已弃置(超时臂先走)时 send Err:ack 无观察面,静默
            let _ = tx.send(());
        }
        matched
    }

    /// 超时拆槽(V4-2 R3;消费面 = clipwin 泵臂):泵臂等 ack 超时后调
    /// ——entry_id 恰配才拆(不拆新渲染的武装,并发纪律与 resolve 同一
    /// 判配面),弃置 sender(迟到 ack 的 send 落空)。
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn clip_transfer_ack_disarm(&self, entry_id: &str) -> bool {
        let mut slot = self.clip_transfer_ack.lock().unwrap();
        let matched = slot.as_ref().map(|(id, _)| id == entry_id).unwrap_or(false);
        if matched {
            *slot = None;
        }
        matched
    }

    /// 尝试获取发送互斥;占用返回 None(send RPC 据此立即回 code 2,不排队)。
    pub(crate) fn try_send_permit(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        self.send_lock.try_lock().ok()
    }

    /// 发送编排选项(启动时注入,Copy 取用)。
    pub(crate) fn send_opts(&self) -> SendOpts {
        self.send_opts
    }

    /// 接收编排选项(启动时注入,常驻接收每轮取用)。
    pub(crate) fn recv_opts(&self) -> RecvOpts {
        self.recv_opts
    }

    /// 事件广播发送端副本(send RPC 的 event.send_log 经它广播)。
    pub(crate) fn events(&self) -> tokio::sync::broadcast::Sender<EventFrame> {
        self.events.clone()
    }

    /// 信令枢纽(发送流/常驻接收经它复用在线循环的唯一连接代际)。
    pub(crate) fn hub(&self) -> &SignalHub {
        &self.hub
    }

    /// 控制通道连接池(全局唯一实例;ApiDispatcher 与登出拆卸共用)。
    pub(crate) fn ctrl(&self) -> Arc<CtrlPool> {
        self.ctrl.clone()
    }

    /// 暖传输槽登记簿(V3-5 Stage B T4):接收端常驻循环的暖轮 register
    /// 等 TAG_TRANSFER 移交,mux serve 分派臂 take 移交(语义与生命周期
    /// 见 [`crate::mux::XferSlots`])。
    pub(crate) fn xfer_slots(&self) -> &crate::mux::XferSlots {
        &self.xfer_slots
    }

    /// 传输打洞计数 +1(V3-5 Stage B T5,见字段注)。计数点:`send_round`
    /// 打洞尾段入口与接收端 `recv_handshake` 入口——暖臂/池命中不经此。
    pub(crate) fn note_xfer_dial(&self) {
        self.xfer_dials.fetch_add(1, Ordering::Relaxed);
    }

    /// 传输打洞计数读取([`crate::Daemon::transfer_dial_count`] 透传;测试
    /// 直驱面后端)。
    pub(crate) fn xfer_dial_count(&self) -> u64 {
        self.xfer_dials.load(Ordering::Relaxed)
    }

    /// 每对端打洞失败记忆表(V3-6 T1):fallback 单缝的 armed 消费已接线
    /// (V3-6 T6:传输面两调用点传 `Some(&state.punch_memory())`,armed 跳
    /// 段/记账/45s 等推窗);探洞豁免/回切轮换已接线(V3-6 T9:warm 退避
    /// 钳制 + 回切轮换 + flow 两轮守卫登记,语义与生命周期见
    /// [`crate::relaymem::PunchMemory`])。
    pub(crate) fn punch_memory(&self) -> &crate::relaymem::PunchMemory {
        &self.punch_memory
    }

    /// 传输作业注册表(transfer.* RPC 面;驱动任务经它 spawn/取消)。
    pub(crate) fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// 传输任务记录持久层(v2-P2 Task 4):建卡点/翻转/进度的落盘镜像,
    /// transfer.list 打底历史面。克隆 Arc 出借(store 无 &self 借用面)。
    pub(crate) fn tasks(&self) -> Arc<TaskStore> {
        self.tasks.clone()
    }

    /// 剪切板本地存储(V4-2 T5):serve 三臂(digest/fetch/push)与
    /// Task 6 sync / Task 7 api / Task 8 capture 的共享单份。克隆 Arc
    /// 出借(store 无 &self 借用面;同 [`Self::tasks`] 模式)。
    pub(crate) fn clipboard(&self) -> Arc<crate::clipboard::ClipboardStore> {
        self.clipboard.clone()
    }

    /// 剪切板同步 actor(V4-2 T6):sync 面(on_peer_ready/note_dirty/
    /// broadcast_mutation/reconcile)与 serve 旧端注错缝的共享句柄。
    /// 克隆 Arc 出借(同 [`Self::clipboard`] 模式)。
    pub(crate) fn clipboard_sync(&self) -> Arc<crate::clipboard::sync::ClipboardSyncActor> {
        self.clipboard_sync.clone()
    }

    /// 剪切板 serve 旧端形态注错直读(serve 剪切板臂的注错缝;生产恒
    /// false,e2e 经 doc(hidden) 缝翻转)。
    pub(crate) fn clipboard_old_peer_fault(&self) -> bool {
        self.clipboard_old_peer_fault.load(Ordering::SeqCst)
    }

    /// 剪切板 serve 旧端形态注错置位(e2e 注入面后端)。
    pub(crate) fn set_clipboard_old_peer_fault(&self, on: bool) {
        self.clipboard_old_peer_fault.store(on, Ordering::SeqCst);
    }

    /// 更新服务句柄(Task 11;V4-3 T5 扩桌面三平台——后台循环经它 run,
    /// api 层 update.* 臂与托盘「检查更新」经它 check/state/apply;mobile
    /// 无调用方)。
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub(crate) fn update(&self) -> std::sync::Arc<crate::update::UpdateService> {
        self.update.clone()
    }

    /// 设备数据目录副本。
    pub(crate) fn home(&self) -> PathBuf {
        self.home.clone()
    }

    /// 记录待登录(request_code/qr_begin 成功后调用;同槽覆盖)。
    pub(crate) fn set_pending_login(&self, p: PendingLogin) {
        *self.pending_login.lock().unwrap() = Some(p);
    }

    /// 按 email 窥视待登录记录(不移除):verify 失败(如验证码输错)后
    /// 记录保留,同一次 request_code 的记录内可重试正确验证码。
    pub(crate) fn pending_login_for(&self, email: &str) -> Option<PendingLogin> {
        self.pending_lookup(|p| p.email.as_deref() == Some(email))
    }

    /// 按审批会话号查槽(login.submit_code / login.status 续接面)。
    pub(crate) fn pending_by_session(&self, session_id: &str) -> Option<PendingLogin> {
        self.pending_lookup(|p| p.session_id.as_deref() == Some(session_id))
    }

    /// 按踢选凭据查槽(login.evict 续接面)。
    pub(crate) fn pending_by_enroll(&self, enroll_token: &str) -> Option<PendingLogin> {
        self.pending_lookup(|p| p.enroll_token.as_deref() == Some(enroll_token))
    }

    /// 按扫码会话号查槽(login.qr_status 轮询面)。
    pub(crate) fn pending_by_qr(&self, qr_token: &str) -> Option<PendingLogin> {
        self.pending_lookup(|p| p.qr_token.as_deref() == Some(qr_token))
    }

    /// 槽内窥视(谓词匹配,克隆返回)。
    fn pending_lookup(&self, pred: impl Fn(&PendingLogin) -> bool) -> Option<PendingLogin> {
        self.pending_login.lock().unwrap().as_ref().filter(|p| pred(p)).cloned()
    }

    /// 原地修订槽内记录(verify 落 Approval/Limit 时记回续接凭据与候选名)。
    /// 槽空或 email 不符(已被别的登录流覆盖)返回 false——调用方按「没有
    /// 待登录记录」收口。
    pub(crate) fn update_pending_for(&self, email: &str, f: impl FnOnce(&mut PendingLogin)) -> bool {
        let mut slot = self.pending_login.lock().unwrap();
        match slot.as_mut() {
            Some(p) if p.email.as_deref() == Some(email) => {
                f(p);
                true
            }
            _ => false,
        }
    }

    /// 按审批会话号修订槽内记录(login.status 落 Limit 的转场记凭据——
    /// 此时槽以 session_id 为键,不再有 email 匹配)。
    pub(crate) fn update_pending_session(
        &self,
        session_id: &str,
        f: impl FnOnce(&mut PendingLogin),
    ) -> bool {
        let mut slot = self.pending_login.lock().unwrap();
        match slot.as_mut() {
            Some(p) if p.session_id.as_deref() == Some(session_id) => {
                f(p);
                true
            }
            _ => false,
        }
    }

    /// 无条件取走槽(续接 op 收口成功后清理;login.cancel 作废本地续接态)。
    pub(crate) fn take_pending(&self) -> Option<PendingLogin> {
        self.pending_login.lock().unwrap().take()
    }

    /// 登录成功:session.json 落盘 + 内存会话置位(hello/status 随之翻转)。
    /// 落盘失败(磁盘满/权限)则内存不翻转,状态与磁盘保持一致。
    pub(crate) fn login(&self, s: Session) -> Result<()> {
        s.save(&self.home)?;
        *self.session.lock().unwrap() = Some(s);
        // 换账号即弃备忘(M4a 终审 M-3):旧账号目录 memo 复用有 ≤1s 跨账号
        // 陈旧窗口,登录翻转处一并清掉(try_lock 不阻塞,在途现拉例外无害)。
        if let Ok(mut memo) = self.devices_memo.try_lock() {
            *memo = None;
        }
        // 唤醒在线循环上线。send 恒通知(重复值亦然),循环以 logged_in()
        // 为准,伪唤醒无害。
        let _ = self.login_tx.send(true);
        // 翻转成功后广播 event.login(UI 据此全量刷新;失败路径不发)。
        let _ = self.events.send(EventFrame {
            method: EV_LOGIN.into(),
            params: json!({ "logged_in": true }),
        });
        Ok(())
    }

    /// 登出:删 session.json(不存在视为幂等成功)+ 内存会话清空 + ctrl
    /// 连接池拆卸(reset 清池,端点随条目 drop、连接一并关闭——登出后
    /// 旧连接不得复用)+ 唤醒在线循环回等登录态。
    pub(crate) fn logout(&self) -> Result<()> {
        match std::fs::remove_file(self.home.join("session.json")) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        *self.session.lock().unwrap() = None;
        // 登出同样弃备忘(M4a 终审 M-3):会话已清,旧 memo 不得跨账号复用。
        if let Ok(mut memo) = self.devices_memo.try_lock() {
            *memo = None;
        }
        // 池拆卸在会话清空之后、登录通知之前:后续 RPC 的远端面请求会先撞
        // 未登录短路失败,即使有在途请求也只拿到「未登录」,绝不复用旧连接。
        self.ctrl.reset();
        let _ = self.login_tx.send(false);
        // 翻转成功后广播 event.login false(UI 回引导态;幂等登出同样发)。
        let _ = self.events.send(EventFrame {
            method: EV_LOGIN.into(),
            params: json!({ "logged_in": false }),
        });
        Ok(())
    }

    /// 令牌轮换专用(Task 6 在线循环):session.json 落盘 + 内存替换,不动
    /// 登录通知(登录态未变)。全程持会话槽锁与 logout 串行:登出后到达的
    /// 轮换结果不得复活会话(磁盘与内存一致地保持登出)。
    pub(crate) fn update_session(&self, s: Session) -> Result<()> {
        let mut guard = self.session.lock().unwrap();
        if guard.is_none() {
            tracing::info!("令牌轮换结果被丢弃:已登出");
            return Ok(());
        }
        s.save(&self.home)?;
        *guard = Some(s);
        Ok(())
    }

    /// 取登录互斥锁;guard 持有期间,其他 login.verify / login.logout 排队。
    /// verify 必须从身份生成到会话落盘翻转全程持锁,logout 同锁,登录态的
    /// 磁盘与内存翻转因此原子。
    pub(crate) async fn lock_login(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.login_lock.lock().await
    }

    /// 登录态变更通知的接收端(在线循环持有)。
    pub(crate) fn login_watch(&self) -> tokio::sync::watch::Receiver<bool> {
        self.login_rx.clone()
    }

    /// 非终态传输作业计数 watch(Task 13,托盘 tooltip「N 个传输中」数据
    /// 源):建队 +1 / 终态 -1,jobs 注册表内 CountWatch 广播。消费者 =
    /// 桌面托盘线程(V4-3 T3 起三平台)——非桌面编译无消费点,按平台门住。
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn jobs_count_rx(&self) -> tokio::sync::watch::Receiver<usize> {
        self.jobs.count_rx()
    }

    /// 本机 device_id(未登录为 None)。
    pub(crate) fn self_device_id(&self) -> Option<String> {
        self.session
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.device_id.clone())
    }

    /// 当前信令在线标志(status 读)。
    pub(crate) fn online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    /// 置在线并返回是否发生 false→true 转换(真上线,调用方据此只发一次
    /// event.online true)。单连接收敛后在线循环的连接即全进程唯一信令
    /// 连接,接收面订阅枢纽,无需重启通知。
    pub(crate) fn mark_online(&self) -> bool {
        !self.online.swap(true, Ordering::SeqCst)
    }

    /// 置离线并返回是否发生 true→false 转换(真下线;断连退避的重复收尾
    /// 不再重复发 event.online false)。
    pub(crate) fn mark_offline(&self) -> bool {
        self.online.swap(false, Ordering::SeqCst)
    }

    /// devices 单飞备忘句柄(api devices RPC 经它锁内查新/现拉/落 memo;
    /// 克隆 Arc 出借,guard 不借 &self)。
    pub(crate) fn devices_memo(&self) -> Arc<tokio::sync::Mutex<DevicesMemoSlot>> {
        self.devices_memo.clone()
    }

    /// 当前目录快照副本;None = 尚无快照。
    pub(crate) fn devices(&self) -> Option<Vec<Value>> {
        self.devices.lock().unwrap().clone()
    }

    /// 整体替换目录快照(在线循环:连接建立/未知设备的全量刷新时)。
    pub(crate) fn set_devices(&self, list: Vec<Value>) {
        *self.devices.lock().unwrap() = Some(list);
    }

    /// 设备目录快照里的对端显示名(id → 登录名;快照缺席/条目无名/空名 =
    /// None)。flow 通知文案与 jobs 来件卡空名回退的解析单源(两处同观感;
    /// V3-6 §6-6「分享任务名数字」双保险:空名卡不再显 32 hex id 串)。
    pub(crate) fn peer_device_name(&self, device_id: &str) -> Option<String> {
        self.devices()?
            .into_iter()
            .find(|d| d["device_id"].as_str() == Some(device_id))
            .and_then(|d| d.get("name").and_then(Value::as_str).map(str::to_owned))
            .filter(|n| !n.is_empty())
    }

    /// Presence 增量:已知设备就地翻转 online 标志并返回 true;未知设备
    /// (无快照或不在目录)返回 false,调用方走全量刷新补齐。
    pub(crate) fn set_device_online(&self, device_id: &str, online: bool) -> bool {
        let mut guard = self.devices.lock().unwrap();
        let Some(list) = guard.as_mut() else {
            return false;
        };
        match list
            .iter_mut()
            .find(|d| d["device_id"].as_str() == Some(device_id))
        {
            Some(d) => {
                d["online"] = Value::from(online);
                true
            }
            None => false,
        }
    }

    /// 翻转缓存里本机条目的 online 标志(断连保条目置 false,devices RPC
    /// 因此在离线期间仍自洽);无快照或会话已清即无操作。
    pub(crate) fn set_self_online(&self, online: bool) {
        let Some(self_id) = self.self_device_id() else {
            return;
        };
        let mut guard = self.devices.lock().unwrap();
        let Some(list) = guard.as_mut() else {
            return;
        };
        if let Some(d) = list
            .iter_mut()
            .find(|d| d["device_id"].as_str() == Some(self_id.as_str()))
        {
            d["online"] = Value::from(online);
        }
    }

    /// 设备在线查询(V4-3 终审 Important#2 复制离线门读取面):目录快照
    /// 里该设备的 online 标志(写面 = set_device_online presence 增量与
    /// set_devices 全量投影同一存储)。快照缺席/设备不在册/键缺 =
    /// false——无目录即无路由,按离线口径(读面与门判定纯函数同口径)。
    /// 消费面 = clipboard_copy 离线门(linux cfg 臂独占),非 linux 构建
    /// dead-code 豁免(仓库跨平台 cfg 门同款,clipmac 纯面口径)。
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn device_online(&self, device_id: &str) -> bool {
        self.devices()
            .unwrap_or_default()
            .into_iter()
            .find(|d| d["device_id"].as_str() == Some(device_id))
            .and_then(|d| d.get("online").and_then(Value::as_bool))
            .unwrap_or(false)
    }
}
