package com.mtdss.android

import android.app.Activity
import android.app.Application
import android.content.Context
import android.os.Bundle
import com.mtdss.android.clipboard.ForegroundCapture
import com.mtdss.android.clipboard.SyncWriteBack
import com.mtdss.android.data.MtdssEventHub
import com.mtdss.android.data.MtdssRepository
import com.mtdss.android.engine.MtdssEngine
import com.mtdss.android.fdpass.FdPassChannel
import com.mtdss.android.favorites.FavoritesStore
import com.mtdss.android.favorites.FavoritesWatcher
import com.mtdss.android.inbox.ContentResolverDocumentsFace
import com.mtdss.android.inbox.DocumentsFace
import com.mtdss.android.inbox.InboxGrantStore
import com.mtdss.android.inbox.InboxProvider
import com.mtdss.android.inbox.InboxStore
import com.mtdss.android.inbox.SafInboxStore
import com.mtdss.android.ipc.IpcClient
import com.mtdss.android.serve.MediaStorePhotoLibrary
import com.mtdss.android.serve.PhotoResponder
import com.mtdss.android.serve.RenditionResponder
import com.mtdss.android.serve.SeekResponder
import com.mtdss.android.serve.RootsSync
import com.mtdss.android.serve.SafExportCopy
import com.mtdss.android.serve.ServeResponder
import com.mtdss.android.serve.ThumbResponder
import com.mtdss.android.serve.photoPermissionGranted
import com.mtdss.android.send.ContentResolverSafFace
import com.mtdss.android.send.RootsStore
import com.mtdss.android.send.SafFace
import com.mtdss.android.send.SourceProvider
import com.mtdss.android.share.ShareFailureController
import com.mtdss.android.share.ShareQueueStore
import com.mtdss.android.ui.SessionViewModel
import com.mtdss.android.ui.browse.BrowseViewModeStore
import com.mtdss.android.ui.settings.SettingsPersistence
import com.mtdss.android.ui.settings.SettingsPrefs
import com.mtdss.android.ui.settings.SettingsViewModel
import com.mtdss.android.ui.tasks.TasksViewModel
import com.mtdss.android.update.UpdateController
import com.mtdss.android.update.UpdateInstaller
import com.mtdss.android.update.UrlConnectionHttpStack
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import java.io.File

/**
 * 应用级装配(单例;MtdssApplication.onCreate 初始化):IpcClient + 事件
 * hub + 仓库 + fdpass 查询通道 + 收件箱发布器 + 发送链(SAF 面/授权根账本/
 * 源应答 Provider)+ 任务面 VM + 更新编排器(T12)+ 会话/设置 VM + 快捷目录
 * store/watcher(T9,构造即订阅事件流)+ 前台捕获/同步写回(V4-2m T7/T8),
 * 一次构造、进程生命周期共享。
 *
 * **构造序即协议序**:hub 与 InboxProvider/SourceProvider 在此订阅事件流
 * (先于任何屏面动作——收件方向的发布/查询请求与发送方向的 startUpload 都
 * 不经本 App 界面即可触发,fs.publish / fs.query_dest / fs.request_source
 * 的订阅面必须是 app 级);SessionViewModel 随后发起首连(fast-fail,IpcClient
 * 自愈覆盖引擎冷启动间隙)。
 */
object AppGraph {

    @Volatile
    private var instance: Graph? = null

    fun init(context: Context): Graph =
        instance ?: synchronized(this) {
            instance ?: Graph(context).also { instance = it }
        }

    fun get(): Graph = instance ?: error("AppGraph 未初始化(MtdssApplication.onCreate 应先调用 init)")
}

/** 装配产物:屏面只经本对象取依赖,不直接构造。 */
class Graph(context: Context) {

