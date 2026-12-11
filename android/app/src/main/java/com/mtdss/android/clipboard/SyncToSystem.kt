package com.mtdss.android.clipboard

import android.content.Context
import android.util.Log
import android.widget.Toast
import com.mtdss.android.ipc.IpcClient
import com.mtdss.android.ipc.MtdssEvent
import kotlin.coroutines.coroutineContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// ── 纯 JVM 决策面(零 android 依赖;宿主 SyncToSystemTest 直驱)─────────────

/**
 * 同步写回决策(V4-2m Task 8;spec §4 裁定 #6 的纯面):远端复制入库后
 * 前台自动写系统剪贴板,「写什么/写不写」一格一义:
 * - 非前台 → [Action.None](安卓 10+ 后台写板被系统拒,spec §4 前提);
 * - 文字 → [Action.WriteText](全支持保底;[ClipEntry.textTruncated] 的
 *   全文补取归执行端,决策只携带已知文本);
 * - 位图 → 能力位真 [Action.WriteImage](尽力,失败口径在写入期)/ 假
 *   [Action.ToastOnly] 降级(词面 [TOAST_IMAGE_DEGRADED],spec「不支持则
 *   不写,toast 提示去 App 内看」);
 * - 文件 → 恒 [Action.ToastOnly](手机无文件剪贴板,spec §4「点保存拉取」)。
 *
 * 词面单源:两枚 toast 文案常量随决策面走(单测钉死,执行端透传不重拼)。
 */
object SyncToSystem {

    /** 文件条目 toast(spec §4 原文;手机无文件剪贴板口径)。 */
    const val TOAST_FILES = "文件已入剪切板,点保存拉取"

    /** 位图降级 toast(不支持写入或写入失败的同款出口:条目已在册,指路相册)。 */
    const val TOAST_IMAGE_DEGRADED = "图片已同步,可保存到相册"

    /** 决策结果(执行端按臂分派)。 */
    sealed interface Action {

        /**
         * 「写板」类动作判定(WriteText/WriteImage;终审修复波空转闸
         * [WriteBackGate.shouldSkip] 的受闸面——ToastOnly/None 不受闸)。
         */
        val isWrite: Boolean
            get() = this is WriteText || this is WriteImage

        /** 写文字([text] = 入板文本,列表页条目为预览值,全文补取归执行端)。 */
        data class WriteText(val text: String) : Action

        /** 写位图(执行端取 thumbs[0] JPEG → ClipboardWriter.writeImage)。 */
        data object WriteImage : Action

        /**
         * 只提示不写板([kindLabel] = [ClipKind.label] 词源「文件/图片」,
         * [toast] = 词面单源常量,执行端透传)。
         */
        data class ToastOnly(val kindLabel: String, val toast: String) : Action

        /** 不动(非前台;防御:文字条目 text 缺席/空白不写空板)。 */
        data object None : Action
    }

    /**
     * 矩阵(spec §4 + 控制器裁定逐格;[foreground] = 宿主生命周期 ≥RESUMED
     * 现值,[canCopyImage] = 平台能力位——Android 无可靠写入预探针,调用方
     * 恒传 true,参数保留为纯面可测性,同 [ClipActions] 裁定)。
     */
    fun apply(entry: ClipEntry, foreground: Boolean, canCopyImage: Boolean): Action {
        if (!foreground) return Action.None
        return when (val kind = entry.kind) {
            is ClipKind.Text -> {
                val text = entry.text
                if (text.isNullOrBlank()) Action.None else Action.WriteText(text)
            }
            ClipKind.Image ->
                if (canCopyImage) {
                    Action.WriteImage
                } else {
                    Action.ToastOnly(kind.label, TOAST_IMAGE_DEGRADED)
                }
            is ClipKind.Files -> Action.ToastOnly(kind.label, TOAST_FILES)
        }
    }
}

/**
 * 写回空转闸(终审修复波 Finding 2,纯 JVM 面;宿主 WriteBackGateTest 直驱):
 * 同 id 条目的重复事件(引擎 clipboard_changed 对账期回灌/前台捕获入库回推
 * 等同内容重推)若已在上一轮**成功写入**系统剪贴板,则本轮跳过——不重发
 * setPrimaryClip、不弹降级 toast、无需重挂 echo(内容未变,前台读回仍命中
 * 旧 echo 表)。受闸面 = 「写」类动作([SyncToSystem.Action.isWrite]);
 * ToastOnly(文件指路)无写板记忆语义,同 id 照常提示。
 *
 * 记忆只在成功写入时落([noteWritten],失败不记 = 下一轮自然重试);
 * [reset] = 会话级清(登出 AppNav onDispose + 开关翻关 onSyncSetApplied
 * 两落点),防陈旧记忆误跳新会话同 id 条目。
 */
