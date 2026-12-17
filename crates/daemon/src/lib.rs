//! mtdss-daemon:常驻守护进程。
//!
//! `Daemon::start` 在 home 上加载 session/settings,起 mtdss-ipc 服务端
//! (监督循环护航:serve 异常返回即 1s 重拉,见 supervise_serve;hello/
//! status/devices[现拉+缓存回退,Task 7]/login.*/send/set_recv_dir/
//! autostart.*/list/stat/delete/move/copy/transfer.*[upload/download/
//! local_copy/remote_copy,Task 6/7/8])、在线循环(未登录自挂起,登录翻转即上线,维持
//! 信令长连与目录快照广播)、常驻接收循环(登录后拉起,永久等来件;来件
//! 轮按 ConnectRequest 的 job_id 绑定下载作业或落匿名 incoming 卡,进度/
//! 暂停/取消经 RoundHandle 直达,Task 7)、更新后台循环(M4b Task 11/12,
//! 仅 Windows:启动即首查 + 24h 定时,auto_check 门 + auto_install 档 +
//! 通知档,pending_install 的作业终态/定时重试;apply 至 Installing 序列
//! ——标记/事件/等客户端归零/detached spawn/退出请求——并于开机消费更新
//! 标记:等版本「已更新到 X」通知、未完成告警清理、restart-ui 主窗唤回)、
//! ctrl 响应端(控制通道:远端
//! 浏览/操作/编排请求的打洞响应侧,M3b/M3c)、预热器(V3-5 T5:登录/回
//! 前台后对全部在线小 pk 侧设备常驻暖连,presence 补打,断连退避重打 +
//! 冷却,spec §3.1(2))与 fdpass 通道(unix,
//! v2-P3 T4:`{home}/fds.sock` 上 SCM_RIGHTS 的 fd 桥服务端,0x01
//! source_fd 交付 jobs 的 SourceResolver——bridge 形态上传的逐文件
//! fs.request_source 应答面;P4a 起查询通道二合一:0x04 在场查询与 0x05
//! 发布应答交付 DestQueries(收件私有暂存的 final_state 门/发布协调器),
//! v2-P3 的 0x02/0x03 随收件 fd 桥退役;监督循环 1s 重拉自愈);Windows 且未 --no-tray 时
//! 另起专属托盘线程(Task 9,登录态换图标 + 右键菜单:唤起/聚焦主窗
//! (uilaunch)、登录/登出、开机自启与优雅退出,退出请求经 quit_watch
//! 交回调用方与 Ctrl-C 同台 select)。`mtdssd` 二进制(src/main.rs)解析
//! 旗标、初始化日志,起 Daemon 后等待收尾信号。测试注入面:启动时以
//! `|k| std::env::var(k).ok()` 跑 apply_test_env,两侧编排选项收口进
//! state(nat-matrix 等经 mtdssd 进程环境传参)。优雅收尾(fix-wave
//! Defect D):两条用户主动退出路径(托盘「退出」/Ctrl-C)都汇入
//! `Daemon::shutdown`,入口先广播 `event.quit`(已连 UI 随之关窗,不再
//! 留孤儿窗对着死 IPC 端点);崩溃/被杀不经过该入口,不发此帧,UI 保持
//! 既有离线行为。

mod account;
mod api;
// 超级剪切板(V4-2):条目模型与常量(model,纯数据无 IO)汇出面;
// 存储落盘与同步编排归后续任务逐文件挂入本模块。
mod clipboard;
mod ctrl;
// 收件私有暂存目的地(P4a):InboxDestIo(FsDestIo 薄包装)+ 发布协调器
// 的暂存面(发布集/打标/清扫/清除)。v2-P3 的 bridge_dest(fd 桥)已退役。
mod inbox_dest;
// fallback 公开仅为其编排类型与死因映射(relay_e2e/flow_unit 经 doc(hidden)
// 直驱面消费;编排本体 pub(crate),不外泄)。
pub mod fallback;
pub mod flow;
// hub 公开仅为其 RelayEvt 类型(relay_e2e 经 doc(hidden) 直驱面消费;
// SignalHub 本体 pub(crate),不外泄)。
pub mod hub;
mod jobs;
// 池内 mux 直连的标签分派 serve(V3-5 Stage B T3):ctrl 臂走帧原语 +
// preview::handle_ctrl_request_reply 流式分发缝(V4-1 T3;非预览变体在其
// 内落既有 handle_ctrl_request 单帧面),TAG_TRANSFER 臂 T4 接管(先
// warn+drop 占位);挂载点统一在 ctrl::serve_pooled。
mod mux;
// 系统通知(notify.rs):android/ios 剔除(P5 iOS 门禁收敛,设计 §4.1
// 桌面专属模块 cfg 门;notify-rust 走 DBus 桌面总线,mobile 无总线;flow
// 的 event.notify 帧照发)
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod notify;
// 每对端打洞失败记忆(V3-6 T1,spec §4.1):armed 状态机 + 活跃中继轮
// 登记;消费面在 fallback(T6 armed 消费)与 warm(T9 探洞豁免+回切),
// 本任务只落纯模块与 state 接线(无调用点)。
mod relaymem;
pub mod ops;
// 照片图库虚拟根(R7 Ruling P):App 侧照片桥(fs.photo_list/fs.photo_export
// 事件 + fdpass 0x06/0x07 应答)的引擎侧请求方与 /照片图库 虚拟路径面;
// DaemonOpts::photo_serve 门控(仅 iOS 桥 true),桌面/Android None 整臂不进。
mod photo;
// 预览数据面(V4-1 T3):file_read_range 的流式处理器(设备自校验/服务桥
// vpath 导出回退/独立限流/有界通道生产)与 FileSource 抽象(source 子模块
// = trait + std::fs 主路径 + 导出件回退;limiter 子模块 = 浏览>预览>批量
// 传输三档令牌桶)。分发缝 preview::handle_ctrl_request_reply 为 serve 面
// 两臂(裸 serve_pooled / mux TAG_CTRL)统一入口。
mod preview;
// 服务桥(V3-4 §4.1 安卓服务桥,照片桥模式的泛化):App 侧应答器
// (fs.serve_list/fs.serve_export/fs.serve_delete 事件 + fdpass
// 0x08/0x09/0x0A 应答)的引擎侧请求方;roots.set 注册任一 bridge 根即在
// 场(state.serve 槽),无 bridge 根 None 整臂不进。
mod serve;
// 授权根守卫(v2-P5 T2,spec §3 授权目录集的引擎侧正身):ctrl 浏览/
// 操作与 jobs 发送源的路径收口面;桌面 None 直通,行为不变。
mod roots;
pub mod session;
pub mod settings;
mod state;
mod taskstore;
// 预热器(V3-5 Stage A,spec §3.1(2)):登录/回前台批量暖连,presence 补打,
// 断连退避重打 + 冷却;单侧主动由公钥字节序破缺(小者主动)。
mod warm;
// 更新核心(V4-3 T5 拆三平台公共核 + 平台臂):桌面三平台编入
// (Windows 安装臂 + unix check-only,spec §8);mobile 剔除(update.*
// RPC 在 api 层回 UNSUPPORTED_PLATFORM 薄垫片)。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod update;
// 托盘与 ui 唤起:桌面专属模块(设计 §4.1 cfg 门;P5 iOS 门禁收敛,
// mobile 目标整体编译剔除),android/ios 目标整体编译剔除;模块内平台
// 专属件另受逐平台 cfg 门(V4-3 T3 起:Windows win32 泵 / Linux SNI /
// macOS NSStatusItem 三装配,共用纯函数与菜单真源)。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod tray;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod uilaunch;
// unix 开机自启(V4-3 T4):XDG .desktop(Linux,AppImage 抽取稳定路径
// + 版本戳)+ LaunchAgent(macOS)+ 失效清扫。写动作仅 unix 桌面构建且
// 测试构建剔除(副作用不进测试进程);windows 编入只为纯函数面——集成
// 测试 tests/autostart_unix.rs 跨平台消费,pub 外可达故无 dead_code;
// mobile 剔除(移动端无自启面)。
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod autostart_unix;
// 剪切板消息窗(V4-2 T9,仅 Windows):WM_CLIPBOARDUPDATE 自动捕获(
// seq 去重 + 自写防回声)+ Alt+Shift+V 热键拉剪切板页 + CF_HDROP 延迟
// 渲染壳(WM_RENDERFORMAT,Task 10 挂真渲染体)。命令缝消费面:
// state.clip_cmd_take 恰一次领取(Task 7 单槽);启动随托盘同门
// (opts.tray,见 start_inner 注)。
#[cfg(windows)]
mod clipwin;

// clipfuse(V4-3 T7,FUSE 按需挂载;仅 Linux 编入):doc(hidden) 公开仅
// 为门内 e2e(tests/clipfuse_e2e.rs 直驱探测/卸载/自愈面;`pub mod` 为再
// 导出面要求,clipboard 模块私有仍不外泄)。生产消费面 = 剪贴板系统层
// (T8)与 lib.rs 生命周期挂点。
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use clipboard::clipfuse;

use anyhow::{bail, Context, Result};
use mtdss_ipc::{socket_path, Dispatcher, EventFrame, IpcClient};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

use crate::state::DaemonState;

/// android 端 `set_recv_dir` 的业务错误文案(v2-P3 T6:收件箱固定):
/// api.rs 的 android 分支与契约 golden 的 android 变体帧
/// (set_recv_dir.resp.android.json)共用同一常量——桌面 host 上无
/// android daemon 也能逐字节生成变体。`#[doc(hidden)]` 测试直驱面。
#[doc(hidden)]
pub const ANDROID_SET_RECV_DIR_ERR: &str = "安卓端收件箱固定";

/// 更新配置的跨平台别名(Task 11;V4-3 T5 扩桌面三平台):桌面三平台 =
/// 真配置(Windows 安装臂 + unix check-only 同一公共核);mobile = 单元
/// 占位(update 模块整体剔除,update.* RPC 在 api 层回 UNSUPPORTED_
/// PLATFORM,占位不被调用)。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
type UpdateCfg = crate::update::UpdateConfig;
#[cfg(any(target_os = "android", target_os = "ios"))]
type UpdateCfg = ();

/// 守护进程事件广播容量(慢消费者由 ipc 层按连接断开,不拖垮他人)。
const EVENT_CAP: usize = 256;
/// start 返回前等待监听就绪的上限。
const READY_TIMEOUT: Duration = Duration::from_secs(5);
/// 监听就绪轮询间隔。
const READY_POLL: Duration = Duration::from_millis(25);
/// 单次连接尝试上限:interprocess 对 ERROR_PIPE_BUSY 会无界自旋等待,
/// 显式限时防悬挂(命中即按「连不上」处理)。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// 排他启动锁文件名(home 下)。
const LOCK_FILE: &str = "daemon.lock";
/// 锁已存在时确认「陈旧锁」的观察窗:窗内探到活 daemon 即让路,
/// 持续探不到(启动方崩溃残留)才清除重试。须大于典型启动耗时。
const STALE_CONFIRM_WINDOW: Duration = Duration::from_secs(2);
/// 常驻接收任务关停的协作宽限:先发 watch 关停信号给退出窗,超时再 abort
/// 兜底(轮循环在每个 await 点都能感知关停,正常远快于窗)。
const RECV_SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
/// ipc serve 监督循环的重启间隔(异常返回后稍歇再拉,持续失败留诊断刷屏)。
const SERVE_RETRY: Duration = Duration::from_secs(1);
/// 优雅退出事件方法名(fix-wave Defect D):**只**在 [`Daemon::shutdown`]
/// 入口广播——托盘「退出」与 Ctrl-C 是仅有的两个到达该入口的用户主动收尾
/// 路径;崩溃/被杀/panic 不经过它,不发此帧。UI 据此区分「守护进程主动
/// 收摊(随之关窗)」与「异常失联(保持 M3b 离线态)」。
const EV_QUIT: &str = "event.quit";
/// 优雅退出帧的冲刷让渡:`events.send` 只进进程内广播缓冲,推上各连接的
/// 套接字还须 serve 写半工被调度一轮;紧随其后的任务中止不等这个轮转,
/// 给一个有界窗口(100ms,远小于任何 UI 观感)保证已连客户端真的收到帧。
const QUIT_FLUSH_GRACE: Duration = Duration::from_millis(100);

