package com.mtdss.android.clipboard

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.util.Log
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import com.mtdss.android.ipc.IpcClient
import java.security.MessageDigest
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

// ── 纯 JVM 面(无 android.*;宿主 ForegroundCaptureTest 直驱)──────────────

/**
 * 文字条目 id:sha256(文本 UTF-8 字节)hex 小写(64 字符)——与 daemon
 * crates/daemon/src/clipboard/model.rs `text_entry_id` 同域(同文同 id,
 * 异文异 id)。捕获去重闸([CaptureGate.shouldCapture] 的 lastId/echoIds
 * 键)与线上条目 id 同键域:客户端先算 id 再发 `clipboard.capture_text`,
 * daemon 侧 upsert 同 id 折叠。幂等廉价(每次 onResume 至多一次)。
 */
fun textEntryId(text: String): String = MessageDigest.getInstance("SHA-256")
    .digest(text.toByteArray(Charsets.UTF_8))
    .joinToString("") { "%02x".format(it.toInt() and 0xff) }

/** 文字捕获帽(字节;镜像 daemon `TEXT_CAPTURE_CAP`,恰帽必收、超帽拒)。 */
const val CLIP_TEXT_CAPTURE_CAP: Int = 1024 * 1024

/**
 * 前台捕获门(spec §3 的判定面,纯函数 + echo 表态;零 android 依赖):
 * - [shouldCapture]:null/空白 → null;UTF-8 字节 > [cap] → null(恰帽必
 *   收,daemon 同口径「拒收不截断」——客户端先行钳制,超帽根本不发 RPC);
 *   id == [lastId] → null(上轮已捕获同文,本地幂等闸);id ∈ [echoIds] →
 *   null(echo 抑制:同步写回刚写入系统剪贴板的条目,前台读回即自捕回环,
 *   spec §3「镜像桌面 note_remote_applied 语义,App 侧本地表」);否则透传
 *   原文。
 * - [noteEcho]/[trim]:echo 表维护(Task 8 同步写回写板成功后调用;
 *   ≤[ECHO_TABLE_CAP] 条环形,最老先退役)。
 *
 * 单测面 = 本对象;平台读板/接线见 [ForegroundCapture]。
 */
object CaptureGate {

    /** echo 表容量(环形;最老先退役)。 */
    const val ECHO_TABLE_CAP: Int = 32

    /** echo 表(同步写回入册;同 id 命中即抑制捕获)。 */
    private val echoes = ArrayDeque<String>()

    /**
     * 捕获判定(null = 跳过):语义顺序 = 先廉后贵(空/帽 → id 对账),
     * [idOf] 由调用方注入(恒 [textEntryId],参数化保留纯面可测性)。
     */
    fun shouldCapture(
        current: String?,
        lastId: String?,
        echoIds: Set<String>,
        idOf: (String) -> String,
        cap: Int,
    ): String? {
        if (current.isNullOrBlank()) return null
        if (current.toByteArray(Charsets.UTF_8).size > cap) return null
        val id = idOf(current)
        if (id == lastId) return null
        if (id in echoIds) return null
        return current
    }

    /** echo 入册(写板成功后调;入册后随手 [trim] 保环形帽)。 */
    @Synchronized
    fun noteEcho(id: String) {
        echoes.addLast(id)
        trim()
    }

    /** echo 表退役到帽内(超 [ECHO_TABLE_CAP] 最老先出;未超帽幂等不动)。 */
    @Synchronized
    fun trim() {
        while (echoes.size > ECHO_TABLE_CAP) echoes.removeFirst()
    }

    /** echo 表快照([shouldCapture] 的 echoIds 入参面)。 */
    @Synchronized
    fun echoIds(): Set<String> = echoes.toSet()

    /** 清表(登出/会话切换防陈旧 echo 误杀;单测隔离同用)。 */
    @Synchronized
    fun clearEchoes() {
        echoes.clear()
    }
}

// ── 平台接线面(lifecycle observer;android 面无 JVM 单测,决策已被门钉死)──

