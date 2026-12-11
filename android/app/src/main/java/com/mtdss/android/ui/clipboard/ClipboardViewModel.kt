package com.mtdss.android.ui.clipboard

import com.mtdss.android.clipboard.ClipEntry
import com.mtdss.android.clipboard.DayGroup
import com.mtdss.android.clipboard.HistFilter
import com.mtdss.android.clipboard.currentCards
import com.mtdss.android.clipboard.filterByKind
import com.mtdss.android.clipboard.groupByDay
import com.mtdss.android.ipc.DirectoryDevice
import com.mtdss.android.ipc.IpcClient
import com.mtdss.android.ipc.MtdssEvent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * 剪切板页视图模型(V4-2m Task 4 当前页 + Task 5 历史页;PC CurrentPage/
 * HistoryPage 数据面语义镜像):装载 = clipboard.list(tab=current)+
 * devices 快照并行(devices 失败不拖累卡组,卡面回退裸 id/中性点色);
 * entries 进**原始列表页**,卡组经 [currentCards](纯函数)客户端再投影
 * ——与 PC 同管道。
 *
 * 当前页:
 * - **翻面只动本地游标**:flipBy/flipTo 零 RPC(翻面绝不写系统剪切板,
 *   spec「翻面浏览不改写系统剪贴板」同语义),wrap 循环(首尾相接,
 *   PC R4n 同);
 * - **首拉失败落错误面**(带重试),复拉失败保旧数据(PC loadedRef 同构);
 * - 卡组缩水(重拉/删除后)翻面游标随装载归位(coerce 回现存末张,空组
 *   回顶),[ClipUi.topCard] 再钳一道,游标不悬空。
 *
 * 历史页(Task 5,PC HistoryPage 同构):
 * - **kind 片客户端过滤**(四臂,daemon filter 枚举无 image 臂且 text 臂
 *   含位图——[HistFilter] 注钉面),切片零 RPC;**q 交 daemon**(全文
 *   子串,客户端只见 4 KiB 预览复滤会错杀帽外命中),尾沿 300ms 去抖后
 *   整单重拉(offset 0);
 * - **续载 = offset 位置游标**(按原始页长推进,展示层 id 去重——游标若
 *   按去重后条数走,浏览中途头部插入会把窗口钉进已见集,fresh=0 误耗尽
 *   楔死深分页,PC R1-3 同裁);窗全重影(fresh=0)且游标越过 total 落
 *   耗尽闸;续载失败静默保旧,再滚到底可重试(PC 同);
 * - 惰性装载:进历史页才首拉([histEnsureLoaded],PC 页面挂载装载同构);
 * - 删除(左滑)确认直达:clipDelete 成功本地摘行 + total-1(零整拉,
 *   滚动位不跳),位置游标随窗内行数扣减;失败保行(PC onDelete 同构)。
 *
 * 卡片动作(Task 6,IPC 臂收口):置顶 makeNewest(成功 = 回顶 + 两页整单
 * 重拉)/文件卡保存 saveFilesToInbox(transfer.start download 落收件箱,
 * 发起即回,进度归传输列表);平台写入面(ClipboardWriter)与 toast 反馈
 * 归 UI 层动作收口(ClipActionHub),VM 零 android 依赖不变。
 *
 * 实时刷新(Task 8,spec §4 折入裁定):[clipChanged] 事件流去抖(latest
 * -wins)后当前页 + 历史页整单重拉(他端/本机变更秒级跟线,PC CurrentPage
 * 同语义)。VM 生命周期 = 屏面(scope 随 ClipboardScreen 离场即撤,订阅随
 * 之消亡)——「仅页开时刷新」由生命周期天然成立,零额外门;历史未启动时
 * 不打扰惰性装载闸(histStarted 闸照走)。
 */