    /** app 级协程域(与进程对齐;屏面级 VM 用各自 remember 域,见屏面)。 */
    val appScope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    /// r70q:照片桥专用调度器(独立 2 线程)——此前照片事件与缩略图解码
    /// 共享 Dispatchers.IO,大相册解码风暴(预热+远端磁贴)打满池后,相册
    /// 列表协程在 launch 队列饿死 300s+(实机华为:30s 拒答不触发 = 协程
    /// 没被调度;iOS 有解码闸无此患)。结构隔离:列表/导出永不被解码挤占。
    private val photoDispatcher: CoroutineDispatcher =
        java.util.concurrent.Executors.newFixedThreadPool(2) { r ->
            Thread(r, "mtdss-photo-bridge").apply { isDaemon = true }
        }.asCoroutineDispatcher()

    val ipc: IpcClient = IpcClient(MtdssEngine.daemonSocketFile(context), appScope)

    val hub: MtdssEventHub = MtdssEventHub(ipc, appScope)

    val repo: MtdssRepository = MtdssRepository(ipc)

    /// r58 网络变化桥(切网/回前台自愈的宿主信号面;MtdssApplication
    /// 构造后 start,MainActivity.onResume 触发 onAppResumed)。
    val networkBridge: NetworkChangeBridge = NetworkChangeBridge(context, appScope, ipc)

    /**
     * 备案前演练钩子(spec §7 自签 dev CA):{filesDir}/mtdss/dev-ca.pem
     * 候选路径,注入 LoginViewModel;生效闸(DEBUG + 文件存在)在 VM 侧。
     */
    val devCaPath: String = File(MtdssEngine.daemonHome(context), "dev-ca.pem").absolutePath

    /**
     * fdpass 查询通道(收件 0x04 在场查询 + 0x05 发布应答,P4a 起二合一):
     * fd 旁路,socket = {filesDir}/mtdss/fds.sock。daemon 侧 DestQueries 单
     * resolver 统一 id 计数器(spec §6.5),App 单通道单表;0x02 dest 通道已
     * 随收件 fd 桥退役——实例纪律改二(本通道 + 发送源 0x01 通道,见
     * FdPassChannel 类注释)。
     */
    val fdpassQuery: FdPassChannel = FdPassChannel(File(MtdssEngine.daemonHome(context), "fds.sock"), appScope)

    /** SAF 薄面(ContentResolver/DocumentsContract;发送链共用)。 */
    val saf: SafFace = ContentResolverSafFace(context)

    /**
     * 分享暂存队列(V3-4 §4.4 T15):App 私有暂存区 `{filesDir}/share`(
     * **引擎 home 外**——不进授权集、对端不可见;queue/<item>/files 两步
     * 拷贝 + meta.json,见 ShareQueueStore 类注释)。
     */
    val shareQueue: ShareQueueStore = ShareQueueStore(File(context.filesDir, "share"))

    /** 授权根账本(OPEN_DOCUMENT_TREE 持久授权;SharedPreferences 存储)。 */
    val roots: RootsStore = RootsStore(context, saf)

    /**
     * 收件箱 SAF 面(P4a-r2:收件操作整体迁至 SAF 授权树,spec §7)——
     * DocumentsContract 薄面(建目录/建文档/改名/删除/写句柄/扫描器,
     * 与发送链 SafFace 分立:收件须写授权树)。
     */
    val documents: DocumentsFace = ContentResolverDocumentsFace(context)

    /** 收件箱授权账本(ACTION_OPEN_DOCUMENT_TREE 持久授权,读写双旗;独立存储键)。 */
    val inboxGrant: InboxGrantStore = InboxGrantStore(context, documents)

    /** 收件箱存储(SAF 授权树实现;未授权时发布 Failed/查询 false 收口)。 */
    val inboxStore: InboxStore = SafInboxStore(documents, inboxGrant)

    /** 收件箱发布器(构造即订阅 fs.publish / fs.query_dest)。 */
    val inbox: InboxProvider = InboxProvider(ipc, fdpassQuery, appScope, inboxStore)