/// 限时连接探测:成功返回 true;失败或超时一律按连不上处理。
async fn try_connect(home: &Path) -> bool {
    tokio::time::timeout(CONNECT_TIMEOUT, IpcClient::connect(home))
        .await
        .map(|r| r.is_ok())
        .unwrap_or(false)
}

/// 窗口期内轮询探活:任一次连上即 true,窗口耗尽仍连不上则 false。
/// 逐次 try_connect 之间让出调度(睡眠),同线程运行时下其他任务
/// (如正在启动的服务端)得以推进。
async fn wait_until_connectable(home: &Path, budget: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + budget;
    loop {
        if try_connect(home).await {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(READY_POLL).await;
    }
}

/// ipc 服务端监督循环:serve 正常永不返回,任何返回(Ok/Err)都是异常——
/// 旧实现 serve 一退 IPC 即永久失联(daemon 活着却连不上,还占着启动锁,
/// 是最坏的半死态)。此处 warn 留痕后 1s 重拉;监听绑定在 serve 内部,
/// 重启即重建。绑定持续失败(名字被占)则每秒重试,刷屏即诊断信息;
/// Daemon::start 的就绪轮询照旧兜门,监督不影响启动判定。
async fn supervise_serve<S, F>(home: PathBuf, make_serve: F)
where
    F: Fn() -> S,
    S: std::future::Future<Output = anyhow::Result<()>>,
{
    loop {
        match make_serve().await {
            Ok(()) => {
                tracing::warn!(home = %home.display(), "ipc serve 异常返回(Ok),{SERVE_RETRY:?} 后重启")
            }
            Err(err) => {
                tracing::warn!(home = %home.display(), error = format!("{err:#}"), "ipc serve 异常退出,{SERVE_RETRY:?} 后重启")
            }
        }
        tokio::time::sleep(SERVE_RETRY).await;
    }
}

/// 锁文件落一行 pid + 启动时间,便于残留锁排障(失败仅忽略)。
fn write_lock_pid_line(mut file: &std::fs::File) {
    use std::io::Write as _;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = writeln!(file, "pid={} started_unix={}", std::process::id(), secs);
}

/// 跨平台排他启动锁:`File::create_new`(O_EXCL)保证同 home 恰好一个
/// 持有者,File 由 Daemon 持有至 shutdown(届时删文件)。
/// 锁已存在时分流:观察窗内探到活 daemon → 报「已在运行」;持续探不到
/// (启动方崩溃残留的陈旧锁)→ 清除后重试一次,再被抢即报「已在运行」。
/// 单发探活会把「正在启动中」误读为「陈旧」,故陈旧判定须经观察窗确认。
async fn acquire_start_lock(home: &Path) -> Result<std::fs::File> {
    let path = home.join(LOCK_FILE);
    std::fs::create_dir_all(home).with_context(|| format!("create dir {}", home.display()))?;
    match std::fs::File::create_new(&path) {
        Ok(file) => {
            write_lock_pid_line(&file);
            Ok(file)
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            if wait_until_connectable(home, STALE_CONFIRM_WINDOW).await {
                bail!("已有守护进程在监听 {}", socket_path(home));
            }
            // 陈旧锁:清除后重试一次(已消失亦无妨);再被并发者抢走则让路
            let _ = std::fs::remove_file(&path);
            match std::fs::File::create_new(&path) {
                Ok(file) => {
                    write_lock_pid_line(&file);
                    Ok(file)
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    bail!("已有守护进程在监听 {}", socket_path(home));
                }
                Err(err) => {
                    Err(err).with_context(|| format!("create {}", path.display()))
                }
            }
        }
        Err(err) => Err(err).with_context(|| format!("create {}", path.display())),
    }
}

/// 守护进程启动选项。
pub struct DaemonOpts {
    /// 接收目录。
    pub recv_dir: PathBuf,
    /// 是否启用系统托盘(Task 9:仅 Windows 生效;--no-tray 或非 Windows
    /// 即无托盘;托盘装配失败不拦启动,降级为无托盘运行并留痕)。
    pub tray: bool,
    /// 授权目录集(v2-P5 T2,spec §3「授权目录集」):Some = 引擎的 ctrl
    /// 浏览/操作与发送源读取只认集内路径(集外一律拒);None = 未配置
    /// (桌面默认)= 守卫直通,行为不变。iOS 形态由 ios-bridge 注入:
    /// 收件箱(App 初始授权,恒在)+ 信任目录(T10 书签解析结果经本面
    /// 扩注入)。
    pub authorized_roots: Option<Vec<PathBuf>>,
    /// 收件暂存区覆盖(v2-P5 T8,spec §5.2):Some = P4a 收件私有暂存用
    /// 此目录(iOS 形态 `{home}/.mtdss`,App 私有隐藏目录——发布目标
    /// Documents 在其外,Files App 全程不可见);None = 默认
    /// `{home}/inbox-staging`(桌面/Android 逐字节不变)。
    pub inbox_staging: Option<PathBuf>,
    /// 收件箱发布面在场(v2-P5 T5b,Ruling J):true = `dir="inbox"` 哨兵
    /// 来件路由 InboxDestIo(私有暂存 + App 发布查询/发布,android/iOS 形态);
    /// false = 哨兵按非法回退默认收件目录(与 Windows 同语义)——unix 桌面
    /// (Linux/macOS)无 App 发布面,走暂存/发布只会查询超时「保存失败」。
    /// 缺省按编译目标:android/iOS = true(移动面),其余 = false。测试注入
    /// 面:host 可跑面钉移动语义(inbox_staging/inbox_layout e2e)与桌面
    /// 回退语义(新 e2e)各显式声明。
    pub inbox_publish: bool,
    /// 照片图库桥(R7 Ruling P):true = `/照片图库` 虚拟根路由与 fs.photo_*
    /// 事件桥在场(App 侧 PhotoResponder 应答;仅 iOS 桥注入);false =
    /// 桌面/Android 缺省,ctrl/jobs 的照片臂整体不进(行为逐字节不变,
    /// /照片图库 路径走授权守卫按集外拒)。
    pub photo_serve: bool,
    /// ctrl 直连调优覆盖(V3-5 值化,测试注入面):None = 默认直连调优
    /// ([`ctrl::ctrl_default_tuning`]:15s 心跳/60s 空闲/MTU 1452);
    /// Some = 整份换值(e2e 进程内直填;真实二进制经 MTDSS_TEST_CTRL_*
    /// env 推导,见 flow)。只作用于 ctrl 直连面——中继路径由 fallback
    /// 整份覆写中继调优(无心跳),不受本注入影响。
    pub ctrl_tuning: Option<mtdss_core::transport::endpoint::TransportTuning>,
}

/// 收件目录默认解析(V3-2 §4,纯函数):文档目录在场 → `文档\MTDSS`
/// (Windows 桌面新默认;目录名恒 MTDSS,不用品牌名);缺失 → 回退
/// `{home}/inbox`(旧默认,不劣化)。仅桌面 default 装配面消费——
/// 已显式设置(--recv-dir / settings.recv_dir)的机器优先级链不经过
/// 本面,老用户落点零漂移;移动端(iOS=Documents 桥注入/Android=inbox
/// 哨兵路由)不消费 recv_dir 语义。
pub(crate) fn resolve_default_recv(documents: Option<PathBuf>, home: &Path) -> PathBuf {
    documents
        .map(|d| d.join("MTDSS"))
        .unwrap_or_else(|| home.join("inbox"))
}

/// 生产入口的接收目录全优先级链(V3-2 §4;final review C1:main.rs 唯一
/// 经此面,不得自拼兜底):`--recv-dir` 显式 > `settings.recv_dir` >
/// `文档\MTDSS`(Windows,文档目录在场时)> `{home}/inbox`(兜底)。
pub fn resolve_recv_dir(
    cli: Option<PathBuf>,
    settings_recv: Option<PathBuf>,
    documents: Option<PathBuf>,
    home: &Path,
) -> PathBuf {
    cli.or(settings_recv)
        .unwrap_or_else(|| resolve_default_recv(documents, home))
}

impl Default for DaemonOpts {
    fn default() -> Self {
        // V3-2 §4:Windows 文档目录(SHGetKnownFolder,dirs::document_dir)
        // 缺失时回退旧默认;非 Windows 维持旧默认(Linux CLI 现状不惊动)。
        #[cfg(windows)]
        let documents = dirs::document_dir();
        #[cfg(not(windows))]
        let documents = None;
        Self {
            recv_dir: resolve_default_recv(documents, &mtdss_ipc::mtdss_home()),
            tray: false,
            authorized_roots: None,
            inbox_staging: None,
            inbox_publish: cfg!(any(target_os = "android", target_os = "ios")),
            photo_serve: false,
            ctrl_tuning: None,
        }
    }
}

/// 守护进程句柄:事件广播与 IPC 服务端任务。
pub struct Daemon {
    /// 推送事件通道(向所有连接广播)。
    pub events: broadcast::Sender<EventFrame>,
    /// IPC 服务端任务句柄(shutdown 时中止并等待收尾)。
    serve_task: JoinHandle<()>,
    /// 在线循环任务句柄(shutdown 时中止;未登录自挂起,登录翻转即上线)。
    online_task: JoinHandle<()>,
    /// ctrl 响应端任务句柄(shutdown 时中止;未登录自挂起,登录后常驻)。
    ctrl_task: JoinHandle<()>,
    /// 预热器任务句柄(V3-5 T5;shutdown 时中止;未登录自挂起,登录后
    /// 常驻对全部在线小 pk 侧设备预热)。
    warm_task: JoinHandle<()>,
    /// 源端转码会话清扫 ticker(V4-1 T12;shutdown 时中止,全会话随
    /// [`Self::shutdown`] 即刻回收——App 侧转码资源随 daemon 退场释放;
    /// 桌面 v1 后端缺席 = 空表空转)。
    rendition_sweeper: JoinHandle<()>,
    /// 更新后台任务句柄(Task 11;V4-3 T5 扩桌面三平台:Windows 全量安装
    /// 臂 / unix check-only 定时自动检查;shutdown 时中止;启动即首查 +
    /// 24h 定时 + Windows 侧 pending_install 的作业终态/定时重试;mobile
    /// 剔除)。
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    update_task: JoinHandle<()>,
    /// 常驻接收任务句柄(shutdown 先发协作信号,宽限后 abort 兜底)。
    recv_task: JoinHandle<()>,
    /// fdpass 服务任务句柄(v2-P3 T4,unix;shutdown 时中止——监听随
    /// 任务释放,在途连接的 actor 线程随对端断连自然收尾)。
    #[cfg(unix)]
    fdpass_task: JoinHandle<()>,
    /// 常驻接收的协作关停信号(shutdown 置 true,轮循环在每个 await 点感知)。
    recv_shutdown: watch::Sender<bool>,
    /// 托盘线程句柄(shutdown 时 stop:置退出标志 + join,图标同线程移除);
    /// 无托盘(--no-tray / 非 Windows / 装配失败)为 None。mobile 整字段
    /// 剔除(设计 §4.1 cfg 门,P5 iOS 收敛同款;无托盘面)。
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    tray: Option<tray::TrayHandle>,
    /// 托盘「退出」请求的接收端(quit_watch 交 main 与 Ctrl-C 同台 select);
    /// 仅托盘在场时 Some。
    quit_rx: Option<watch::Receiver<bool>>,
    /// 设备数据目录(shutdown 时据其删除启动锁)。
    home: PathBuf,
    /// 排他启动锁句柄:持有即占用;shutdown 时随 self 释放并删锁文件。
    _start_lock: std::fs::File,
    /// 共享状态句柄(各任务各持克隆;Daemon 侧留存供中继面 doc(hidden)
    /// 直驱方法取用,字段私有,类型不出 crate)。
    state: Arc<state::DaemonState>,
}

impl Daemon {
    /// 在 `home` 上启动守护进程:先取排他启动锁(并发/重复启动恰好一胜,
    /// 活实例在场即报错),再加载 session/settings(缺失即默认),起 IPC
    /// 服务端、在线循环与常驻接收,并等待监听就绪后才返回。在线循环与
    /// 常驻接收未登录自挂起,已登录(session.json 在场,如重启场景)即
    /// 直接上线/开轮。更新服务(Task 11)以生产配置(env 推导)装配;
    /// 测试注入走 [`Daemon::start_with_update`]。
    pub async fn start(home: &Path, opts: DaemonOpts) -> Result<Daemon> {
        // 桌面三平台 = 生产配置(env 推导);mobile = 单元占位(update 面
        // 整体剔除)。
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let update_cfg = crate::update::UpdateConfig::production();
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let update_cfg = ();
        Self::start_inner(home, opts, update_cfg, false, false).await
    }

    /// 显式携带更新配置启动(Task 11 测试注入面,零 env 依赖;V4-3 T5 起
    /// 桌面三平台可用——unix B 档 e2e `update_btier_e2e.rs` 消费)。生产
    /// 入口 [`Daemon::start`] 以 `UpdateConfig::production()`(env 推导)
    /// 走同一装配;mobile 无 update 面(占位签名保持统一)。
    pub async fn start_with_update(
        home: &Path,
        opts: DaemonOpts,
        update_cfg: UpdateCfg,
    ) -> Result<Daemon> {
        Self::start_inner(home, opts, update_cfg, false, false).await
    }

    /// 中继强制注错启动(v2-P1c T5 测试注入面,零 env 依赖):与
    /// [`Daemon::start`] 同装配,双侧编排选项(send+recv)注入
    /// `fault_force_relay`——经 jobs 面跑真中继传输的 e2e 用例专用(同机
    /// 回环直连必通,不注错测不到中继路径)。
    #[doc(hidden)]
    pub async fn start_with_force_relay(home: &Path, opts: DaemonOpts) -> Result<Daemon> {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let update_cfg = crate::update::UpdateConfig::production();
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let update_cfg = ();
        Self::start_inner(home, opts, update_cfg, true, false).await
    }

    /// 暖传输复用禁用启动(V3-5 Stage B T5 测试注入面,零 env 依赖,沿
    /// [`Daemon::start_with_force_relay`] 先例):与 [`Daemon::start`] 同装配,
    /// send 侧编排选项注入 `fault_disable_warm_xfer`——发送端暖臂整体回退
    /// (ConnectRequest 恒不带 warm_reuse,逐作业打洞);接收端暖臂不受
    /// 影响(暖资格由对端请求位决定)。生产入口等价 env
    /// `MTDSS_TEST_DISABLE_WARM_XFER=1`(apply_test_env 注入路径)。
    #[doc(hidden)]
    pub async fn start_with_warm_xfer_disabled(home: &Path, opts: DaemonOpts) -> Result<Daemon> {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let update_cfg = crate::update::UpdateConfig::production();
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let update_cfg = ();
        Self::start_inner(home, opts, update_cfg, false, true).await
    }

    /// start 的共用装配体(update_cfg:桌面三平台 = 注入/生产配置,mobile =
    /// 单元占位,见 [`UpdateCfg`];force_relay:双侧编排选项的中继强制注
    /// 错;disable_warm_xfer:send 侧编排选项的暖复用禁用,生产恒 false)。
    // 参数 force_relay/disable_warm_xfer 仅测试注入路径消费(下方 force_
    // relay 覆写);mobile 编译单元里 update_cfg 的消费块不存在,绑定永不
    // 被读——mobile 下静默 unused-variables(否则 clippy -D warnings 红,
    // 桌面本机编译不可见;同款口径见下方 allow(unused_mut))。
    #[cfg_attr(any(target_os = "android", target_os = "ios"), allow(unused_variables))]
    async fn start_inner(
        home: &Path,
        opts: DaemonOpts,
        update_cfg: UpdateCfg,
        force_relay: bool,
        disable_warm_xfer: bool,
    ) -> Result<Daemon> {
        // 排他启动锁:探针+spawn 之间的竞速窗口由此闭合(锁在 serve 之前)。
        let start_lock = acquire_start_lock(home).await?;
        // v2-P3 旧收件桥记录布局清扫(P4a 退役面):`{home}/inbox-records`
        // 只在测试机存在(直发未上架无存量用户)——不做迁移(spec §2 非
        // 目标),装新版自然清;尽力而为,失败不拦启动。
        crate::inbox_dest::sweep_legacy_records(home);
        // V3-2 自启值更名迁移(Windows:Run 值名 MTDSS→Synshu,清扫旧名
        // 残留)+ V4-3 T4 unix 臂:自启条目失效清扫(AppImage 被移动/卸载
        // → 删条目+warn)+ 换版重抽稳定路径。两者均 best-effort,失败不拦
        // 启动(见 api::sweep_legacy_autostart_registry)。测试构建门掉
        // (final review minor 8):无快照恢复纪律的系统面副作用不进测试
        // 进程——开发机上跑测试不得真删其自启值/自启条目。(2026-11-05
        // 排查注:本机 e2e 偶红与 sweep 无关——base 提交同机同态复现同败,
        // 环境性。)
        #[cfg(not(test))]
        crate::api::sweep_legacy_autostart_registry();
        // toast AUMID 注册(R4i 通知卡归属面):幂等写 HKCU
        // AppUserModelId(Synshu 名 + 图标);测试构建门掉(注册表副作用
        // 不进测试进程,同 sweep 纪律)。
        #[cfg(all(not(test), not(any(target_os = "android", target_os = "ios"))))]
        crate::notify::ensure_aumid_registered();
        // 测试注入面:MTDSS_TEST_* 旋钮在本进程内一次性读定,两侧编排选项
        // 收口进 state(旧 CLI 的按进程注入由此取代,nat-matrix 把 env 传给
        // mtdssd 子进程即可)。
        let mut send_opts = flow::SendOpts::default();
        let mut recv_opts = flow::RecvOpts::default();
        flow::apply_test_env(&mut send_opts, &mut recv_opts, |k| std::env::var(k).ok());
        if force_relay {
            send_opts.fault_force_relay = true;
            recv_opts.fault_force_relay = true;
        }
        if disable_warm_xfer {
            send_opts.fault_disable_warm_xfer = true;
        }
        let (events, _) = broadcast::channel(EVENT_CAP);
        // 退出请求 watch:托盘「退出」与更新 Installing 收尾(Task 12,
        // 安装器已 spawn)共用一条源;main 在任一翻转即走 `Daemon::shutdown`
        // 全套收尾(event.quit 广播、任务收尾、锁删除)。
        let (quit_tx, quit_rx) = watch::channel(false);
        // 更新服务(Task 11/12;V4-3 T5 扩桌面三平台):配置注入(测试)
        // 或生产 env 推导;携带退出请求发送端(Windows Installing 收尾用;
        // unix check-only 不退场,构造器内即弃)。mobile 为单元占位,不进
        // update 模块依赖图。
        // boot_current(Windows 安装臂):开机标记消费的「当前版本」基准
        // (update_cfg 在下方 move 进 UpdateService,先拷出)。
        #[cfg(windows)]
        let boot_current = update_cfg.current.clone();
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let update_svc = std::sync::Arc::new(crate::update::UpdateService::new(
            update_cfg,
            events.clone(),
            quit_tx.clone(),
        ));
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let update_svc = ();
        let state = Arc::new(DaemonState::load(
            home,
            opts.recv_dir,
            opts.authorized_roots,
            // 暂存区一次解析(iOS 注入或默认派生),此后 state 单一真源。
            opts.inbox_staging
                .unwrap_or_else(|| crate::inbox_dest::staging_dir(home)),
            // 收件箱发布面(v2-P5 T5b Ruling J):android/iOS 缺省 true,
            // 桌面 false(测试注入面,DaemonOpts 显式声明)。
            opts.inbox_publish,
            // 照片桥(R7):仅 iOS 桥注入 true;None = 照片臂整体不进。
            opts.photo_serve,
            send_opts,
            recv_opts,
            // ctrl 直连调优(V3-5):None = 默认(15s 心跳),注入整份换值。
            opts.ctrl_tuning.unwrap_or_else(ctrl::ctrl_default_tuning),
            events.clone(),
            update_svc,
        )?);
        // 回环门挂 state 弱引用(V4-1 T7;/thumb 本机引擎臂与远端 ctrl 转发
        // 臂消费)。load 时 Arc 尚未成形,只能在包装后注入;Weak 防
        // state↔gate↔server 引用环(RemoteFileSource 同款纪律)。
        state.preview_gate().set_state(Arc::downgrade(&state));
        // 连接池随 state 生命周期(state 持有唯一实例;登出拆卸走
        // state.logout 内的 ctrl.reset,API 分派经 state.ctrl() 取共享句柄)。
        let dispatcher: Arc<dyn Dispatcher> =
            Arc::new(api::ApiDispatcher::new(state.clone(), state.ctrl()));
        // 在线循环(信令枢纽):自等登录(未登录挂起在 state 的 watch 通知上),
        // 登录翻转即上线并常驻;独占唯一信令连接,维持目录快照与
        // event.online/event.devices 广播,并把已验签入站信令广播给订阅方。
        let online_task = tokio::spawn(hub::run(state.clone(), events.clone()));
        // ctrl 响应端(控制通道):登录后订枢纽等 CtrlConnect,每条 spawn
        // 会话任务(punch + serve_conn);未登录自挂起(订阅自然等待)。
        let ctrl_task = tokio::spawn(ctrl::responder_loop(state.clone()));
        // 源端转码会话清扫 ticker(V4-1 T12):定期兜底回收空闲会话(懒
        // 回收只在有 rendition op 时触发,长闲窗靠本轮;桌面 v1 后端缺席
        // = 空表空转,Android 后端 V4-1 T13 挂入后承载真会话)。句柄
        // 随 Daemon 收口 abort(语义见 preview::rendition)。
        let rendition_sweeper = state.rendition_sessions().spawn_sweeper();
        // 转码桥后端装配(V4-1 T13/T14;Android/iOS):App 桥(RenditionBridge)
        // 真后端挂入 T12 工厂缝——源端视频转码由端侧管线承担(fs.rendition_open
        // /cancel 事件 + 0x0C 段回告;Android = Kotlin MediaCodec,iOS =
        // AVAssetReader 解 + VideoToolbox 硬编,同一 0x0C 线形)。桌面
        // (Windows/Linux/macOS)不装(platform_backend 恒 None → open 回
        // unsupported → 查看端回退原流+海报);e2e 在桌面 unix 经
        // doc(hidden) 钩子同语装配(install_bridge_rendition_factory)。
        #[cfg(any(target_os = "android", target_os = "ios"))]
        state.rendition_sessions().install_factory(
            crate::preview::rendition::bridge_backend(
                state.jobs().rendition_bridge().clone(),
                crate::preview::rendition::rendition_serve_dir(home),
            ),
        );
        // 预热器(V3-5 T5,spec §3.1(2)):登录/回前台后对全部在线小 pk 侧
        // 设备常驻预热(direct-only 打洞 + 断连退避重打);未登录自挂起。
        let warm_task = tokio::spawn(warm::warmer_loop(state.clone()));
        // 更新后台任务(Task 11,V4-3 T5 扩桌面三平台):启动即首查 + 24h
        // 定时(auto_check 门 + Windows auto_install 档 / unix 通知档 +
        // Windows pending_install 的作业终态/定时重试)。未配置(无公钥)
        // 静默不查。
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let update_task = {
            let svc = state.update();
            tokio::spawn(svc.run(state.clone()))
        };
        // fdpass 通道(v2-P3 T4 起,unix:fd 桥依赖 Unix 域套接字的
        // SCM_RIGHTS;Windows 编译单元整体缺席,bridge 形态的源请求在
        // resolver 占位面直接「不可用」收口):监听 {home}/fds.sock,
        // 0x01 source_fd 分派给 jobs 的 SourceResolver(上行);0x04
        // dest_query 与 0x05 publish_result 分派给 DestQueries(查询通道
        // 二合一,P4a §6.5;v2-P3 的 0x02/0x03 已随收件 fd 桥退役);
        // 0x0D seek_fd 分派给 SeekBridge(V4-1 T8 可 seek fd 源,预览读
        // 面共用)。
        // serve_fdpass 的 accept 循环任何返回都属异常(含瞬时
        // EMFILE——fd 压力下恰是 bridge 场景),监督循环 1s 重拉自愈
        // (supervise_serve 同款口径;重拉重建监听,残留 socket 文件由
        // serve_fdpass bind 前自清)。
        // r70s #2:暂存发布对账环——App IPC 连接恢复(0→1)+ 60s 周期 +
        // 启动 3s 首跑,驱动 [crate::jobs::staging_reconcile](断连丢失
        // 发布事件后的统一自愈;876 件相册滞留暂存实锤)。
        // r70u:**cfg(unix) 块外**——初版误插进仅 unix 的 fdpass 块内,
        // Windows 构建整段死代码被剥(marker 实验:连 marker 常量都不在
        // 二进制里);对账面在所有平台生效(Win 作接收端同样有暂存)。
        {
            let state = state.clone();
            tokio::spawn(async move {
                staging_reconcile_loop(state).await;
            });
        }
        #[cfg(unix)]
        let fdpass_task = {
            let state = state.clone();
            let home = home.to_path_buf();
            tokio::spawn(async move {
                let handler = Arc::new(crate::jobs::FdBridgeHandler::new(
                    state.jobs().source_resolver().clone(),
                    state.jobs().dest_queries().clone(),
                    state.photo(),
                    // 服务桥共享槽(roots.set 运行时建桥;交付面逐消息现读)
                    state.serve_slot(),
                    // seek 源桥(V4-1 T8;0x0D 交付面,preview 读面共用)
                    state.jobs().seek_bridge().clone(),
                    // 缩略图桥(V4-1 T9;0x0B 交付面,thumb 引擎面共用)
                    state.jobs().thumb_bridge().clone(),
                    // 转码控制桥(V4-1 T13;0x0C 交付面,rendition 工厂缝共用)
                    state.jobs().rendition_bridge().clone(),
                ));
                loop {
                    if let Err(err) = mtdss_ipc::fdpass::serve_fdpass(&home, handler.clone()).await {
                        tracing::warn!(error = format!("{err:#}"), home = %home.display(), "fdpass 服务异常退出,1s 后重启");
                    }
                    tokio::time::sleep(SERVE_RETRY).await;
                }
            })
        };
        // 常驻接收:登录翻转即开轮,永久等来件;协作关停信号 + abort 兜底。
        let (recv_shutdown, recv_shutdown_rx) = watch::channel(false);
        let recv_task = tokio::spawn(flow::resident_recv_loop(
            state.clone(),
            recv_shutdown_rx,
        ));


        // FUSE 残留自愈 + 退路门探测(V4-3 T7,spec §6.4;仅 Linux):
        // 崩溃残留的 clipfuse 挂载 fusermount3 -u -z 强卸自愈(T0 spike
        // F3 实证 ~1s 清空,总时有界不拦启动);探测结果 OnceLock 缓存并
        // 留痕(退路门,T8 文件入板消费)。尽力而为,失败仅留痕。
        // 位置=serve 绑定前(V4-3 T12 跟进,ci 实证):fusermount3 在场时
        // 探测耗时数百 ms——原位在 serve 就绪确认后、Daemon::start 返回前,
        // 嵌入宿主(ios-bridge 引擎)的 started 标志尚未置位而 socket 已
        // 服,start→status→stop 快速序列会撞上该窗口(stop 假「未运行」);
        // 先探测后绑定,恢复「start 返回 ⇒ 全量就绪」契约。
        #[cfg(target_os = "linux")]
        {
            let fuse_home = home.to_path_buf();
            tokio::task::spawn_blocking(move || {
                crate::clipboard::clipfuse::startup_heal(&fuse_home);
                tracing::info!(
                    available = crate::clipboard::clipfuse::file_paste_available(),
                    "FUSE 文件粘贴退路门探测完成"
                );
            })
            .await
            .ok();
        }

        // 根卷预热(2026-11-16):多盘慢机的逐盘探测在后台先行,首次
        // list 本机根卷即命中缓存——探测墙钟从不占任何 RPC(连接并发
        // 分发之下也不占帧序)
        ctrl::warm_root_listing();
        let serve_home = home.to_path_buf();
        let serve_events = events.clone();
        // serve 包进监督循环(见 supervise_serve 注释):异常返回即重启,
        // 不再一退永失。闭包每次调用克隆共享件,serve 拿自有副本。
        let serve_task = tokio::spawn(supervise_serve(serve_home.clone(), move || {
            let dispatcher = dispatcher.clone();
            let events = serve_events.clone();
            let home = serve_home.clone();
            async move { mtdss_ipc::serve(&home, dispatcher, events).await }
        }));
        // 轮询连接确认监听就绪,保证 start 返回后立即可连(时序确定)。
        let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
        loop {
            if tokio::time::Instant::now() >= deadline {
                // 启动失败路径:全部任务一并中止,不留孤儿循环
                online_task.abort();
                ctrl_task.abort();
                warm_task.abort();
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                update_task.abort();
                #[cfg(unix)]
                fdpass_task.abort();
                recv_task.abort();
                serve_task.abort();
                bail!("守护进程监听未就绪(超时 {})", socket_path(home));
            }
            if try_connect(home).await {
                break;
            }
            tokio::time::sleep(READY_POLL).await;
        }
        // 更新标记开机消费(Task 12,仅 Windows;非 Windows 从不写标记):
        // IPC 就绪后、托盘/唤起面之前收口——等版本「已更新到 X」通知/未完成
        // 告警 + 清标记,restart-ui 在场则唤回主窗(先清标记再唤窗:唤起
        // 守卫读的就是该标记)。
        #[cfg(windows)]
        crate::update::consume_boot_markers(home, &boot_current);
        // FUSE 残留自愈 + 退路门探测已前移至 serve 绑定前(V4-3 T12 跟进:
        // 探测在 fusermount3 在场时耗时数百 ms,原位卡在「socket 已服、
        // start 未返」窗口内,嵌入宿主 stop 假死;见 serve 绑定前块注)。
        // 托盘(Task 9 → V4-3 T3 桌面三平台):桌面平台且未关时,监听
        // 就绪后起托盘(失败不拦启动,降级无托盘并留痕);「退出」请求经
        // watch 交回调用方。Linux headless/SNI 缺席在托盘线程内 catch 降
        // 级(warn);macOS 托盘宿主在进程主线程(spawn_tray 投递装配请求
        // 给 macos_tray_main,宿主缺席 = 测试/嵌入形态,Err 降级)。
        // --no-tray / mobile 下 quit_tx 无接收方,quit_rx 置 None。
        // 桌面三平台按 opts.tray 条件赋值才需要 mut;其余编译单元里 cfg
        // 块不存在,绑定永不写入——unix 其他目标下静默 unused-mut(否则
        // clippy -D warnings 红,Windows 本机编译不可见)。mobile:tray 模
        // 块整体剔除(设计 §4.1 cfg 门,P5 iOS 收敛同款),绑定不存在,
        // has_tray 恒 false。
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        #[cfg_attr(not(any(windows, target_os = "macos", target_os = "linux")), allow(unused_mut))]
        let mut tray_handle: Option<tray::TrayHandle> = None;
        #[cfg(windows)]
        if opts.tray {
            match tray::spawn_tray(state.clone(), quit_tx) {
                Ok(handle) => tray_handle = Some(handle),
                Err(err) => {
                    tracing::warn!(error = format!("{err:#}"), "托盘启动失败,以无托盘模式继续");
                }
            }
            // 剪切板消息窗(V4-2 T9):与托盘同门(opts.tray)。恰一次
            // 领取 clip_cmd 接收端(单槽;false = 已领走)并起专属消息窗
            // 线程(WM_CLIPBOARDUPDATE 捕获/seq 防回声/Alt+Shift+V 热键/
            // 延迟渲染壳)。不设无条件:测试 daemon(e2e opts 恒
            // tray:false)不得长消息窗/抢热键/**真写系统剪贴板**(SetText
            // 碰测试机真实剪贴板——仓库纪律是测试零机器副
            // 作用,上方 #[cfg(not(test))] 注册表清扫同款顾虑);生产
            // --no-tray 即 headless 形态,交互面(托盘/热键/捕获窗)一并
            // 缺席,捕获默认关(settings §1#12),api 七臂命令缓冲/满弃
            // 无害空转(T7 cmd 注)。clipwin 启动门仍 Windows(V4-3 T3
            // 裁定:unix 剪切板集成走 T8/T10 专用面,不经此窗)。
            if !clipwin::start(state.clone()) {
                tracing::debug!("clipwin 接收端已被领走,跳过重复启动");
            }
        }
        // Linux/macOS(V4-3 T3):同一 spawn_tray 签名。Linux SNI 缺席
        // (libayatana 缺库/headless)在托盘线程内降级;macOS 请求投递给
        // 主线程宿主(mtdssd 形态才在),失败即无托盘模式继续。
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if opts.tray {
            match tray::spawn_tray(state.clone(), quit_tx) {
                Ok(handle) => tray_handle = Some(handle),
                Err(err) => {
                    tracing::warn!(error = format!("{err:#}"), "托盘启动失败,以无托盘模式继续");
                }
            }
            // 剪切板系统层装配(V4-3 T9 三层策略择一;仅 Linux):与托盘
            // 同门(opts.tray)。装配序 = X11 会话优先判断(无 WAYLAND_
            // DISPLAY → clipx11 直起,T8 既有);Wayland 会话探测
            // data-control + X 可连性 → clipwayland::decide_strategy 三层
            // 择一:DataControl 层(wl-clipboard-rs 捕获/写回)/ Xwayland
            // 桥(clipx11 整体复用)/ Manual(自动捕获降级手动导入,不领
            // 命令槽)。恰一次领取 clip_cmd 接收端(单槽;false = 已领走
            // 跳过重复启动);裁定记活动层表,capture_now/capture_get mode
            // 消费。测试 daemon(e2e opts 恒 tray:false)不起任何层(零
            // 机器副作用纪律不变;门内 e2e clipx11_xvfb.rs 自带 env 门并
            // 经 doc(hidden) 缝显式起)。--no-tray 即 headless 形态,交互
            // 面(托盘/热键/捕获)一并缺席,api 命令缓冲/满弃无害空转
            // (T7 cmd 注)。macOS 面归 T10(下方 clipmac 臂)。
            #[cfg(target_os = "linux")]
            if !crate::clipboard::clipwayland::assemble_and_start(state.clone()) {
                tracing::debug!("剪切板层接收端已被领走,跳过重复启动");
            }
            // 剪切板系统层(V4-3 T10,仅 macOS):与托盘同门。AppKit/
            // Carbon 全量主线程亲和——start 恰一次领取 clip_cmd 接收端存
            // 进程级槽,主线程托盘泵(macos_tray_body)每拍 pump_tick 消
            // 费(命令缝/changeCount 500ms 档轮询/下载落箱回写/T11 同面
            // 热键)。测试 daemon(e2e opts 恒 tray:false)不起层(零机
            // 器副作用纪律不变);托盘宿主缺席(测试/嵌入形态)槽滞留,
            // api 命令缓冲/满弃无害空转(T7 cmd 注)。文件臂:T0 尖刺裁
            // 定退路——远端条目下载落收件箱后真 file URL 入板(M3 文件承
            // 诺 Finder 不消费;spec §4 风险#2 预案,结构不变语义降级)。
            #[cfg(target_os = "macos")]
            if !crate::clipboard::clipmac::start(state.clone()) {
                tracing::debug!("剪切板层接收端已被领走,跳过重复启动");
            }
        }
        #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
        let _ = quit_tx;
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let has_tray = tray_handle.is_some();
        // mobile:无托盘面,恒 false——quit_rx 走下方 None 臂
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let has_tray = false;
        Ok(Daemon {
            events,
            serve_task,
            online_task,
            ctrl_task,
            warm_task,
            rendition_sweeper,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            update_task,
            recv_task,
            #[cfg(unix)]
            fdpass_task,
            recv_shutdown,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            tray: tray_handle,
            quit_rx: if has_tray { Some(quit_rx) } else { None },
            home: home.to_path_buf(),
            _start_lock: start_lock,
            state,
        })
    }

    /// 托盘「退出」请求的接收端:main 与 Ctrl-C 同台 select;无托盘为
    /// None(main 只等 Ctrl-C)。托盘线程点「退出」→ send(true)。
    pub fn quit_watch(&self) -> Option<watch::Receiver<bool>> {
        self.quit_rx.clone()
    }

    /// 本代握手缓存的中继资格(离线 None)。`#[doc(hidden)]` 测试直驱面:
    /// relay_e2e 绕过 IPC 直读枢纽中继面(SignalHub 为 pub(crate) 不可跨
    /// crate 命名),不进 RPC 契约。
    #[doc(hidden)]
    pub fn relay_entitlement(&self) -> Option<mtdss_core::signaling::client::RelayEntitlement> {
        self.state.hub().relay_entitlement()
    }

    /// 订阅中继事件广播(测试直驱面,同 [`Daemon::relay_entitlement`] 注)。
    #[doc(hidden)]
    pub fn relay_events(&self) -> Option<tokio::sync::broadcast::Receiver<hub::RelayEvt>> {
        self.state.hub().relay_events()
    }

    /// 中继分配(测试直驱面,同上;10s 有界,Denied 是 Ok 分支由调用方
    /// 分派,见 hub)。purpose 为兜底平面判别(v2-P2 票①,见 hub);
    /// rendezvous 为会话定界 nonce(v3p7 票②,空 = 老客户端形态,见 hub)。
    #[doc(hidden)]
    pub async fn relay_allocate(
        &self,
        to: &str,
        purpose: &str,
        rendezvous: &str,
    ) -> anyhow::Result<mtdss_core::signaling::client::AllocOutcome> {
        self.state.hub().relay_allocate(to, purpose, rendezvous).await
    }

    /// connect_with_fallback 测试直驱面(T5 relay_e2e:真信令 + 真中继数据
    /// 面直驱兜底编排,hub 从本 daemon 枢纽取,relay_rx 由调用方轮首订阅后
    /// 传入;参数原样转发,签名见 fallback 模块)。记忆面恒 None(doc(hidden)
    /// 直驱面不消费失败记忆,V3-6 armed 语义由 fallback 单测钉住;PunchMemory
    /// pub(crate) 不出 pub 面)。
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)] // fallback::connect_with_fallback 的 verbatim 转发面
    pub async fn connect_with_fallback(
        &self,
        relay_rx: &mut tokio::sync::broadcast::Receiver<hub::RelayEvt>,
        me: &mtdss_core::identity::DeviceIdentity,
        peer_id: &str,
        peer_pk: &ed25519_dalek::VerifyingKey,
        direct: &quinn::Endpoint,
        peer_candidates: &[std::net::SocketAddr],
        punch: mtdss_core::transport::punch::PunchConfig,
        role: fallback::FallbackRole,
        purpose: fallback::RelayPurpose,
        rendezvous: &str,
        force_relay: bool,
    ) -> Result<fallback::ConnectOutcome, fallback::FallbackErr> {
        fallback::connect_with_fallback(
            self.state.hub(),
            relay_rx,
            me,
            peer_id,
            peer_pk,
            direct,
            peer_candidates,
            punch,
            role,
            purpose,
            rendezvous,
            force_relay,
            None, // 记忆仅传输面:直驱面不消费(doc 注)
        )
        .await
    }

    /// 作业快照的 relay 标记读取(测试直驱面,T5 e2e 断言 snapshot.relay;
    /// IPC JSON 面的 relay 字段是 Task 7)。作业不存在 → None。
    #[doc(hidden)]
    pub fn job_relay(&self, id: &str) -> Option<bool> {
        self.state
            .jobs()
            .snapshot()
            .into_iter()
            .find(|s| s.id == id)
            .map(|s| s.relay)
    }

    /// 远端收件区残留清理(测试直驱面,v2-P2 Task 5 ctrl_e2e:CtrlPool
    /// 为 pub(crate) 不可跨 crate 命名,而该操作不进 RPC 契约——生产调用
    /// 方是 transfer.clear 与重新发起的 dropped 清理,均在 daemon 内部)。
    /// 参数原样转发 [`CtrlPool::cleanup_outbox`],错误经 CtrlErr::rpc()
    /// 取文案。
    #[doc(hidden)]
    pub async fn cleanup_outbox(
        &self,
        to_device: &str,
        dir: &str,
        rels: &[String],
    ) -> Result<u32, String> {
        self.state
            .ctrl()
            .cleanup_outbox(&self.state, to_device, dir, rels)
            .await
            .map_err(|e| e.rpc().1)
    }

    /// ctrl 池暖态(测试直驱面,V3-5 T3,同上先例):Some(条目 relay 标记
    /// 是否 Some——false=直连暖池条目,true=中继条目);None=池无该设备
    /// 条目。死活不做过滤(条目在场即 Some,活死由用例行为面自证);
    /// CtrlPool 为 pub(crate) 不可跨 crate 命名,不进 RPC 契约。
    #[doc(hidden)]
    pub fn ctrl_warm_state(&self, device: &str) -> Option<bool> {
        self.state.ctrl().warm_state(device)
    }

    /// ctrl 池条目的 mux 协商位直读(测试直驱面,V3-5 Stage B T3):Some(
    /// 条目 mux 位 = 协商位 ∧ 直连——中继/旧端条目恒 false),None=池无
    /// 该设备条目。死活不过滤(条目在场即 Some,与 ctrl_warm_state 同口
    /// 径);不进 RPC 契约。
    #[doc(hidden)]
    pub fn ctrl_warm_mux(&self, device: &str) -> Option<bool> {
        self.state.ctrl().warm_mux(device)
    }

    /// 传输暖闸连接直取(测试直驱面,V3-5 Stage B;生产消费面在 T5 发送
    /// 端暖臂——pub 直驱转发同时是本任务的编译消费面,替代 allow(dead_
    /// code)):活 ∧ mux ∧ 直连 → Some(连接克隆),其余 None。不进 RPC
    /// 契约。
    #[doc(hidden)]
    pub fn ctrl_warm_xfer_conn(&self, device: &str) -> Option<quinn::Connection> {
        self.state.ctrl().warm_xfer_conn(device)
    }

    /// 传输 per-device try-lock(测试直驱面,V3-5 Stage B;生产消费面在
    /// T5,同上注):不等待,占用即 None,guard 随 drop 释放。不进 RPC
    /// 契约。
    #[doc(hidden)]
    pub fn ctrl_try_xfer_lock(&self, device: &str) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        self.state.ctrl().try_xfer_lock(device)
    }

    /// ctrl 池条目连接克隆(测试直驱面,V3-6 T9:杀暖连触发 warmer 重打
    /// /回切的驱动柄——warm.rs death watcher 持同源克隆,None = 无该设备
    /// 条目,死活不过滤)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn ctrl_warm_conn(&self, device: &str) -> Option<quinn::Connection> {
        self.state.ctrl().warm_conn(device)
    }

    /// 打洞失败记忆:穷尽记账注入(测试直驱面,V3-6 T9 回切编舞用例:
    /// 真穷尽路径需对端不可达,回环 rig 造不出——armed 建立面由 fallback
    /// 单测钉死,此处只注入判据态)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn punch_note_exhaust(&self, peer: &str) {
        self.state.punch_memory().note_exhaust(peer);
    }

    /// 剪切板文字条目注入(测试直驱面,V4-2 T5 e2e:clipboard.import
    /// RPC 臂已随 R1 §4.2 摘除,A 侧注入走本缝——直插 store,id 随文,
    /// 形态同 store 单测的 text_entry 速造)。返回条目 id(sha256 hex,
    /// 断言面用)。不进 RPC 契约。
    #[doc(hidden)]
    /// 模拟远端推送应用(测试直驱面:走 serve 同一 apply_batch 路径含
    /// R4b 应用侧采纳;不经网络)。
    #[doc(hidden)]
    pub async fn clipboard_apply_push_text_for_diag(
        &self,
        text: &str,
        ts_ms: u64,
        device: &str,
    ) -> Result<mtdss_proto::ctrl::ClipboardPushResp, String> {
        let e = mtdss_proto::ctrl::ClipboardEntry {
            id: crate::clipboard::text_entry_id(text),
            is_files: false,
            text: text.to_string(),
            chars: text.chars().count() as u32,
            origin_device: device.into(),
            last_device: device.into(),
            last_copied_ms: ts_ms,
            origin_ms: ts_ms,
            ..Default::default()
        };
        crate::clipboard::serve::push_body(
            &self.state,
            mtdss_proto::ctrl::ClipboardPush {
                entries: vec![e],
                tombstones: vec![],
            },
        )
        .await
    }

    pub fn clipboard_upsert_text(&self, text: &str, ts_ms: u64, device: &str) -> String {
        let entry = crate::clipboard::ClipEntry {
            id: crate::clipboard::text_entry_id(text),
            is_files: false,
            text: text.to_string(),
            chars: text.chars().count() as u32,
            origin_device: device.into(),
            last_device: device.into(),
            last_copied_ms: ts_ms,
            origin_ms: ts_ms,
            ..Default::default()
        };
        let id = entry.id.clone();
        self.state.clipboard().upsert(&entry);
        // 本地捕获记账(R4b 双向抑制测试缝:与 clipwin 捕获臂同记——
        // 应用侧采纳据此识别近同时双捕)。
        self.state.clipboard_echo().note_local_captured(std::slice::from_ref(&id));
        id
    }

    /// 剪切板本地 digest 直读(测试直驱面,V4-2 T5 e2e):store digest
    /// 投影,e2e 以「线上 digest == 注入侧本地 digest」断言对账面。不进
    /// RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_digest(&self) -> mtdss_proto::ctrl::ClipboardDigestResp {
        self.state.clipboard().digest()
    }

    /// 剪切板条目 id 清单(测试直驱面,V4-2 T5 e2e):push 应用面断言
    /// (B push 后 A 的 store 应见新 id / 删除后应消失)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_entry_ids(&self) -> Vec<String> {
        self.state
            .clipboard()
            .entries()
            .into_iter()
            .map(|e| e.id)
            .collect()
    }

    /// 剪切板条目快照(测试直驱面,V4-2 T7 api e2e):全量条目的 JSON
    /// 投影——ClipEntry 是 pub(crate) 类型不跨 crate,集成测试经本缝以
    /// serde Value(camelCase 镜像)读 lastDevice/lastCopiedMs/thumbs 引用
    /// 等断言面。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_entries_snapshot(&self) -> Vec<serde_json::Value> {
        self.state
            .clipboard()
            .entries()
            .into_iter()
            .map(|e| serde_json::to_value(&e).expect("条目序列化"))
            .collect()
    }

    /// 剪切板 ctrl 单帧请求(测试直驱面,V4-2 T5 e2e,同 preview_thumb
    /// 先例——CtrlPool 为 pub(crate) 不可跨 crate 命名):digest/push 走
    /// 池主路径([`CtrlPool::clipboard_request`])。不进 RPC 契约。
    #[doc(hidden)]
    pub async fn clipboard_ctrl(
        &self,
        device: &str,
        req: mtdss_proto::ctrl::CtrlRequest,
    ) -> Result<mtdss_proto::ctrl::CtrlResponse, String> {
        self.state
            .ctrl()
            .clipboard_request(&self.state, device, req)
            .await
            .map_err(|e| e.rpc().1)
    }

    /// 剪切板 ctrl 流式请求(fetch;测试直驱面,V4-2 T5 e2e,同
    /// preview_read_range 先例):走池流式缝
    /// ([`CtrlPool::clipboard_streaming`]),返回 CtrlStreamOutcome 由测试
    /// 投影(Frame 臂 = 对端单帧错)。不进 RPC 契约。
    #[doc(hidden)]
    pub async fn clipboard_ctrl_stream(
        &self,
        device: &str,
        req: mtdss_proto::ctrl::CtrlRequest,
    ) -> Result<mtdss_core::transport::ctrl::CtrlStreamOutcome, String> {
        self.state
            .ctrl()
            .clipboard_streaming(&self.state, device, req)
            .await
            .map_err(|e| e.rpc().1)
    }

    /// 剪切板带缩略图的文件条目注入(测试直驱面,V4-2 T6 e2e:blob 面
    /// 的对账物化/孤儿断言原料——单文件条目 + 一张 blob;import RPC 面
    /// 归 Task 7)。返回条目 id。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_upsert_file_entry(
        &self,
        name: &str,
        ts_ms: u64,
        device: &str,
        thumb_jpeg: &[u8],
    ) -> String {
        let files = vec![crate::clipboard::ClipFile {
            path: format!("C:\\sync-e2e\\{name}"),
            name: name.to_string(),
            size: 3,
            mtime: ts_ms as i64,
        }];
        let thumb = self.state.clipboard().put_thumb(thumb_jpeg);
        let entry = crate::clipboard::ClipEntry {
            id: crate::clipboard::files_entry_id(device, &files),
            is_files: true,
            files,
            thumbs: vec![thumb],
            total_size: 3,
            origin_device: device.into(),
            last_device: device.into(),
            last_copied_ms: ts_ms,
            origin_ms: ts_ms,
            ..Default::default()
        };
        let id = entry.id.clone();
        self.state.clipboard().upsert(&entry);
        id
    }

    /// 剪切板删除并录墓碑(T10 形态测试直驱面,V4-2 T6 e2e:store.delete
    /// + 脏集记账 + 在线增量广播的生产接线形状——T10 的 api 臂即调本形)。
    /// 返回是否变更。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_delete_entry(&self, id: &str, deleted_ms: u64, by: &str) -> bool {
        let tomb = crate::clipboard::ClipTomb {
            id: id.to_string(),
            deleted_ms,
            deleted_by: by.to_string(),
        };
        let changed = self.state.clipboard().delete(&tomb);
        if changed {
            crate::clipboard::sync::note_dirty(&self.state, &[id.to_string()]);
            crate::clipboard::sync::broadcast_mutation(&self.state);
        }
        changed
    }

    /// 剪切板脏集记账(测试直驱面,V4-2 T6 e2e:广播前把本机变更 id 记入
    /// 同步 actor;生产调用面归 T7/T8/T9 接线)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_note_mutation(&self, ids: &[String]) {
        crate::clipboard::sync::note_dirty(&self.state, ids);
    }

    /// 剪切板在线增量广播(测试直驱面,V4-2 T6 e2e:对池内活连接对端发
    /// clipboard_push;生产调用面归 T7/T8/T9/T10 接线)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_broadcast(&self) {
        crate::clipboard::sync::broadcast_mutation(&self.state);
    }

    /// 剪切板连接即对账触发(测试直驱面,V4-2 T6 e2e:强制某对端的
    /// reconcile——连接钩点(sync::on_peer_ready)的手动等价面。**先清
    /// 该对端冷却再驱动**:结算窗内连接抖动会重布冷却(CI 慢机重连
    /// 周期与 5s 冷却叠出的确定性陷阱——首轮 CI 红根因),显式驱动须
    /// 确定性生效;单飞仍在途语义保留)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_on_peer_ready(&self, device: &str) {
        self.state.clipboard_sync().clear_cooldown(device);
        crate::clipboard::sync::on_peer_ready(&self.state, device);
    }

    /// 剪切板旧端形态注错开关(测试直驱面,V4-2 T6 e2e:置位即本机 serve
    /// 剪切板三臂回「缺 body INTERNAL」单帧——旧端线上形态,对端的跳过
    /// 集实机断言面;生产恒 false)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_set_old_peer_fault(&self, on: bool) {
        self.state.set_clipboard_old_peer_fault(on);
    }

    /// X11 剪切板层启动直驱缝(V4-3 T8 门内 e2e,仅 Linux):生产启动门
    /// 在 start_inner 的 opts.tray 块(e2e daemon 恒 tray:false 不会触碰
    /// ),本缝供 clipx11_xvfb e2e 在 xvfb 环境显式起线程(恰一次领取命
    /// 令接收端,false = 已领走)。T9 起 start 内含活动层记账(X11),
    /// capture_now 的读取分派随之落 X11 臂。不进 RPC 契约。
    #[doc(hidden)]
    #[cfg(target_os = "linux")]
    pub fn clipx11_start_for_test(&self) -> bool {
        crate::clipboard::clipx11::start(Arc::clone(&self.state))
    }

    /// 手动导入(capture_now)直驱缝(V4-3 T9 门内 e2e,仅 Linux):活动
    /// 层同步读当前系统板 → 捕获纯核入板 → 变更四连。**阻塞读**(X11
    /// 往返/wl 连接),调用方在异步上下文自担(测试面直接调用可接受);
    /// 生产面 = api `clipboard.capture_now`(读半程经 spawn_blocking 隔
    /// 离)。Err = 读失败/无可导入的明确词面。不进 RPC 契约。
    #[doc(hidden)]
    #[cfg(target_os = "linux")]
    pub fn clip_capture_now_for_test(&self) -> Result<String, String> {
        let snapshot = crate::clipboard::clipwayland::read_snapshot_via_active_layer()
            .map_err(|e| format!("{e:#}"))?;
        crate::clipboard::clipwayland::capture_commit_snapshot(&self.state, snapshot)
            .map_err(|e| format!("{e:#}"))
    }

    /// 剪切板写回命令直驱缝(V4-3 T8 门内 e2e,仅 Linux):SetText 写系
    /// 统剪切板(生产面 = clipboard.copy / autosync 引擎同缝;ClipCmd 是
    /// pub(crate) 不跨 crate,故立本缝)。回声面/SelectionRequest 应答面
    /// 的断言驱动端。不进 RPC 契约。
    #[doc(hidden)]
    #[cfg(target_os = "linux")]
    pub fn clipboard_write_text_for_test(&self, text: &str) {
        self.state
            .clip_cmd_send(crate::clipboard::ClipCmd::SetText(text.to_string()));
    }

    /// FUSE 按需挂载直驱缝(V4-3 T7 门内 e2e,仅 Linux):文件元组
    /// `(path, name, size, mtime)` → 构建 ClipEntry → ensure_mounted。
    /// None = 挂载拒(退路门缺席/源不可开)。不进 RPC 契约。
    #[doc(hidden)]
    #[cfg(target_os = "linux")]
    pub fn clipfuse_ensure_mounted(
        &self,
        device: &str,
        ts_ms: u64,
        files: &[(&str, &str, u64, i64)],
    ) -> Option<Vec<PathBuf>> {
        let files: Vec<crate::clipboard::ClipFile> = files
            .iter()
            .map(|(p, n, s, m)| crate::clipboard::ClipFile {
                path: p.to_string(),
                name: n.to_string(),
                size: *s,
                mtime: *m,
            })
            .collect();
        let total = files.iter().map(|f| f.size).sum();
        let entry = crate::clipboard::ClipEntry {
            id: crate::clipboard::files_entry_id(device, &files),
            is_files: true,
            files,
            total_size: total,
            origin_device: device.into(),
            last_device: device.into(),
            last_copied_ms: ts_ms,
            origin_ms: ts_ms,
            ..Default::default()
        };
        crate::clipboard::clipfuse::ensure_mounted(&self.state, &entry)
    }

    /// FUSE 条目即刻摘除直驱缝(V4-3 T7 门内 e2e,仅 Linux):同法重建
    /// 条目 id → evict(墓碑/轮出接线的生产原语,faces 同 end_mount)。
    /// 不进 RPC 契约。
    #[doc(hidden)]
    #[cfg(target_os = "linux")]
    pub fn clipfuse_evict(&self, device: &str, ts_ms: u64, files: &[(&str, &str, u64, i64)]) -> bool {
        let files: Vec<crate::clipboard::ClipFile> = files
            .iter()
            .map(|(p, n, s, m)| crate::clipboard::ClipFile {
                path: p.to_string(),
                name: n.to_string(),
                size: *s,
                mtime: *m,
            })
            .collect();
        let entry = crate::clipboard::ClipEntry {
            id: crate::clipboard::files_entry_id(device, &files),
            is_files: true,
            files,
            origin_device: device.into(),
            last_device: device.into(),
            last_copied_ms: ts_ms,
            origin_ms: ts_ms,
            ..Default::default()
        };
        crate::clipboard::clipfuse::evict(&entry.id)
    }

    /// 剪切板同步 actor 计数与跳过集快照(测试直驱面,V4-2 T6 e2e:
    /// reconciles/pushSends/pushSkips 计数 + skipped 在册直读——无重试
    /// 风暴与跳过集生效的可断言面)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_sync_stats(&self, device: &str) -> serde_json::Value {
        let actor = self.state.clipboard_sync();
        let (reconciles, push_sends, push_skips) = actor.counters();
        serde_json::json!({
            "reconciles": reconciles,
            "pushSends": push_sends,
            "pushSkips": push_skips,
            "skipped": actor.is_skipped(device),
        })
    }

    /// 剪切板墓碑 id 清单(测试直驱面,V4-2 T6 e2e:墓碑传播断言面——
    /// 删除后 tombstone 应随广播/对账到对端)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn clipboard_tombstone_ids(&self) -> Vec<String> {
        self.state
            .clipboard()
            .tombstones()
            .into_iter()
            .map(|t| t.id)
            .collect()
    }

    /// 延迟渲染决策/本机装配直驱(测试直驱面,V4-2 T10 e2e;R3 收窄):
    /// 条目定位 → 渲染决策(render_plan,origin_device 指向)→ 执行
    /// (execute_local_render:Local 存在性过滤装配;**RemoteWindow 恒
    /// Err**「窗口接管」——R3 粘贴传输窗口模型,渲染面零下载零落盘,真
    /// 件下载归窗口经 clipboard.transfer_start 直落目标目录;决策与装配
    /// 核心窗口无关的钉死形态仍由本缝成立)。Local = 原路径表,失败携
    /// 原因文案(条目已不在/本机文件已不在/窗口接管等,e2e 断言文案用)。
    /// 不进 RPC 契约。
    #[doc(hidden)]
    pub async fn clipboard_render_execute(&self, entry_id: &str) -> Result<Vec<PathBuf>, String> {
        let entry = self
            .state
            .clipboard()
            .get(entry_id)
            .ok_or_else(|| "条目已不在".to_string())?;
        let self_device = self.state.self_device_id().unwrap_or_default();
        let plan = crate::clipboard::render_plan(&entry, &self_device);
        crate::clipboard::render::execute_local_render(&plan)
    }

    /// 打洞失败记忆:armed 在册直读(测试直驱面,V3-6 T9 回切编舞的同步
    /// 点——armed 清即回切已发)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn punch_armed(&self, peer: &str) -> bool {
        self.state.punch_memory().is_armed(peer)
    }

    /// 活跃中继轮登记在场直读(测试直驱面,V3-6 T9:轮落地即注册的观测
    /// 面)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn punch_relay_round_active(&self, peer: &str) -> bool {
        self.state.punch_memory().relay_round_active(peer)
    }

    /// 首条在场中继轮登记的连接克隆(测试直驱面,V3-6 T9:回切 close 的
    /// `conn.closed()` 观测句柄;None = 无在场登记)。不进 RPC 契约。
    #[doc(hidden)]
    pub fn punch_registered_relay_conn(&self, peer: &str) -> Option<quinn::Connection> {
        self.state.punch_memory().first_relay_conn(peer)
    }

    /// ctrl 打洞编舞计数(测试直驱面,final review 验收线 2 快测):累计
    /// [`CtrlPool::dial_session`] 进入次数(池命中/本机短路不计)——
    /// 「空闲 >60s 再进目录不重新打洞」以两次浏览间计数不变为证(keep-alive
    /// 保活 ⟹ 池命中零打洞)。同上先例,不进 RPC 契约。
    #[doc(hidden)]
    pub fn ctrl_dial_count(&self) -> u64 {
        self.state.ctrl().dial_count()
    }

    /// 预览按需读(测试直驱面,V4-1 T3:CtrlPool 为 pub(crate) 不可跨
    /// crate 命名,preview IPC 面归 T4 handle 注册表;e2e 直驱发起端池)。
    /// `device` 即请求的源设备(响应端据此防串台自校验,请求方填对端真实
    /// device_id);参数原样转发 [`CtrlPool::preview_read_range`],错误经
    /// CtrlErr::rpc() 取文案。不进 RPC 契约。
    #[doc(hidden)]
    pub async fn preview_read_range(
        &self,
        device: &str,
        path: &str,
        mtime: i64,
        size: i64,
        offset: u64,
        len: u32,
    ) -> Result<mtdss_core::transport::ctrl::CtrlStreamOutcome, String> {
        let req = mtdss_proto::ctrl::FileReadRangeRequest {
            device_id: device.to_string(),
            path: path.to_string(),
            mtime,
            size,
            offset,
            len,
        };
        self.state
            .ctrl()
            .preview_read_range(&self.state, device, req)
            .await
            .map_err(|e| e.rpc().1)
    }

    /// 预览缩略图(测试直驱面,V4-1 T9:CtrlPool 为 pub(crate) 不可跨
    /// crate 命名,e2e 直驱发起端池;正式请求面归查看端 T16+)。`device`
    /// 即请求的源设备;参数原样转发 [`CtrlPool::preview_thumb`],错误经
    /// CtrlErr::rpc() 取文案。不进 RPC 契约。
    #[doc(hidden)]
    pub async fn preview_thumb(
        &self,
        device: &str,
        path: &str,
        mtime: i64,
        size: i64,
        width: u32,
    ) -> Result<mtdss_proto::ctrl::ThumbResponse, String> {
        let req = mtdss_proto::ctrl::ThumbRequest {
            path: path.to_string(),
            mtime,
            size,
            width,
        };
        self.state
            .ctrl()
            .preview_thumb(&self.state, device, req)
            .await
            .map_err(|e| e.rpc().1)
    }

    /// 预览转码会话开启(测试直驱面,V4-1 T12:CtrlPool 为 pub(crate)
    /// 不可跨 crate 命名,e2e 直驱发起端池;正式请求面归查看端装配
    /// preview::rendition)。`start_at_ms` = 起点毫秒(V4-1 T15b:远跳
    /// 重开原料,0 = 从头;wire→应答臂→桥 open→fs.rendition_open 事件
    /// 全线透传)。对端无后端 = 稳定词 unsupported 错误文案透传(rpc 面
    /// 「远端: {code} {message}」)。不进 RPC 契约。
    #[doc(hidden)]
    pub async fn preview_rendition_open(
        &self,
        device: &str,
        path: &str,
        mtime: i64,
        size: i64,
        start_at_ms: u64,
    ) -> Result<mtdss_proto::ctrl::RenditionOpenResponse, String> {
        let req = mtdss_proto::ctrl::RenditionOpenRequest {
            path: path.to_string(),
            mtime,
            size,
            target: mtdss_proto::ctrl::RenditionTarget::Hls as i32,
            start_at_ms,
        };
        self.state
            .ctrl()
            .preview_rendition_open(&self.state, device, req)
            .await
            .map_err(|e| e.rpc().1)
    }

    /// 预览转码段拉取(测试直驱面,V4-1 T12,同上注):返回
    /// CtrlStreamOutcome 由测试投影(Frame 臂 = 对端单帧错,如未知会话
    /// NOT_FOUND)。不进 RPC 契约。
    #[doc(hidden)]
    pub async fn preview_rendition_segment(
        &self,
        device: &str,
        session_id: u64,
        index: u32,
    ) -> Result<mtdss_core::transport::ctrl::CtrlStreamOutcome, String> {
        self.state
            .ctrl()
            .preview_rendition_segment(&self.state, device, session_id, index)
            .await
            .map_err(|e| e.rpc().1)
    }

    /// 预览转码会话取消(测试直驱面,V4-1 T12,同上注):对端空 ok 回执
    /// (幂等)。不进 RPC 契约。
    #[doc(hidden)]
    pub async fn preview_rendition_cancel(
        &self,
        device: &str,
        session_id: u64,
    ) -> Result<(), String> {
        self.state
            .ctrl()
            .preview_rendition_cancel(&self.state, device, session_id)
            .await
            .map_err(|e| e.rpc().1)
    }

    /// 装桥转码后端(测试直驱面,V4-1 T13):把 App 桥真后端
    /// ([`crate::preview::rendition::bridge_backend`])挂入本机 T12 工厂缝
    /// ——e2e 在非 Android unix 平台模拟「Android daemon」(伪 App 经真
    /// IPC+fdpass 应答 fs.rendition_open/cancel 与 0x0C 段回告)。与
    /// Daemon::start 的 `target_os = "android"` 装配同语单点(生产 Android
    /// 不走本钩子);重复装无害(工厂缝整体置换)。不进 RPC 契约。
    #[doc(hidden)]
    #[cfg(unix)]
    pub fn install_bridge_rendition_factory(&self) {
        self.state.rendition_sessions().install_factory(
            crate::preview::rendition::bridge_backend(
                self.state.jobs().rendition_bridge().clone(),
                crate::preview::rendition::rendition_serve_dir(&self.state.home()),
            ),
        );
    }

    /// 传输打洞编舞计数(测试直驱面,V3-5 Stage B T5 验收线):累计
    /// send_round 打洞尾段入口 + 接收端 recv_handshake 入口的进入次数
    /// (暖臂/池命中不计,同 ctrl_dial_count 的「真打过洞」口径)——
    /// 「连续两作业第二作业免打洞」以两作业间计数不变为证(暖臂复用 ⟹
    /// 零打洞)。同上先例,不进 RPC 契约。
    #[doc(hidden)]
    pub fn transfer_dial_count(&self) -> u64 {
        self.state.xfer_dial_count()
    }

    /// 快探 kick 直驱面(测试,final review C1 回归 e2e):等价 dispatch
    /// 入口对陈旧链路的主动拆代际(hub.kick 本体);SignalHub 为
    /// pub(crate) 不可跨 crate 命名,不进 RPC 契约。
    #[doc(hidden)]
    pub fn hub_kick(&self) {
        self.state.hub().kick();
    }

    /// 当前信令代际序号(测试直驱面,同上注):installed 代际的取号
    /// (install 单调递增);离线 None。kick 前后读值不同 ⟺ 新代际已装回
    /// ——C1 回归断言「kick → 新代际 ~2s 内装回」的代际身份探针。
    #[doc(hidden)]
    pub fn hub_generation(&self) -> Option<u64> {
        self.state.hub().current_generation()
    }

    /// 第二条编舞直驱面(测试直驱面,V3-5 T3 decline e2e):绕过池命中
    /// 直接跑一次发起方打洞编舞([`CtrlPool::dial_session`],allow_relay=
    /// true 与 request 同参),返回 (端点, 连接, 中继标记) 由测试持有
    /// ——decline 用例在本机池暖态下强制第二条 CtrlConnect 编舞(request
    /// 主路径池活即复用,常规面造不出「池暖 + 第二编舞」)。不入池,不进
    /// RPC 契约。V3-5 Stage B 起 dial_session 返回四元组(追加协商 mux
    /// 位);本直驱面的既有消费面只取连接与中继标记,**mux 位按原语义
    /// 丢弃**(decline 连接的 mux 模式由 B 侧按来件协商位自决,测试侧
    /// 无消费面)。
    #[doc(hidden)]
    pub async fn ctrl_dial_fresh(
        &self,
        device: &str,
    ) -> Result<(quinn::Endpoint, quinn::Connection, Option<fallback::RelayPath>), String> {
        self.state
            .ctrl()
            .dial_session(&self.state, device, true)
            .await
            .map(|(ep, conn, relay, _mux)| (ep, conn, relay))
            .map_err(|e| e.rpc().1)
    }

    /// 停止常驻接收、在线循环与 IPC 服务端并等待任务收尾(监听随之释放,
    /// connect 立即失败),最后删除启动锁。等待收尾后删锁,避免后来者把活
    /// 启动误判为陈旧锁。常驻接收先停:不再有落盘/信令动作;先发协作信号
    /// 给宽限窗(轮循环在 await 点感知即自行收尾),超时 abort 兜底,关闭
    /// 不挂任务收尾。托盘最先收(图标即时消失、泵线程不泄漏),再走常规
    /// 任务收尾。
    ///
    /// 入口即广播 `event.quit`(fix-wave Defect D):main 把托盘「退出」与
    /// Ctrl-C 两个用户主动收尾都汇到本入口,先于一切拆台发事件——已连的
    /// UI 收到即随之关窗,不再对着死 IPC 端点当孤儿窗。崩溃/被杀不会进入
    /// 本函数,天然不发此帧(UI 保持既有离线行为)。发后让渡
    /// [`QUIT_FLUSH_GRACE`] 一拍,让 serve 写半工把帧推上各连接再中止任务。
    pub async fn shutdown(self) -> Result<()> {
        let _ = self.events.send(EventFrame {
            method: EV_QUIT.into(),
            params: serde_json::json!({}),
        });
        tokio::time::sleep(QUIT_FLUSH_GRACE).await;
        // 预览回环口随 daemon 收口(V4-1 T4 评审 Important #2):abort
        // serve 与清扫两任务——不留泄漏任务/残留监听(在途预览连接随
        // daemon 收口一并断,整个 daemon 都在收口,无半程态面)。
        self.state.preview_gate().shutdown();
        // FUSE 挂载随 daemon 收口(V4-3 T7,spec §6.4 退出 lazy unmount):
        // 全部活挂载 fusermount3 -u;崩溃/被杀不经过此处,残留由下次启动
        // 自愈(startup_heal,-u -z)。
        #[cfg(target_os = "linux")]
        crate::clipboard::clipfuse::shutdown_unmount();
        // 源端转码会话随 daemon 收口(V4-1 T12):清扫 ticker abort +
        // 全会话即刻回收(App 侧转码资源即释;桌面 v1 空表空转,T13/T14
        // 后端挂入后承载真资源)。
        self.rendition_sweeper.abort();
        self.state.rendition_sessions().cancel_all();
        // mobile 无此字段(设计 §4.1 cfg 门,P5 iOS 收敛同款;无托盘面)
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        drop(self.tray); // TrayHandle::Drop:置退出标志 + join,同线程移除图标
        let _ = self.recv_shutdown.send(true);
        let mut recv_task = self.recv_task;
        // 协作宽限:轮循环在每个 await 点感知关停信号即自行收尾;超时才
        // abort 兜底(不留泄漏任务,也不把收尾挂在任务卡住的分支上)。
        // 注意 JoinHandle 不得在完成后二次 poll(panic),完成态直接取用。
        match tokio::time::timeout(RECV_SHUTDOWN_GRACE, &mut recv_task).await {
            Ok(join) => {
                if let Err(err) = join {
                    if !err.is_cancelled() {
                        tracing::warn!(%err, "常驻接收任务收尾异常");
                    }
                }
            }
            Err(_) => {
                recv_task.abort();
                if let Err(err) = recv_task.await {
                    // 取消是 abort 的预期路径;panic 等异常收尾必须留痕。
                    if !err.is_cancelled() {
                        tracing::warn!(%err, "常驻接收任务收尾异常");
                    }
                }
            }
        }
        self.online_task.abort();
        if let Err(err) = self.online_task.await {
            // 取消是 abort 的预期路径;panic 等异常收尾必须留痕,不容吞掉。
            if !err.is_cancelled() {
                tracing::warn!(%err, "在线循环任务收尾异常");
            }
        }
        self.ctrl_task.abort();
        if let Err(err) = self.ctrl_task.await {
            // 取消是 abort 的预期路径;panic 等异常收尾必须留痕,不容吞掉。
            if !err.is_cancelled() {
                tracing::warn!(%err, "ctrl 响应端任务收尾异常");
            }
        }
        self.warm_task.abort();
        if let Err(err) = self.warm_task.await {
            // 取消是 abort 的预期路径;panic 等异常收尾必须留痕,不容吞掉。
            if !err.is_cancelled() {
                tracing::warn!(%err, "预热器任务收尾异常");
            }
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            // 更新后台任务(Task 11;V4-3 T5 扩桌面三平台):中止语义同上;
            // panic 异常收尾留痕。
            self.update_task.abort();
            if let Err(err) = self.update_task.await {
                if !err.is_cancelled() {
                    tracing::warn!(%err, "更新后台任务收尾异常");
                }
            }
        }
        self.serve_task.abort();
        // 等待中止落地:确保监听句柄已 drop,后续连接必失败。
        // 取消是 abort 的预期路径;panic 等异常收尾必须留痕,不容吞掉。
        if let Err(err) = self.serve_task.await {
            if !err.is_cancelled() {
                tracing::warn!(%err, "IPC 服务端任务收尾异常");
            }
        }
        // fdpass 服务(unix;Windows 无此字段):中止语义同上。
        #[cfg(unix)]
        {
            self.fdpass_task.abort();
            if let Err(err) = self.fdpass_task.await {
                if !err.is_cancelled() {
                    tracing::warn!(%err, "fdpass 服务任务收尾异常");
                }
            }
        }
        // ctrl 池拆卸(fix 轮,V3-5 Stage B):任务收尾后显式 `reset` 清池
        // (端点随条目 drop,连接 close(0,"") 落线)——与 logout 在
        // `state.logout` 内的拆池同口径。**进程内 shutdown 必须等价于进程
        // 退出对对端的可见性**:不 reset 时池连接与逐连接 serve 任务在
        // 共享运行时里继续存活(僵尸),对端的 `conn_alive` 在 QUIC 空闲
        // 上界内恒真——kill/重启类 e2e(inbox_*/reinitiate 家族)里发送端
        // ①暖资格命中指向旧守护进程的死条目,暖臂 ③ 的 TAG 流被僵尸
        // serve「无等待槽」丢弃,而同身份的新守护进程在槽上空等,重试轮
        // 逐轮空转(WSL 五例实锤)。真实进程退出由 OS 关 socket(无 close
        // 帧,对端同样靠空闲超时显形)——进程内以 reset 显式收口对齐。
        self.state.ctrl().reset();
        // 剪切板镜像收口(V4-2 T5):serve/同步面已停(ctrl 池已拆),写
        // 线程 flush 屏障——此前全部变更落盘后再删启动锁;尽力而为屏障
        // (写线程滞留限时放行,不挂死收尾,clipboard::store::flush 注)。
        self.state.clipboard().flush();
        if let Err(err) = std::fs::remove_file(self.home.join(LOCK_FILE)) {
            tracing::warn!(%err, "删除启动锁失败");
        }
        Ok(())
    }
}