/**
 * 前台文字捕获(V4-2m Task 7;spec §3 裁定 #5):挂 Activity 生命周期,
 * `onResume → [readOnce]` 读一次系统剪贴板 —— 仅文字(非文字 mimetype 的
 * clip 静默跳过,Android 12+ 系统「已读取剪贴板」提示为系统行为,spec 已
 * 接受)→ 门([CaptureGate]:空/超帽/同 id/echo 命中全静默跳过)→
 * `clipCaptureText` fire-and-forget(失败静默不 toast,引擎侧自愈重连后
 * 的下次 resume 自然补捕)。
 *
 * 双闸在 [readOnce] 时刻现查(非挂载时刻):登录态([loggedIn],SessionVM
 * 权威)+ 引擎在位([engineUp],MtdssEngine Phase.RUNNING)——登录态在
 * 后台翻转(登出/被踢)先于重组到达的窗口由此兜住。
 *
 * **前台旗(Task 8 扩展)**:[isForeground] = ON_RESUME 置位 / ON_PAUSE
 * 清位(Activity 生命周期 ≥RESUMED 语义,无需 ProcessLifecycleOwner 依赖
 * ——控制器裁定),同步写回([SyncWriteBack])的决策入参;实例随 Task 8
 * 上提 Graph(app 级单例,AppNav 宿主改挂),旗 @Volatile 跨线程可见。
 *
 * iOS 同形注(spec §3,仅供后续波参照):scenePhase active 读一次,
 * UIPasteboard.string,系统弹「允许粘贴」——本文件不写 iOS 代码。
 */
