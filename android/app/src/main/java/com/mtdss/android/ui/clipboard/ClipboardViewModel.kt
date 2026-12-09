package com.mtdss.android.ui.clipboard

import com.mtdss.android.clipboard.ClipEntry
import com.mtdss.android.clipboard.currentCards
import com.mtdss.android.ipc.DirectoryDevice
import com.mtdss.android.ipc.IpcClient
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/**
 * 剪切板页视图模型(V4-2m Task 4;PC CurrentPage 数据面语义镜像,spec
 * §2.1 当前页):装载 = clipboard.list(tab=current)+ devices 快照并行
 * (devices 失败不拖累卡组,卡面回退裸 id/中性点色);entries 进**原始列
 * 表页**,卡组经 [currentCards](纯函数)客户端再投影——与 PC 同管道。
 *
 * - **翻面只动本地游标**:flipBy/flipTo 零 RPC(翻面绝不写系统剪切板,
 *   spec「翻面浏览不改写系统剪贴板」同语义),wrap 循环(首尾相接,
 *   PC R4n 同);
 * - **首拉失败落错误面**(带重试),复拉失败保旧数据(PC loadedRef 同构);
 * - 卡组缩水(重拉/删除后)翻面游标随装载归位(coerce 回现存末张,空组
 *   回顶),[ClipUi.topCard] 再钳一道,游标不悬空。
 */
class ClipboardViewModel(
    private val ipc: IpcClient,
    private val scope: CoroutineScope,
) {

    /**
     * 剪切板页 UI 态:[entries] = 投影后卡组(currentCards 产物,降序最新
     * 在前);[devices] = 设备快照(卡面点名/点色投影源);[flip] = 翻面
     * 游标(顶卡下标,wrap 后恒在界内);[loading]/[loadFailed] = 装载面。
     */
    data class ClipUi(
        val entries: List<ClipEntry> = emptyList(),
        val devices: List<DirectoryDevice> = emptyList(),
        val flip: Int = 0,
        val loading: Boolean = false,
        val loadFailed: Boolean = false,
    ) {

        /** 当前显示卡(翻面游标所指;卡组缩水/空组钳制,不悬空)。 */
        fun topCard(): ClipEntry? {
            if (entries.isEmpty()) return null
            return entries[flip.coerceIn(0, entries.size - 1)]
        }
    }

    private val _state = MutableStateFlow(ClipUi())

    // 写态线程约定(评审 Fix1 Minor-2 注):本 VM 全部写入都在 scope(Main.
    // immediate)单线程上,read-modify-write(`_state.value = _state.value
    // .copy`)两读一写之间无挂起点 = 无竞态窗;未来若在 IO 调度器上写态,
    // 须改 MutableStateFlow.update{}(CAS)或收敛回主线程,不得照抄本形。

    val state: StateFlow<ClipUi> = _state.asStateFlow()

    /** 已成功装载过(复拉失败保旧,首拉失败落错误面——PC loadedRef 同构)。 */
    private var loaded = false

    init {
        // 页面挂载即装载(PC refreshKey 重挂整拉同构;VM 生命周期 = 屏面)
        reload()
    }

    /**
     * 整单重拉:devices 快照与 current 列表并行(devices 失败静默不覆盖
     * 既有命名,PC 同口径);列表成功 = 投影落卡组 + 清错误面,失败 =
     * 无旧数据落错误面 / 有旧数据静默保旧。装载不改翻面游标(缩水由
     * [ClipUi.topCard] 钳制)。
     */
    fun reload() {
        _state.value = _state.value.copy(loading = true)
        scope.launch {
            ipc.devices().fold(
                onSuccess = { r -> _state.value = _state.value.copy(devices = r.devices) },
                onFailure = { /* 快照失败不拖累卡组:保既有命名,卡面回退裸 id */ },
            )
        }
        scope.launch {
            ipc.clipList(TAB_CURRENT, FILTER_ALL, Q_NONE, OFFSET_HEAD, PAGE_LIMIT).fold(
                onSuccess = { page ->
                    loaded = true
                    val cards = currentCards(page.entries)
                    // 翻面游标随新卡组归位(缩水钳回现存末张,空组回顶):
                    // state.flip 恒为有效下标,渲染面无需再钳
                    val flipped = _state.value.flip.coerceIn(0, (cards.size - 1).coerceAtLeast(0))
                    _state.value = _state.value.copy(
                        entries = cards,
                        flip = flipped,
                        loading = false,
                        loadFailed = false,
                    )
                },
                onFailure = {
                    _state.value = _state.value.copy(
                        loading = false,
                        loadFailed = !loaded, // 有旧数据静默保旧,首拉失败落错误面
                    )
                },
            )
        }
    }

    /**
     * 翻面([delta] = ±1,循环 wrap 首尾相接,PC R4n 同)。**零 RPC**——
     * 翻面浏览绝不写系统剪切板;≤1 张卡不响应。
     */
    fun flipBy(delta: Int) {
        val n = _state.value.entries.size
        if (n <= 1) return
        val s = _state.value
        _state.value = s.copy(flip = ((s.flip + delta) % n + n) % n)
    }

    /** 翻到指定卡(下层 ghost 卡点按;越界钳制,空组吞掉)。 */
    fun flipTo(index: Int) {
        val n = _state.value.entries.size
        if (n == 0) return
        _state.value = _state.value.copy(flip = index.coerceIn(0, n - 1))
    }

    companion object {
        /** current 页签字面(daemon clipboard.list tab 臂)。 */
        private const val TAB_CURRENT = "current"
        /** 过滤不过(current 页投影 filter/q 不作用,既有缺省字面)。 */
        private const val FILTER_ALL = "all"
        /** 搜索不过(空串)。 */
        private const val Q_NONE = ""
        /** 页首偏移。 */
        private const val OFFSET_HEAD = 0L
        /** 页长(daemon 缺省 60,历史帽 200 内;首页足够)。 */
        private const val PAGE_LIMIT = 60L
    }
}