/// 监督循环单测(mock serve,不起真实监听):两败一挂起。
#[cfg(test)]
mod recv_default_tests {
    use super::{resolve_default_recv, resolve_recv_dir};
    use std::path::{Path, PathBuf};

    /// V3-2 §4:Windows 文档目录在场 → 默认收件目录 = 文档\MTDSS。
    /// 路径字面量全部用 `/` 中性分隔符、期望值用 join 计算——测试在
    /// Linux CI 与 Windows 本机都要逐字稳定(final review 后续:CI 抓出
    /// Windows 反斜杠字面量在 ubuntu 上 join 出 `/` 导致的假红)。
    #[test]
    fn resolve_default_recv_prefers_documents_mtdss() {
        let doc = Path::new("/users/u/documents");
        assert_eq!(
            resolve_default_recv(Some(doc.to_path_buf()), Path::new("/home")),
            doc.join("MTDSS"),
            "文档目录可用时默认落点必须为 文档\\MTDSS"
        );
    }

    /// 文档目录解析失败 → 回退旧默认 {home}/inbox(不劣化)。
    #[test]
    fn resolve_default_recv_falls_back_to_home_inbox() {
        let home = Path::new("/home");
        assert_eq!(
            resolve_default_recv(None, home),
            home.join("inbox"),
            "文档目录缺失时回退 {{home}}/inbox"
        );
    }