    /** 发送源应答编排(构造即订阅 fs.request_source;0x01 专用独立通道——同 socket 各自连接,见 SourceProvider 类注释)。分享暂存件(§4.4 T15)同通道应答:stage ref 经注入缝直开 App 私有暂存文件(不进授权集、对端不可见)。 */
    val source: SourceProvider = SourceProvider(
        roots,
        ipc,
        FdPassChannel(File(MtdssEngine.daemonHome(context), "fds.sock"), appScope),
        saf,
        appScope,
        stageFiles = { itemId, name -> shareQueue.openStagedSource(itemId, name) },
    )

    /**
     * 任务面 VM(T11,app 级:KEEP_SCREEN_ON 须在任意屏面期间由活任务驱动,
     * 追踪不随屏面进出重置)。构造即订阅 event.transfer(先于任何屏面动作),
     * 初拉经订阅闸;重发路由经 roots + saf(App 侧重建);分享暂存件重发起
     * 经 shareQueue 在场查询(V3-4 §4.4 T15,清扫窗内有效)。
     */
    val tasks: TasksViewModel = TasksViewModel(
        ipc,
        repo,
        roots,
        saf,
        appScope,
        stageFile = { itemId, name -> shareQueue.stagedFile(itemId, name) },
    )

    /**
     * 检查更新编排器(T12,spec §6;评审裁定①:App 自管,不走 daemon 任务
     * 面):基址/公钥为 BuildConfig 构建期注入(缺省空 = 未配置 fail-closed);
     * 下载落 app 私有 updates/ 目录,进度/重试在设置页呈现。
     */
    val update: UpdateController = UpdateController(
        dlBase = BuildConfig.MTDSS_DL_BASE,
        pubkeyHex = BuildConfig.MTDSS_UPDATE_PUBKEY,
        currentVersion = BuildConfig.VERSION_NAME,
        dir = File(context.filesDir, "updates"),
        http = UrlConnectionHttpStack(),
        installer = { apk -> UpdateInstaller.launch(context, apk) },
        scope = appScope,
    )

    /** 会话状态(app 级 VM,AppNav 路由依据;init 发起首连)。 */
    val session: SessionViewModel = SessionViewModel(repo, hub, appScope)

    /**
     * 设置/账号持久档(SharedPreferences "login"):登录屏 server/email 记忆
     * 与设置面改名/双开关(SettingsKeys 键面)同档——登录/设置共享的账号面。
     */
    private val settingsPrefs = context.getSharedPreferences("login", Context.MODE_PRIVATE)

    /**
     * 浏览视图形态记忆(V4-1 T22):SharedPreferences "browse" 单键
     * `browse_view_mode`(list|tiles)——浏览页「⋮」平铺/列表切换即时落档,
     * 跨次进页/进程重启记忆。app 级单例,全部浏览屏实例(远端/收件箱/快捷
     * 成员)共享同一档。
     */
    val browseViewMode: BrowseViewModeStore = BrowseViewModeStore(context)

    /**
     * 快捷目录 store(T9,spec §4.10;iOS FavoritesStore 语义镜像)。app 级
     * 单例 = SWR 缓存本体(重进瞬时/首绘缓存种子;数据_changed 整单重拉);
     * 登出 + 被踢清场归 [favoritesWatcher]。
     */
    val favorites: FavoritesStore = FavoritesStore(repo)

    /**
     * 快捷目录 watcher(T9;iOS T15 接线环镜像,构造即订阅):登录态投影
     * 翻转拉全量/清缓存;event.data_changed{favorites} 增量重拉(他 key
     * 忽略);event.device_evicted 清缓存。devices 快照迟到由 T10 消费面
     * 订阅 hub.devices 重算树。
     */
    val favoritesWatcher: FavoritesWatcher = FavoritesWatcher(
        store = favorites,
        loggedIn = session.state.map { it.loggedIn },
        hub = hub,
        scope = appScope,
    )