class ForegroundCapture(
    /** 应用上下文(读 ClipboardManager;applicationContext 防活动实例泄漏)。 */
    private val context: Context,
    /** IPC 客户端供给缝(app 级单例)。 */
    private val ipc: () -> IpcClient,
    /** 登录态缝(graph.session.state.loggedIn;readOnce 双闸之一)。 */
    private val loggedIn: () -> Boolean,
    /** 引擎在位缝(MtdssEngine.status Phase.RUNNING;readOnce 双闸之二)。 */
    private val engineUp: () -> Boolean,
    /** fire-and-forget 协程域(app 级;成功回写 lastId 与 onResume 读侧
     *  跨线程,@Volatile 保可见)。 */
    private val scope: CoroutineScope,
    /** R6h:捕获开关缝(设置页「自动发送剪切板内容」;app 级缓存,设置
     * 面翻转时回填——readOnce 第三闸,未开时前台读板零 RPC)。 */
    private val captureEnabled: () -> Boolean = { true },
    /**
     * 前台回归沿(R3#2):后台→前台翻沿单发(冷启首入前台不算回归——
     * iOS scenePhase onChange 只报变化同象,双端口径一致);AppGraph 接线
     * 到 [SyncWriteBack.onForegroundReturn](锁屏/后台期错过的剪切板事件
     * 回归补发)。onHostResumed(挂载补读)不触发——宿主未离前台,非回归。
     */
    private val onForegroundReturn: () -> Unit = {},
) : DefaultLifecycleObserver {

    /** 最近一次成功捕获的文字条目 id(本地幂等闸;同 id 重读跳过,评审
     *  裁定:本地态自洽即可,不与 VM/store 对账耦合)。 */
    @Volatile
    private var lastId: String? = null

    /** 前台旗(Task 8 同步写回消费):ON_RESUME 置位/ON_PAUSE 清位,
     *  @Volatile 保 observer 回调线程与 app 域读侧跨线程可见。 */
    @Volatile
    private var foreground = false

    /** 前台旗读取(SyncWriteBack 决策入参缝;Activity ≥RESUMED 语义)。 */
    fun isForeground(): Boolean = foreground

    /** 曾离前台(ON_PAUSE 过至少一次;冷启首 onResume 不算「回归」)。 */
    @Volatile
    private var backgrounded = false

    /**
     * 会话级清(终审修复波 Finding 3;AppNav 登录态分支 onDispose 落点,
     * 与 CaptureGate.clearEchoes 同位):lastId 复位——旧会话的本地幂等闸
     * 记忆不带入新会话,重登录后同文首次前台读板不被误拦(此前 lastId 跨
     * 登出存活,同内容在新会话的首捕被静默吞)。
     */
    fun reset() {
        lastId = null
    }

    override fun onResume(owner: LifecycleOwner) {
        // R3#2 前台回归沿:曾离前台后再入 = 回归(冷启首入不算);先置旗
        // 再回调——补发拉取的决策读 isForeground 须见 true。读板先于补发
        // (与 iOS 同序,评审 M2):后台期的本地复制必先被同步读到,再轮
        // 到补发拉取的 RPC 往返——构造序而非时序巧合。
        val returning = backgrounded && !foreground
        foreground = true
        readOnce()
        if (returning) onForegroundReturn()
    }

    override fun onPause(owner: LifecycleOwner) {
        foreground = false
        backgrounded = true
    }

    /**
     * 宿主已 RESUMED 时补挂的入口(Task 8):observer 注册赶不上当轮
     * onResume(AppNav 挂载时宿主已前台,Task 7 既有补读面)——前台旗一并
     * 置位,否则同步写回在首次 pause/resume 前恒读 false 而全熄。
     */
    fun onHostResumed() {
        foreground = true
        readOnce()
    }

    /**
     * 读一次:双闸(登录 + 引擎在位)→ 读板 → 门 → fire-and-forget。
     * 任何一环不满足都静默返回(零 toast 零异常外泄,评审焦点 #2)。
     */
    fun readOnce() {
        if (!loggedIn() || !captureEnabled()) return
        attemptCapture()
        // R6j#2 根修:onResume 瞬间 ClipboardManager 可能尚未拿到窗口
        // 焦点上下文(后台回前台的系统时序——首次冷启动恰走 onHostResumed
        // 补读已过焦点窗,后台回切走本函数在焦点边缘)。800ms 后重试一
        // 次:若首次已捕获(shouldCapture 返回 null=同文跳过),重试零
        // 开销;若首次 null(焦点未就绪),重试补上。
        scope.launch {
            kotlinx.coroutines.delay(800)
            attemptCapture()
        }
    }

    /** 单次读板→门→发(读板 null/门跳 = 静默零 RPC)。 */
    private fun attemptCapture() {
        if (!loggedIn() || !captureEnabled()) return
        val current = readClipboardText() ?: return
        val toCapture = CaptureGate.shouldCapture(
            current, lastId, CaptureGate.echoIds(), ::textEntryId, CLIP_TEXT_CAPTURE_CAP,
        ) ?: return
        Log.i(TAG, "前台捕获文字 ${toCapture.length} chars lastId=${lastId ?: "null"}")
        scope.launch {
            ipc().clipCaptureText(toCapture).fold(
                onSuccess = { lastId = textEntryId(toCapture) },
                onFailure = { Log.w(TAG, "capture_text 失败(静默降级): ${it.message}") },
            )
        }
    }

    /**
     * 读系统剪贴板文字(尽力面):无 ClipboardManager / 空板 / **非文字
     * mimetype**(URI-only、纯图片——coerceToText 对 URI 项会回退 URI 字符
     * 串,不判 mime 会把 URI 误当文字捕获)/ coerce 失败 / 读板异常 → 全
     * 归 null 静默跳过(不抛不崩)。文字 mimetype 判 text/plain 与
     * text/html 双臂(富文本 clip 双 mime 并存,取首项 coerce)。
     */
    private fun readClipboardText(): String? = try {
        val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
            ?: return null
        val clip = cm.primaryClip ?: return null
        val desc = clip.description
        val textMime = desc.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) ||
            desc.hasMimeType(ClipDescription.MIMETYPE_TEXT_HTML)
        if (!textMime) return null
        clip.getItemAt(0).coerceToText(context)?.toString()
    } catch (t: Throwable) {
        Log.w(TAG, "读剪贴板异常(静默跳过): ${t.message}")
        null
    }

    companion object {
        private const val TAG = "ClipCapture"
    }
}