    /// 生产入口优先级链(final review C1:main.rs 必须经本面,不得自拼):
    /// --recv-dir 显式 > settings.recv_dir > 文档\MTDSS > {home}/inbox。
    /// 老用户已设目录零漂移;新装机落文档\MTDSS。
    #[test]
    fn resolve_recv_dir_priority_chain() {
        let home = Path::new("/home");
        let doc = PathBuf::from("/users/u/documents");
        assert_eq!(
            resolve_recv_dir(Some(PathBuf::from("/cli")), Some(PathBuf::from("/settings")), Some(doc.clone()), home),
            Path::new("/cli"),
            "显式 --recv-dir 最高优先"
        );
        assert_eq!(
            resolve_recv_dir(None, Some(PathBuf::from("/settings")), Some(doc.clone()), home),
            Path::new("/settings"),
            "settings.recv_dir 压过新默认(老用户不漂移)"
        );
        assert_eq!(
            resolve_recv_dir(None, None, Some(doc.clone()), home),
            doc.join("MTDSS"),
            "双缺省 → 文档\\MTDSS(生产兜底必须走 resolve_default_recv)"
        );
        assert_eq!(
            resolve_recv_dir(None, None, None, home),
            home.join("inbox"),
            "文档缺失 → {{home}}/inbox"
        );
    }
}