    /**
     * 前台文字捕获实例(V4-2m Task 7 建件;Task 8 上提 app 级单例):观察者
     * 挂/摘仍归 AppNav 登录态分支宿主(分支重组即挂/摘,行为不变)。上提
     * 根因 = 同步写回([SyncWriteBack])需读其前台旗(isForeground),原
     * 实例局部于组合跨层不可达——最小侵入 = 实例住 Graph、宿主改挂本实例
     * (控制器裁定「上提最小访问」档)。
     */
    /** R6h:捕获开关缓存(设置页「自动发送剪切板内容」;app 级单源,
     * ForegroundCapture 第三闸;默认 true——设置面打开时权威值回填)。 */
    val clipCaptureEnabled = java.util.concurrent.atomic.AtomicBoolean(true)

    /**
     * 前台回归补发中继盒(R3#2):clipCapture 先建、syncWriteBack 后建
     * (前台旗缝的构造序),回调闭包持盒延迟取——syncWriteBack 落位时
     * 正式接上([ForegroundCapture.onForegroundReturn] → [SyncWriteBack
     * .onForegroundReturn]);app 级单例,缝隙只接一次。
     */
    private val foregroundReturnSink = java.util.concurrent.atomic.AtomicReference<() -> Unit>({})

    val clipCapture: ForegroundCapture = ForegroundCapture(
        context = context.applicationContext,
        ipc = { ipc },
        loggedIn = { session.state.value.loggedIn == true },
        engineUp = { MtdssEngine.status.value.phase == MtdssEngine.Phase.RUNNING },
        scope = appScope,
        captureEnabled = { clipCaptureEnabled.get() },
        onForegroundReturn = { foregroundReturnSink.get().invoke() },
    )

    /**
     * 同步写回环(V4-2m Task 8;spec §4 裁定 #6):event.clipboard_changed
     * (hub 分接,按事件 ids 决策 R3#2)→ 登录/开关双闸 → 拉条目 →
     * SyncToSystem 纯决策 → 前台写板(成功 noteEcho 防自捕回环)/toast。
     * 构造即订阅 + clipSyncGet 启动读一次(FavoritesWatcher 同纪律);开关
     * 翻转经设置面回填(onSyncSetApplied),零轮询;前台回归沿经
     * [foregroundReturnSink] 接 clipCapture(R3#2 补发,构造尾落位)。
     */
    val syncWriteBack: SyncWriteBack = SyncWriteBack(
        context = context.applicationContext,
        ipc = { ipc },
        loggedIn = { session.state.value.loggedIn == true },
        foreground = clipCapture::isForeground,
        scope = appScope,
        events = hub.clipboardChanged,
    ).also { foregroundReturnSink.set(it::onForegroundReturn) }

    /**
     * 设置页 VM(V3-4 spec §3-8):账号信息 = 会话状态投影;收件箱 = SAF 授权
     * 状态/入口;更新面委托 update;信任目录 = 既有授权根账本(roots.set 引擎
     * 同步经 RootsStore.onChange → RootsSync,T14);设备名改名 + 双开关持久
     * (V3-4)经 settingsPrefs(SharedPreferences "login" 档,与登录屏
     * server/email 记忆同档)。
     */
    val settings: SettingsViewModel = SettingsViewModel(
        sessionState = session.state,
        appVersionName = BuildConfig.VERSION_NAME,
        appVersionCode = BuildConfig.VERSION_CODE,
        update = update,
        inboxGrant = inboxGrant,
        roots = roots,
        prefs = SettingsPrefs(object : SettingsPersistence {
            override fun getString(key: String): String? = settingsPrefs.getString(key, null)
            override fun putString(key: String, value: String) {
                settingsPrefs.edit().putString(key, value).apply()
            }
        }),
        scope = appScope,
    )

    // ── 服务桥(V3-4 §4.1/§4.3,T14:安卓服务桥正身)─────────────────────────