class WriteBackGate {

    /** 最近成功写入的条目 id(null = 本会话尚无写入;@Volatile 跨线程可见)。 */
    @Volatile
    private var lastWrittenId: String? = null

    /** 空转判定(true = 本轮静默跳过,无写无 toast 无 echo)。 */
    fun shouldSkip(id: String, action: SyncToSystem.Action): Boolean =
        id == lastWrittenId && action.isWrite

    /** 成功写入后记档(下一轮同 id 即命中空转闸)。 */
    fun noteWritten(id: String) {
        lastWrittenId = id
    }

    /** 会话级清(登出/开关翻关;旧记忆不跨会话/不跨开关窗存活)。 */
    fun reset() {
        lastWrittenId = null
    }
}

// ── 平台接线面(lifecycle/IPC/toast;决策已被矩阵钉死,执行端写板效果缝
//    注入,JVM 单测可测取消路径,iOS SyncWriteBack 同构)──────────────────────

/**
 * 同步写回环(V4-2m Task 8;spec §4 链路的 App 端执行端,app 级常驻,
 * FavoritesWatcher 构造即订阅同纪律):`event.clipboard_changed`(hub 分接)
 * → 双闸(登录 + 开关缓存)→ 拉 current 首条(daemon 条目按 last_copied_ms
 * 降序,offset0 limit1 = 全局最新)→ [SyncToSystem.apply] 纯决策 → 执行:
 * - WriteText:截断条目先 clipGet 取全文(**复制必须全量**,ClipActionHub
 *   同口径;失败回预览兜底)→ writeText(Main 直发,ClipboardManager 主
 *   线程亲和)→ 成功 [CaptureGate.noteEcho](echo 抑制防前台自捕回环,
 *   spec §3;文字条目 id 与 sha256(text) 同域,门表同键);
 * - WriteImage:clipThumb 取 thumbs[0] → writeImage(线程自包:IO 组装 +
 *   落板 Main,终审 F5 补齐——本环宿主 appScope=Default 亦正位)→ 成功仅
 *   记空转闸(**不挂 echo**——echo 域 sha256(text) 文字专属,图像 id 恒
 *   不入域 = 死键占 [CaptureGate.ECHO_TABLE_CAP] 帽环可挤掉活文字键;前台
 *   捕获仅文字,图像写回永不被再捕获,小轮 A F4 iOS 孪生对齐);失败 toast
 *   [SyncToSystem.TOAST_IMAGE_DEGRADED](尽力降级,条目已在册不重试风暴);
 * - ToastOnly:toast 透传(Main);None:零动作。
 * - 空转闸(终审修复波):同 id 条目已在本会话成功写入过([WriteBackGate])
 *   的重复「写」事件静默跳过(无写/toast/echo);记忆随登出/开关翻关清。
 *
 * 去抖 latest-wins:突发多事件取消旧在飞拉取,只写最终最新(单 Job 取消
 * 模式,控制器裁定);**取消收口**(iOS 小轮 A 评审 Important #1 孪生对齐):
 * 取消使在飞 IPC 挂起立抛,但已回值续跑的同步段不加闸会一路推进到副作用
 * ——每个 await 之后、写板/toast/记档/echo 之前 ensureActive 闸收口,败者
 * 零副作用(否则截断预览入板 + gate 记档毒化胜者同 id 误跳 + 位图伪降级
 * toast);开关缓存 = clipSyncGet 读一次(启动)+ 设置面回填
 * ([onSyncSetApplied]),缓存缺席时事件路径现读自愈(冷启动 IPC 未就绪窗)。
 *
 * 前台旗缝([foreground]):宿主 = [ForegroundCapture.isForeground](Task 8
 * 上提该实例至 Graph 的根因——观察者实例原局部于 AppNav 组合,跨层不可达;
 * ON_RESUME/ON_PAUSE 置清位,无需 ProcessLifecycleOwner 依赖,控制器裁定)。
 */