#[cfg(test)]
mod supervise_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// 前两次失败第三次挂起:监督循环应各重试一次(共 3 次进入 make_serve),
    /// 且自身永不返回(第三次挂起持续占用)。真实时钟:两次 1s 重试间隔
    /// 合计约 2s,外层 10s 有界收口(超时是预期路径,断言落在计数上)。
    #[tokio::test]
    async fn supervise_restarts_after_failures() {
        let count = Arc::new(AtomicUsize::new(0));
        let counter = count.clone();
        let sup = supervise_serve(PathBuf::from("mock-home"), move || {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            async move {
                if n < 2 {
                    Err(anyhow::anyhow!("mock failure #{n}"))
                } else {
                    // serve 的正常形态:不返回
                    std::future::pending::<()>().await;
                    unreachable!()
                }
            }
        });
        // 有界收口:正常即监督循环永不返回,超时是预期路径;断言此时计数
        // 已到 3(失败两次 + 第三次进入挂起态,不是又一轮重试)。
        let outcome = tokio::time::timeout(Duration::from_secs(10), sup).await;
        assert!(outcome.is_err(), "监督循环不得返回(第三次应挂起)");
        assert_eq!(
            count.load(Ordering::SeqCst),
            3,
            "失败两次后第三次应进入 make_serve(且不再退出)"
        );
    }
}


/// r70s #2:对账环(daemon 侧常驻)——启动 3s 首跑;此后 2s 轮询:
/// - IPC 连接数 0→1 翻转(App 回来)→ 立即对账;
/// - 每 60s 兜底一轮(**须有已连客户端**——r70v:无客户端时空转扫描在
///   CI 慢机(2 核分时,全套件并行)上与重哈希长任务抢阻塞线程池,
///   把 e2e 重发种子测试的 180s 预算推过线,四连红;门后无 App 的
///   测试/无头环境零干扰,生产语义不变——对账的消费面就是已连 App)。
async fn staging_reconcile_loop(state: Arc<DaemonState>) {
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    crate::jobs::staging_reconcile(state.clone()).await;
    let mut last_connected = mtdss_ipc::connected_clients() > 0;
    let mut since_periodic = std::time::Instant::now();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let connected = mtdss_ipc::connected_clients() > 0;
        let recovered = !last_connected && connected;
        last_connected = connected;
        let periodic = connected && since_periodic.elapsed() >= std::time::Duration::from_secs(60);
        if recovered || periodic {
            since_periodic = std::time::Instant::now();
            crate::jobs::staging_reconcile(state.clone()).await;
        }
    }
}