    /**
     * fdpass 服务通道(0x08/0x09/0x0A 单实例——daemon 侧 ServeBridge 单
     * request_id 计数器;与查询/源/照片通道合计四实例,见 FdPassChannel
     * 通道实例纪律)。
     */
    val fdpassServe: FdPassChannel = FdPassChannel(File(MtdssEngine.daemonHome(context), "fds.sock"), appScope)

    /** fdpass 照片通道(0x06/0x07 单实例——daemon 侧 PhotoBridge 单计数器;iOS 契约同号)。 */
    val fdpassPhoto: FdPassChannel = FdPassChannel(File(MtdssEngine.daemonHome(context), "fds.sock"), appScope)

    /**
     * fdpass seek 通道(V4-1 T8;0x0D 单实例——daemon 侧 SeekBridge 单
     * request_id 计数器;与源/查询/照片/服务通道合计五实例,FdPassChannel
     * 通道实例纪律)。
     */
    val fdpassSeek: FdPassChannel = FdPassChannel(File(MtdssEngine.daemonHome(context), "fds.sock"), appScope)

    /**
     * fdpass thumb 通道(V4-1 T9;0x0B 单实例——daemon 侧 ThumbBridge 单
     * request_id 计数器;与源/查询/照片/服务/seek 通道合计六实例,
     * FdPassChannel 通道实例纪律)。
     */
    val fdpassThumb: FdPassChannel = FdPassChannel(File(MtdssEngine.daemonHome(context), "fds.sock"), appScope)

    /**
     * fdpass rendition 通道(V4-1 T13;0x0C 单实例——daemon 侧
     * RenditionBridge 单 request_id 计数器;与源/查询/照片/服务/seek/thumb
     * 通道合计七实例,FdPassChannel 通道实例纪律)。
     */
    val fdpassRendition: FdPassChannel = FdPassChannel(File(MtdssEngine.daemonHome(context), "fds.sock"), appScope)

    /**
     * 服务桥应答器(fs.serve_list/export/delete → SAF;构造即订阅 + 挂载
     * 清扫 serve-tmp)。删除缝 = DocumentsFace(App 属主 SAF deleteDocument
     * = 硬删,MIUI 语义库口径);导出拷贝 = SafFace 只读句柄流拷贝等长对账。
     */
    val serveResponder: ServeResponder = ServeResponder(
        saf = saf,
        inboxGrant = { inboxGrant.treeUri() },
        roots = roots,
        serveDir = MtdssEngine.serveTmpDir(context),
        deletion = documents::deleteDocument,
        exportCopy = SafExportCopy(saf),
        channel = fdpassServe,
        ipc = ipc,
        scope = appScope,
    )

    /**
     * 照片桥应答器(fs.photo_list/export → MediaStore;构造即订阅 + 挂载
     * 清扫 photo-serve)。权限即数据面:未授权不应答(引擎侧根隐藏)——
     * 判定实时(每次应答前现查),请求时机 = 设置页/首用,对端浏览不弹窗。
     */
    val photoResponder: PhotoResponder = PhotoResponder(
        photos = MediaStorePhotoLibrary(context),
        serveDir = MtdssEngine.photoServeDir(context),
        channel = fdpassPhoto,
        ipc = ipc,
        scope = appScope,
        authorized = { photoPermissionGranted(context.applicationContext) },
        ioDispatcher = photoDispatcher, // r70q:专用线程(解码风暴隔离)
    )

    /**
     * 可 seek fd 源桥应答器(V4-1 T8;fs.request_seek → SAF/MediaStore 两源
     * 可 seek 只读 fd,0x0D seek 通道交付——预览按需读的手机源原语;拒开 =
     * 引擎落「导出再读」回退)。构造即订阅(SourceProvider 同纪律)。
     */
    val seekResponder: SeekResponder = SeekResponder(
        saf = saf,
        inboxGrant = { inboxGrant.treeUri() },
        roots = roots,
        photos = MediaStorePhotoLibrary(context),
        channel = fdpassSeek,
        ipc = ipc,
        scope = appScope,
    )