class ClipboardViewModel(
    private val ipc: IpcClient,
    private val scope: CoroutineScope,
    /** clipboard_changed 事件流(hub.clipboardChanged 分接;缺省空流 =
     *  不订阅——既有 JVM 单测缺省构造不受事件面影响)。 */
    clipChanged: Flow<MtdssEvent.ClipboardChanged> = emptyFlow(),
    /** 实时刷新去抖(尾沿;参数化保留纯面可测性,缺省同 PC 500ms)。 */
    private val liveDebounceMs: Long = LIVE_REFRESH_DEBOUNCE_MS,
) {

    /**
     * 剪切板页 UI 态。当前页:[entries] = 投影后卡组(currentCards 产物,
     * 降序最新在前);[devices] = 设备快照(卡面点名/点色投影源);[flip]
     * = 翻面游标(顶卡下标,wrap 后恒在界内);[loading]/[loadFailed] =
     * 装载面。历史页见各字段注(过滤/搜索/分页/分组)。
     */
    data class ClipUi(
        val entries: List<ClipEntry> = emptyList(),
        val devices: List<DirectoryDevice> = emptyList(),
        val flip: Int = 0,
        val loading: Boolean = false,
        val loadFailed: Boolean = false,
        /** 历史原始条目(daemon 降序,分页增量拼接,展示层不去重即入)。 */
        val histEntries: List<ClipEntry> = emptyList(),
        /** 历史 kind 片(客户端过滤臂;切换零 RPC 即时重投影)。 */
        val histFilter: HistFilter = HistFilter.ALL,
        /** 历史搜索输入面(TextField 绑定;effective q 去抖后落 [histQ])。 */
        val histQInput: String = "",
        /** 历史 effective q(去抖后;随 clipboard.list 下发)。 */
        val histQ: String = "",
        /** 历史按天分组([histFilter] 客户端过滤 → groupByDay 投影)。 */
        val histGroups: List<DayGroup> = emptyList(),
        /** 历史相对时间/分组基准(整拉成功时刻,不逐帧抖动,PC 同构)。 */
        val histNow: Long = 0L,
        /** 历史 daemon 过滤后全量计数(kind 片不作用,q 作用,footer 口径)。 */
        val histTotal: Long = 0L,
        /** 历史取数在途(首拉/续载共用;UI 门 + footer 面)。 */
        val histLoading: Boolean = false,
        /** 历史首拉失败(带重试;复拉失败静默保旧同当前页口径)。 */
        val histLoadFailed: Boolean = false,
        /** 历史耗尽闸(窗全重影且游标越过 total;续载/自动续载停)。 */
        val histEndReached: Boolean = false,
    ) {

        /** 当前显示卡(翻面游标所指;卡组缩水/空组钳制,不悬空)。 */
        fun topCard(): ClipEntry? {
            if (entries.isEmpty()) return null
            return entries[flip.coerceIn(0, entries.size - 1)]
        }

        /** 历史过滤后可见条目(kind 片;q 不复滤——帽外命中不错杀,PC 同钉面)。 */
        fun histVisible(): List<ClipEntry> = filterByKind(histEntries, histFilter)
    }

    private val _state = MutableStateFlow(ClipUi())

    // 写态线程约定(评审 Fix1 Minor-2 注):本 VM 全部写入都在 scope(Main.
    // immediate)单线程上,read-modify-write(`_state.value = _state.value
    // .copy`)两读一写之间无挂起点 = 无竞态窗;未来若在 IO 调度器上写态,
    // 须改 MutableStateFlow.update{}(CAS)或收敛回主线程,不得照抄本形。

    val state: StateFlow<ClipUi> = _state.asStateFlow()

    /** 已成功装载过(复拉失败保旧,首拉失败落错误面——PC loadedRef 同构)。 */
    private var loaded = false

    // 历史页私有面(全部仅 VM 单线程触;busy/seq 闸语义同 PC HistoryPage)。
    /** 历史页已启动(惰性装载闸;进页一次,重试走 histReload)。 */
    private var histStarted = false
    /** 历史取数在途(续载互斥闸,滚动连发不重发;首拉/续载共闸)。 */
    private var histBusy = false
    /** 历史已成功装载过(首拉失败落错误面判位)。 */
    private var histLoaded = false
    /** 历史位置游标(daemon offset 语义 = 已消费列表位置,原始页长推进)。 */
    private var histCursor = 0L
    /** 过期回应闸(q 重拉在场时,旧 q 的续载/重拉回应丢弃;单调序号)。 */
    private var histSeq = 0
    /** 历史删除在途(单槽;双击同行/多行并发删除互斥,PC busyId 同构)。 */
    private var histDeleteBusy = false

    init {
        // 页面挂载即装载(PC refreshKey 重挂整拉同构;VM 生命周期 = 屏面)
        reload()
        // 历史搜索去抖(尾沿 300ms,PC SEARCH_DEBOUNCE_MS 同值):输入停键
        // 才落 effective q → 整单重拉。输入面本身(TextField)不去抖即时回。
        scope.launch {
            _state.map { it.histQInput }
                .distinctUntilChanged()
                .debounce(HIST_Q_DEBOUNCE_MS)
                .collect { q ->
                    if (histStarted && q != _state.value.histQ) {
                        _state.value = _state.value.copy(histQ = q)
                        histReload()
                    }
                }
        }
        // 实时刷新(Task 8):clipboard_changed 尾沿去抖 → 两页整单重拉。
        // 事件无载荷消费需求(ids 集),恒整拉(重拉是既有幂等路径,过期回
        // 应闸/装载闸各页自理)。
        scope.launch {
            clipChanged
                .debounce(liveDebounceMs)
                .collect {
                    reload()
                    if (histStarted) histReload()
                }
        }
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

    // ── 历史页(Task 5;PC HistoryPage 数据面同构)───────────────────────────

    /**
     * 历史页惰性装载闸(进页调用,只首拉一次;PC 页面挂载装载同构)。重试
     * (错误面/耗尽后的重看)走 [histReload]。
     */
    fun histEnsureLoaded() {
        if (histStarted) return
        histStarted = true
        histReload()
    }

    /** kind 片切换(客户端过滤,零 RPC 即时重投影;同片幂等)。 */
    fun histSetFilter(filter: HistFilter) {
        val s = _state.value
        if (s.histFilter == filter) return
        _state.value = s.copy(histFilter = filter).withHistGroups()
    }

    /** 搜索输入(即时上面;effective q 由 init 的去抖 collector 落定后整拉)。 */
    fun histSetQInput(text: String) {
        _state.value = _state.value.copy(histQInput = text)
    }

    /**
     * 历史整单重拉(offset 0;首拉与 q 变化重拉共用):成功 = 原始列表页
     * /total/时间基准落位 + 游标归零重立 + 清耗尽闸;失败 = 无旧数据落错误
     * 面、有旧数据静默保旧(与当前页 loadedRef 同构)。过期回应(q 变化后
     * 的迟到回应)按 [histSeq] 丢弃;busy 在 finally 中由当期 seq 持有者清
     * (续载互斥不受陈旧滞留影响)。
     */
    fun histReload() {
        val my = ++histSeq
        histBusy = true
        _state.value = _state.value.copy(histLoading = true)
        scope.launch {
            try {
                ipc.clipList(TAB_HISTORY, FILTER_ALL, _state.value.histQ, OFFSET_HEAD, HIST_PAGE_LIMIT)
                    .fold(
                        onSuccess = { page ->
                            if (my != histSeq) return@launch
                            histLoaded = true
                            histCursor = page.entries.size.toLong() // 整拉归零重立位置游标
                            _state.value = _state.value.copy(
                                histEntries = page.entries,
                                histTotal = page.total,
                                histNow = System.currentTimeMillis(),
                                histLoading = false,
                                histLoadFailed = false,
                                histEndReached = false,
                            ).withHistGroups()
                        },
                        onFailure = {
                            if (my != histSeq) return@launch
                            _state.value = _state.value.copy(
                                histLoading = false,
                                histLoadFailed = !histLoaded, // 有旧数据静默保旧
                            )
                        },
                    )
            } finally {
                if (my == histSeq) histBusy = false
            }
        }
    }

    /**
     * 历史滚动续载:offset 取**位置游标**(已消费列表位置,非去重后条数
     * ——daemon offset 是位置语义,浏览中途头部插入/删除都会移位,拿条数
     * 当位置会把窗口钉进已见集,fresh=0 误耗尽楔死深分页,PC R1-3 同裁)。
     * id 去重只在展示层(重影行不上面);游标按**原始页长**推进,窗内重影
     * 由去重吞掉、窗后新条目照收。零新 id 且游标越过 total 才落耗尽闸
     * (自动续载防死循环;游标未尽时的零新页只说明窗内全是移位重影)。续
     * 载失败静默:已载面不动,再滚到底可重试(PC 同)。
     */
    fun histLoadMore() {
        val s = _state.value
        if (histBusy || s.histLoading) return
        if (s.histEntries.size >= s.histTotal) return
        if (histCursor >= s.histTotal) return // 游标越过列表尾(防御;PC offset≥total 同构)
        val my = ++histSeq
        histBusy = true
        _state.value = s.copy(histLoading = true)
        scope.launch {
            try {
                ipc.clipList(TAB_HISTORY, FILTER_ALL, _state.value.histQ, histCursor, HIST_PAGE_LIMIT)
                    .fold(
                        onSuccess = { page ->
                            if (my != histSeq) return@launch
                            val cur = _state.value
                            val seen = cur.histEntries.map { it.id }.toSet()
                            val fresh = page.entries.filter { it.id !in seen }
                            histCursor += page.entries.size // 原始页长推进,去重不回退
                            val endReached = fresh.isEmpty() && histCursor >= page.total
                            _state.value = cur.copy(
                                histEntries = cur.histEntries + fresh,
                                histTotal = page.total,
                                histLoading = false,
                                histEndReached = endReached,
                            ).withHistGroups()
                        },
                        onFailure = {
                            if (my != histSeq) return@launch
                            // 续载失败静默保旧(已载面不动),但**装载面必须
                            // 复位**——histLoading 恒真会把续载/自动续载双闸
                            // 永久堵死,「再滚到底可重试」落空(评审 Fix1 I-1);
                            // 下一次滚动/追页即真重试
                            _state.value = _state.value.copy(histLoading = false)
                        },
                    )
            } finally {
                if (my == histSeq) histBusy = false
            }
        }
    }

    /**
     * 历史左滑删除(确认直达,无确认框;PC onDelete 同构):clipDelete
     * 成功 = 本地摘行 + total-1(零整拉,滚动位不跳)+ 位置游标随窗内行数
     * 扣减(daemon 侧列表同步移位,被删行在已消费窗 [0,cursor) 内则游标
     * -1,否则下一窗首条被跳过);失败 = 保行不动([onDone] false,UI 面
     * toast + 滑回)。[onDone] 在 VM scope(Main.immediate)上回调——UI 侧
     * 可安全触发 toast/snapBack。[attempted] = 是否真发出了 RPC:删除在途
     * 单槽被闸 = 未尝试即回 (false, false),UI 免「删除失败」误导 toast
     * (评审 Fix1 Minor-1)。
     */
    fun deleteHist(id: String, onDone: (ok: Boolean, attempted: Boolean) -> Unit) {
        if (histDeleteBusy) {
            onDone(false, false)
            return
        }
        histDeleteBusy = true
        scope.launch {
            val ok = ipc.clipDelete(id).isSuccess
            if (ok) {
                val cur = _state.value
                val idx = cur.histEntries.indexOfFirst { it.id == id }
                if (idx >= 0 && idx < histCursor) histCursor -= 1
                _state.value = cur.copy(
                    histEntries = cur.histEntries.filterNot { it.id == id },
                    histTotal = (cur.histTotal - 1).coerceAtLeast(0L),
                ).withHistGroups()
            }
            histDeleteBusy = false
            onDone(ok, true)
        }
    }

    /** 历史分组重投影(kind 片过滤 → groupByDay;写态后随手一道)。 */
    private fun ClipUi.withHistGroups(): ClipUi = copy(histGroups = groupByDay(histVisible(), histNow))

    // ── 卡片动作(Task 6;IPC 面,平台写入/Toast 归 UI 层动作收口)─────────────

    /**
     * 置顶(「设为最新」,历史展开行发起):clip_make_newest 只翻
     * last_copied_ms 纯换序不写系统剪切板(IpcClient 同注);成功 = 当前页
     * 回顶(flip=0,PC onMakeNewest 回顶同构)+ 当前/历史两页整单重拉(卡
     * 序/行序已变;devices 快照顺带刷新,reload 既有语义)。失败保序不动。
     * busy 门由 UI 层动作单槽承担(hub 在途即拦),VM 不另设槽。
     */
    fun makeNewest(id: String, onDone: (ok: Boolean) -> Unit) {
        scope.launch {
            val ok = ipc.clipMakeNewest(id).isSuccess
            if (ok) {
                _state.value = _state.value.copy(flip = 0)
                reload()
                histReload()
            }
            onDone(ok)
        }
    }

    /**
     * 文件卡「保存」= 下载到收件箱(现有 transfer.start download 链,dir =
     * 收件箱哨兵,repo downloadToInbox 同口径:skip/overwrite 双空、cut 恒
     * false):paths = 成员真实路径,合成面「不可得」成员(path null,R4n)
     * 摘除,全空 = 无从拉取按失败收口(调用方 toast);发起成功即回(进度
     * = 传输列表既有行,卡面零进度,spec §2.1)。busy 门归 UI 层动作单槽。
     */
    suspend fun saveFilesToInbox(entry: ClipEntry): Boolean {
        val paths = entry.files.mapNotNull { it.path }
        if (paths.isEmpty()) return false
        return ipc.transferStartDownload(
            entry.originDevice,
            paths,
            INBOX_DIR,
            bytesTotalHint = entry.totalSize.takeIf { it > 0 },
        ).isSuccess
    }

    companion object {
        /** current 页签字面(daemon clipboard.list tab 臂)。 */
        private const val TAB_CURRENT = "current"
        /** history 页签字面(daemon clipboard.list tab 臂;缺省同值)。 */
        private const val TAB_HISTORY = "history"
        /** 过滤不过(current 页投影 filter/q 不作用,既有缺省字面)。 */
        private const val FILTER_ALL = "all"
        /** 搜索不过(空串)。 */
        private const val Q_NONE = ""
        /** 页首偏移。 */
        private const val OFFSET_HEAD = 0L
        /** 页长(daemon 缺省 60,历史帽 200 内;首页足够)。 */
        private const val PAGE_LIMIT = 60L
        /** 历史页长(控制器裁定 50;daemon 帽 200 内)。 */
        private const val HIST_PAGE_LIMIT = 50L
        /** 历史搜索去抖(尾沿,PC SEARCH_DEBOUNCE_MS 同值)。 */
        private const val HIST_Q_DEBOUNCE_MS = 300L
        /** 实时刷新去抖(尾沿;Task 8 折入裁定,PC clipboardwire 同值)。 */
        internal const val LIVE_REFRESH_DEBOUNCE_MS = 500L
        /** 收件箱哨兵(repo MtdssRepository.INBOX_DIR 单源直读)。 */
        private val INBOX_DIR = com.mtdss.android.data.MtdssRepository.INBOX_DIR
    }
}