class SyncWriteBack(
    /** 应用上下文(写板/toast;applicationContext 防泄漏)。 */
    private val context: Context,
    /** IPC 客户端供给缝(app 级单例)。 */
    private val ipc: () -> IpcClient,
    /** 登录态缝(graph.session.state.loggedIn;登出后事件窗静默)。 */
    private val loggedIn: () -> Boolean,
    /** 前台旗缝(ForegroundCapture.isForeground;决策入参)。 */
    private val foreground: () -> Boolean,
    /** app 级协程域(订阅 + 在飞拉取;写板/toast 面切 Main)。 */
    private val scope: CoroutineScope,
    /** 事件源(hub.clipboardChanged 分接流)。 */
    events: Flow<MtdssEvent.ClipboardChanged>,
    /**
     * 文字写板效果缝(iOS SyncWriteBack 同构;缺省 = Main 直发
     * [ClipboardWriter.writeText]——ClipboardManager 主线程亲和,实机口径
     * 不变;JVM 单测注入收口缝,取消路径可测)。true = 写入成功。
     */
    private val writeText: suspend (String) -> Boolean =
        { text -> withContext(Dispatchers.Main) { ClipboardWriter.writeText(context, text) } },
    /**
     * 位图写板效果缝(iOS 同构;缺省 = [ClipboardWriter.writeImage] 线程
     * 自包,实机口径不变;JVM 单测注入收口缝)。true = 写入成功。
     */
    private val writeImage: suspend (ByteArray) -> Boolean =
        { bytes -> ClipboardWriter.writeImage(context, bytes) },
) {

    /** 开关缓存(null = 未读到权威值;事件路径现读补齐)。 */
    @Volatile
    private var syncEnabledCache: Boolean? = null

    /** 写回空转闸(终审修复波 Finding 2;同 id 成功写入过的重复事件静默跳过)。 */
    private val gate = WriteBackGate()

    /** 在飞拉取(latest-wins 闸;新事件取消旧 Job)。 */
    private var job: Job? = null

    init {
        refreshSyncEnabled()
        scope.launch {
            events.collect { onClipboardChanged() }
        }
    }

    /**
     * 开关缓存重读(启动路径;IPC 未就绪失败 = 缓存留 null,事件路径现读
     * 自愈,不另挂重连钩)。
     */
    fun refreshSyncEnabled() {
        scope.launch {
            ipc().clipSyncGet().fold(
                onSuccess = { syncEnabledCache = it },
                onFailure = { /* 静默:留 null,事件路径现读兜(尽力面) */ },
            )
        }
    }

    /**
     * 设置面翻转成功后的缓存回填(权威值已落 daemon settings,缓存直写——
     * 「toggle change 即知」,不等下一轮事件现读);翻关 = 写回记忆一并清
     * (终审修复波:关窗内不残留已写 id,重开不误跳)。
     */
    fun onSyncSetApplied(enabled: Boolean) {
        syncEnabledCache = enabled
        if (!enabled) gate.reset()
    }

    /**
     * 会话级清(终审修复波;AppNav 登录态分支 onDispose 落点,与
     * CaptureGate.clearEchoes 同位):写回记忆清——旧会话已写 id 不带入新
     * 会话,重登录后同 id 条目(同内容)应能重新写板。
     */
    fun reset() {
        gate.reset()
    }

    /** 事件入闸(latest-wins:取消旧在飞,新 Job 拉取执行)。 */
    fun onClipboardChanged() {
        job?.cancel()
        job = scope.launch { pullAndWrite() }
    }

    /**
     * 双闸 → 拉最新 → 决策 → 执行(全静默降级,零异常外泄;取消路径例外
     * ——CancellationException 即取消本体,launch 正常收口非异常泄漏)。
     *
     * **取消收口(latest-wins 败者尸身,iOS 小轮 A 评审 Important #1 孪生
     * 对齐)**:取消使在飞 IPC 挂起立抛(kotlin 取消语义),但已回值续跑的
     * 同步段不加闸会一路推进到副作用——每个 await 之后、任何副作用(写板/
     * toast/noteWritten/noteEcho)之前 [ensureActive] 闸收口,败者零副作用:
     * - 文字臂:clipGet 取消续走则回退**截断预览**写板 + gate 记档(胜者
     *   同 id 被 shouldSkip 误跳,板恒留 4KiB 预览违「复制必须全量」;echo
     *   环持全文 id 而板持预览 → 前台读板把预览当新条目收进,垃圾重卡);
     * - 位图臂:clipThumb 取消续走则 jpeg nil 落降级口径,**伪「图片已同步」
     *   toast**。
     */
    private suspend fun pullAndWrite() {
        if (!loggedIn()) return
        val enabled = syncEnabledCache ?: ipc().clipSyncGet().getOrNull()?.also {
            syncEnabledCache = it
        }
        coroutineContext.ensureActive() // 取消收口:缓存读后(败者不续走)
        if (enabled != true) return
        val entry = ipc().clipList(TAB_CURRENT, FILTER_ALL, Q_NONE, OFFSET_HEAD, LIMIT_ONE)
            .getOrNull()?.entries?.firstOrNull() ?: return
        coroutineContext.ensureActive() // 取消收口:current 首条拉取后
        when (val action = SyncToSystem.apply(entry, foreground(), CAN_COPY_IMAGE)) {
            is SyncToSystem.Action.WriteText -> {
                // 空转闸(终审修复波 Finding 2):同 id 已成功写入过的重复
                // 事件静默跳过——无写、无 toast、无 echo 重挂(前台读回仍
                // 命中旧 echo,无自捕回环面)
                if (gate.shouldSkip(entry.id, action)) return
                val text = if (entry.textTruncated) {
                    ipc().clipGet(entry.id).getOrNull() ?: action.text
                } else {
                    action.text
                }
                // 取消收口(文字臂):败者不写板/不记档/不挂 echo——防「截断
                // 预览入板 + gate 记档毒化胜者误跳 + echo 板面错位垃圾重卡」
                coroutineContext.ensureActive()
                val ok = text.isNotEmpty() && writeText(text)
                if (ok) {
                    gate.noteWritten(entry.id) // 空转闸记档(下一轮同 id 跳过)
                    CaptureGate.noteEcho(entry.id) // echo 抑制(spec §3,防自捕回环)
                    Log.i(TAG, "同步写回文字 ${text.length} 字")
                } else {
                    Log.w(TAG, "同步写回文字失败(静默降级)")
                }
            }

            SyncToSystem.Action.WriteImage -> {
                // 空转闸(同上;位图重复事件同内容不重写不重弹降级 toast)
                if (gate.shouldSkip(entry.id, action)) return
                val bytes = ipc().clipThumb(entry.id, 0).getOrNull()
                // 取消收口(位图臂):败者不写板/不记档/不弹伪降级 toast
                coroutineContext.ensureActive()
                val ok = bytes != null && writeImage(bytes)
                if (ok) {
                    gate.noteWritten(entry.id)
                    // 不挂 echo(F4:echo 域 sha256(text) 文字专属,图像 id
                    // 恒不入域 = 死键占 32 帽环可挤掉活文字键;前台捕获仅
                    // 文字,图像写回永不被再捕获)
                    Log.i(TAG, "同步写回位图")
                } else {
                    Log.w(TAG, "同步写回位图失败(尽力降级)")
                    toastOnMain(SyncToSystem.TOAST_IMAGE_DEGRADED)
                }
            }

            is SyncToSystem.Action.ToastOnly -> {
                Log.i(TAG, "同步写回跳过(${action.kindLabel}),toast 指路")
                toastOnMain(action.toast)
            }

            SyncToSystem.Action.None -> Unit
        }
    }

    /** toast 收口(Main;词面由决策面携带,此处只落系统 Toast)。 */
    private suspend fun toastOnMain(msg: String) {
        withContext(Dispatchers.Main) {
            Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
        }
    }

    companion object {
        private const val TAG = "ClipSync"
        /** current 页签字面(daemon clipboard.list tab 臂)。 */
        private const val TAB_CURRENT = "current"
        /** 过滤不过(current 页投影 filter/q 不作用,既有缺省字面)。 */
        private const val FILTER_ALL = "all"
        /** 搜索不过(空串)。 */
        private const val Q_NONE = ""
        /** 页首偏移。 */
        private const val OFFSET_HEAD = 0L
        /** 只取首条(daemon 条目 last_copied_ms 降序,首条 = 全局最新)。 */
        private const val LIMIT_ONE = 1L

        /** 位图写板能力位(控制器裁定:恒 true,失败口径在写入期)。 */
        private const val CAN_COPY_IMAGE = true
    }
}