    /**
     * 缩略图桥应答器(V4-1 T9;fs.request_thumb → SAF/MediaStore 两源解码
     * 生成 ≤w 宽 JPEG 落 thumb-serve,0x0B thumb 通道交付——源端缩略图的
     * 安卓生成后端;拒答 = 引擎落既有回退,缩略图缺位只是降级)。构造即
     * 订阅 + 挂载清扫 thumb-serve(SeekResponder 同纪律)。
     */
    val thumbResponder: ThumbResponder = ThumbResponder(
        saf = saf,
        inboxGrant = { inboxGrant.treeUri() },
        roots = roots,
        photos = MediaStorePhotoLibrary(context),
        thumbDir = MtdssEngine.thumbServeDir(context),
        channel = fdpassThumb,
        ipc = ipc,
        scope = appScope,
    )

    /**
     * 转码桥应答器(V4-1 T13;fs.rendition_open/cancel → SAF/MediaStore 两
     * 源 → MediaCodec 解→编管线逐段产出 fMP4 段落 rendition-serve,0x0C
     * rendition 通道回执 + 段路径回告——源端视频转码的安卓生成后端;拒答/
     * 管线失败 = daemon 落 unsupported,查看端回退原流+海报)。构造即订阅
     * + 挂载清扫 rendition-serve(ThumbResponder 同纪律)。
     */
    val renditionResponder: RenditionResponder = RenditionResponder(
        saf = saf,
        inboxGrant = { inboxGrant.treeUri() },
        roots = roots,
        photos = MediaStorePhotoLibrary(context),
        renditionDir = MtdssEngine.renditionServeDir(context),
        channel = fdpassRendition,
        ipc = ipc,
        scope = appScope,
    )

    /**
     * roots.set 引擎同步(T14;T11 双 TODO 的接线本体):启动(连接就绪,
     * 含引擎重启重连补挂)/授权根变更(RootsStore.onChange)/登出清(空
     * 数组)三触发 → repo.rootsSet(收件箱 + 授权根,bridge + 可见)。
     */
    val rootsSync: RootsSync = RootsSync(
        roots = roots,
        push = { specs -> repo.rootsSet(specs) },
        loggedIn = session.state.map { it.loggedIn },
        connState = ipc.connectionState,
        scope = appScope,
    )

    // ── 分享暂存转交(V3-4 §4.4,T15)────────────────────────────────────

    /**
     * 分享转交控制器(传输列表失败行源 + 消费触发;发送闭包 = 桥式
     * startUpload,暂存件作源、App 作 0x01 应答,dir = 收件箱哨兵——与
     * iOS SendService.send 的全平台哨兵同口径):登录翻转/前台(activity
     * resumed,见下)/屏面打开三触发消费;登录前不动队列保等待态。
     */
    val shareFailures: ShareFailureController = ShareFailureController(
        store = shareQueue,
        loggedIn = session.state.map { it.loggedIn }
            .stateIn(appScope, SharingStarted.Eagerly, null),
        scope = appScope,
        send = { items, target ->
            repo.startUpload(items = items, to = target, dir = MtdssRepository.INBOX_DIR)
                .getOrThrow().jobId
        },
    )

    init {
        // 前台消费触发(T15:activity resumed 即视作前台——「打开 App 即
        // 自动发送」的等待件消费面;无 ProcessLifecycleOwner 依赖,零新增)
        (context as? Application)?.registerActivityLifecycleCallbacks(
            object : Application.ActivityLifecycleCallbacks {
                override fun onActivityResumed(activity: Activity) {
                    shareFailures.consumeIfNeeded()
                }

                override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit
                override fun onActivityStarted(activity: Activity) = Unit
                override fun onActivityPaused(activity: Activity) = Unit
                override fun onActivityStopped(activity: Activity) = Unit
                override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit
                override fun onActivityDestroyed(activity: Activity) = Unit
            },
        )
    }
}
