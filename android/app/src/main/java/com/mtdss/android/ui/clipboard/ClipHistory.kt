package com.mtdss.android.ui.clipboard

import android.widget.Toast
import androidx.compose.foundation.Image
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.mtdss.android.clipboard.ClipButton
import com.mtdss.android.clipboard.ClipEntry
import com.mtdss.android.clipboard.ClipFile
import com.mtdss.android.clipboard.ClipKind
import com.mtdss.android.clipboard.HistFilter
import com.mtdss.android.clipboard.clipSubtitle
import com.mtdss.android.clipboard.humanSize
import com.mtdss.android.clipboard.relTime
import com.mtdss.android.ipc.IpcClient
import com.mtdss.android.ui.common.SwipeActionSpec
import com.mtdss.android.ui.common.SwipeRevealRow
import com.mtdss.android.ui.theme.SynshuSemantic
import com.mtdss.android.ui.common.AppIcons
import com.mtdss.android.ui.common.VectorGlyph
import kotlinx.coroutines.launch

/**
 * 剪切板历史页(V4-2m Task 5;PC HistoryPage 移动端镜像,spec §2.2):
 * - 工具条 = kind 片四臂(全部/文字/文件/图片,**客户端过滤零 RPC**,
 *   ClipProject.HistFilter 注钉面)+ 搜索框(输入即时上面,effective q
 *   尾沿 300ms 去抖后整拉,VM 承担);
 * - 列表 = 按天分组粘头 LazyColumn(今天/昨天/yyyy-MM-dd,groupByDay
 *   纯函数)+ 行(kind 字形 + 一行摘要 + 设备点/名 + 相对时间)+ 滚动
 *   到底续载(offset 位置游标,VM 承担)+ 页脚计数(已加载 X/Y 条,
 *   total = daemon 过滤后计数,kind 片不作用,PC 同口径);
 * - 行展开 = 文字全文(clipGet,仅截断条目发,LRU 50 会话缓存,预览文本
 *   恒兜底)/ 文件清单(全名单内滚 + 前 4 缩略格共享 ThumbLoader)/ 位图
 *   居中渲染(thumbs[0],限高 contain);
 * - 左滑删除(SwipeToDismissBox 确认直达):clipDelete 成功本地摘行 +
 *   toast「已删除」;失败 toast「删除失败」+ 滑回原位保行(PC 无确认框
 *   同裁;回执失败可见);
 * - 行动动作钮(Task 6):展开行 文字/位图「复制」+ 全行「设为最新」
 *   (hub 单槽在途即禁;成功 toast「剪切板已更新」+ 收起展开 + 回顶,
 *   PC onMakeNewest 同构)。
 *
 * 归属设备恒显 origin_device(R4r);点名/点色 = devices 快照投影,缺该
 * 设备回退裸 id/中性点色(当前页同口径)。空态三词:暂无历史条目 /
 * 加载中…(过滤后无可见行但未装尽,自动续载在追)/ 无匹配条目(装尽仍
 * 无命中;PC 三分词同构)。
 */

// ── 全文缓存(clipGet 结果;PC fullTextCache 同炉:成功才入缓,帽 50)──────

/**
 * 展开行文字全文缓存(模块级,key = 条目 id):get 臂全文按 id 不可变,
 * 成功才长驻(失败不入缓——传输错重试可得,负缓存只该给 ThumbLoader 的
 * 防风暴面);帽 50 访问序 LRU(LinkedHashMap accessOrder 淘汰,评审
 * Fix1 Minor-3 词面订正),展开往返不重取。读/写各自 synchronized 块内
 * (peek 组合期主线程直读,与 load 的落缓互斥)。
 */
internal object FullTextLoader {

    /** 缓存帽(条;PC FULL_TEXT_CACHE_CAP 同值)。 */
    private const val CAP = 50

    private val cache = object : LinkedHashMap<String, String>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, String>): Boolean =
            size > CAP
    }

    /** 组合期直读(命中即全文,零 RPC)。 */
    fun peek(id: String): String? = synchronized(cache) { cache[id] }

    /** 取全文(命中零 RPC;失败 = null 不入缓,预览文本兜底)。 */
    suspend fun load(ipc: IpcClient, id: String): String? {
        synchronized(cache) { cache[id] }?.let { return it }
        val text = ipc.clipGet(id).getOrNull() ?: return null
        synchronized(cache) {
            cache[id] = text
            while (cache.size > CAP) {
                val eldest = cache.keys.firstOrNull() ?: break
                cache.remove(eldest)
            }
        }
        return text
    }

    /**
     * 清缓存(终审修复波 Finding 4;AppNav 登录态分支 onDispose 落点):
     * 上会话的全文缓存不带入新会话——同 id 文字条目跨会话仍同文,清表是
     * 会话边界卫生(容量复位 + 不持旧会话取数物),防长期驻留无界会话物。
     */
    fun clear() = synchronized(cache) { cache.clear() }
}

// ── 页面 ────────────────────────────────────────────────────────────────────

/** 续载触发余量(可见项距列表尾 ≤2 行即拉,视口不足一屏也覆盖)。 */
private const val LOAD_MORE_TAIL = 2

/**
 * 历史页(壳内剪切板页「历史」签调用;[vm]/[state] 由屏面持有,
 * [ipc] = 展开行全文/缩略图取数缝,[actions] = 卡片动作收口——展开行
 * 复制/设为最新(Task 6)同走 hub 单槽)。
 */
@Composable
internal fun ClipHistoryPage(
    vm: ClipboardViewModel,
    state: ClipboardViewModel.ClipUi,
    ipc: IpcClient,
    actions: ClipActionHub,
    modifier: Modifier = Modifier,
) {
    // 惰性装载(进页一次;PC 页面挂载装载同构)
    LaunchedEffect(Unit) { vm.histEnsureLoaded() }
    // 设备点名/点色投影(origin_device 归属 R4r;快照缺该设备回退裸 id/中性点)
    val nameById = remember(state.devices) {
        state.devices.associate { it.deviceId to (it.name ?: it.deviceId) }
    }
    val hexById = remember(state.devices) { deviceColorHexMap(state.devices) }
    // 续载触发面:滚动到底(LazyListState 派生,距尾 ≤2 行)或过滤后无可见
    // 行而未装尽(自动续载,PC 钉面补丁同构——kind 片把首屏滤空后滚动面无
    // 从触发)。耗尽闸/取数闸由 VM.histLoadMore 再拦一道。
    val listState = rememberLazyListState()
    val nearEnd by remember {
        derivedStateOf {
            val info = listState.layoutInfo
            val last = info.visibleItemsInfo.lastOrNull()?.index ?: -1
            info.totalItemsCount > 0 && last >= info.totalItemsCount - LOAD_MORE_TAIL
        }
    }
    LaunchedEffect(
        nearEnd,
        state.histEntries,
        state.histTotal,
        state.histFilter,
        state.histLoading,
        state.histEndReached,
    ) {
        if (state.histLoading || state.histEndReached || state.histLoadFailed) return@LaunchedEffect
        if (state.histEntries.size >= state.histTotal) return@LaunchedEffect
        if (nearEnd || state.histGroups.isEmpty()) vm.histLoadMore()
    }

    Column(modifier.fillMaxWidth()) {
        HistToolbar(vm, state)
        when {
            state.histLoadFailed -> HistErrorFace(onRetry = vm::histReload, Modifier.weight(1f))
            state.histLoading && state.histEntries.isEmpty() ->
                CenterFace("加载中…", Modifier.weight(1f))
            state.histGroups.isEmpty() -> HistEmptyFace(state, Modifier.weight(1f))
            else -> HistList(vm, state, ipc, actions, nameById, hexById, listState, Modifier.weight(1f))
        }
    }
}

// ── 工具条(kind 片 + 搜索)─────────────────────────────────────────────────

/** 工具条(kind 片四臂 + 搜索框;全分态常驻,PC 同)。 */
@Composable
private fun HistToolbar(vm: ClipboardViewModel, state: ClipboardViewModel.ClipUi) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        HistFilter.entries.forEach { f ->
            val active = state.histFilter == f
            Box(
                Modifier
                    .clip(RoundedCornerShape(999.dp))
                    .background(
                        if (active) MaterialTheme.colorScheme.surfaceContainer else Color.Transparent,
                    )
                    .clickable(onClickLabel = f.label) { vm.histSetFilter(f) }
                    .padding(horizontal = 11.dp, vertical = 5.dp),
            ) {
                Text(
                    f.label,
                    color = if (active) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                    fontSize = 12.sp,
                    fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
                )
            }
        }
        // 搜索框(PC searchStyle 同形:细边圆角;输入即时上面,去抖在 VM)。
        // R3#4:吞余宽——此前前置 Spacer(weight)与框的 weight 平分剩余空
        // 间,框只剩半宽(iOS searchField maxWidth:.infinity 铺满,同病根
        // R6 tab 文本),撤 Spacer 后框独吞余宽。
        Box(
            Modifier
                .weight(1f)
                .height(30.dp)
                .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(9.dp))
                .padding(horizontal = 8.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            if (state.histQInput.isEmpty()) {
                Text(
                    "搜索历史…",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    fontSize = 12.5.sp,
                )
            }
            BasicTextField(
                value = state.histQInput,
                onValueChange = vm::histSetQInput,
                singleLine = true,
                textStyle = TextStyle(
                    color = MaterialTheme.colorScheme.onSurface,
                    fontSize = 12.5.sp,
                ),
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

// ── 列表(分组粘头 + 行 + 页脚)─────────────────────────────────────────────

/** 按天分组粘头 LazyColumn(今天/昨天/yyyy-MM-dd;组头 = surface 底粘顶)。 */
@Composable
private fun HistList(
    vm: ClipboardViewModel,
    state: ClipboardViewModel.ClipUi,
    ipc: IpcClient,
    actions: ClipActionHub,
    nameById: Map<String, String>,
    hexById: Map<String, String>,
    listState: androidx.compose.foundation.lazy.LazyListState,
    modifier: Modifier = Modifier,
) {
    // 展开单行互斥(页面态,saveable 旋转不丢;PC expandedId 同构)
    var expandedId by remember { mutableStateOf<String?>(null) }
    // R6f#3 左滑互斥槽:单揭示(新揭示/点他行翻 展开 即收前行的滑面)
    var revealedId by remember { mutableStateOf<String?>(null) }
    // R6k 直控收口槽:当前揭示行的 Animatable 收缩动作(揭示行注册/
    // 收口时清;点任何行 → HistList 直调——零信号传播链,确定性行为)
    var collapseRevealAction by remember { mutableStateOf<(() -> Unit)?>(null) }
    // 设为最新收口(Task 6):hub 单槽在途防重发;成功 = 回顶(PC
    // onMakeNewest 整单重拉后 scrollTo top 同构)+ onSettled(HistRow 收起)
    val settleScope = rememberCoroutineScope()
    fun onMakeNewest(entry: ClipEntry, onSettled: (Boolean) -> Unit) {
        actions.makeNewest(entry) { ok ->
            if (ok) settleScope.launch { listState.scrollToItem(0) }
            onSettled(ok)
        }
    }
    // R6l#1 用户钦定:日期分组可折叠(PC 同款;组头点击切换,收起时组
    // 内容不进组合;saveable 旋转不丢)。
    var collapsedGroups by rememberSaveable {
        mutableStateOf(setOf<String>())
    }

    LazyColumn(
        state = listState,
        modifier = modifier.fillMaxWidth(),
        contentPadding = PaddingValues(bottom = 4.dp),
    ) {
        state.histGroups.forEach { g ->
            val groupCollapsed = g.label in collapsedGroups
            stickyHeader(key = "h:${g.label}") {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .background(MaterialTheme.colorScheme.surface)
                        .clickable(onClickLabel = if (groupCollapsed) "展开 ${g.label}" else "收起 ${g.label}") {
                            // 点组头 → 切换折叠态(不可变 Set 替换;组头
                            // 点击同时收当前左滑揭示行——同 onToggle 纪律)
                            collapseRevealAction?.invoke()
                            collapseRevealAction = null
                            revealedId = null
                            collapsedGroups = if (groupCollapsed) {
                                collapsedGroups - g.label
                            } else {
                                collapsedGroups + g.label
                            }
                        },
                ) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 14.dp, vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            g.label,
                            Modifier.weight(1f),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Text(
                            if (groupCollapsed) "▸ ${g.entries.size}" else "▾",
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            fontSize = 11.sp,
                        )
                    }
                    HorizontalDivider(thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant)
                }
            }
            if (!groupCollapsed) items(g.entries, key = { it.id }) { e ->
                HistRow(
                    vm = vm,
                    entry = e,
                    now = state.histNow,
                    ipc = ipc,
                    actions = actions,
                    deviceName = nameById[e.originDevice] ?: e.originDevice,
                    dotColor = hexById[e.originDevice]?.let { hexColor(it) }
                        ?: MaterialTheme.colorScheme.onSurfaceVariant,
                    expanded = expandedId == e.id,
                    onToggle = { id ->
                        // R6k 直控收口:先调当前揭示行的收缩动作(确定
                        // 性——零信号传播链),再清哨兵+翻展开。
                        collapseRevealAction?.invoke()
                        collapseRevealAction = null
                        revealedId = null
                        expandedId = if (expandedId == id) null else id
                    },
                    onRegisterCollapse = { action -> collapseRevealAction = action },

                    onMakeNewest = ::onMakeNewest,
                    collapseSignal = revealedId != null && revealedId != e.id,
                    onRevealChange = { showing -> revealedId = if (showing) e.id else null },
                )
            }
        }
        item(key = "footer") {
            Box(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 10.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    "已加载 ${state.histEntries.size}/${state.histTotal} 条",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    fontSize = 11.sp,
                )
            }
        }
    }
}

// ── 行(左滑删除 + 收起面 + 展开面)─────────────────────────────────────────

/** 收起行摘要(text = 预览文本;files/image = clipSubtitle 词面,裁定)。 */
private fun rowSnippet(e: ClipEntry): String = when (e.kind) {
    is ClipKind.Text -> e.text ?: ""
    is ClipKind.Files -> clipSubtitle(e)
    ClipKind.Image -> clipSubtitle(e) // 「图片 · 人读大小」同词单源
}

/** 行首 kind 字形(ClipCards 字形同炉:文字=文档/文件=目录/图片=相机)。 */
private fun kindGlyph(kind: ClipKind): ImageVector = when (kind) {
    is ClipKind.Text -> AppIcons.fileDoc
    is ClipKind.Files -> AppIcons.fileDir
    ClipKind.Image -> AppIcons.camera
}

/**
 * 历史行:左滑删除底(SwipeToDismissBox,确认直达)+ 收起面(kind 字形 +
 * 一行摘要 + 设备点名 + 相对时间)/ 展开面(surfaceContainerHigh 身:
 * 元行 clipSubtitle + kind 三分支 + 行动动作钮——文字/位图行「复制」+
 * 全行「设为最新」,Task 6 deferral 归还,ClipPillButton 胶囊复用)。
 * 删除成功行随本地摘行离场;失败 toast + reset() 滑回(保行,裁定)。
 * 删除在途本行拒新滑(VM 单槽再拦一道)。
 */
@Composable
private fun HistRow(
    vm: ClipboardViewModel,
    entry: ClipEntry,
    now: Long,
    ipc: IpcClient,
    actions: ClipActionHub,
    deviceName: String,
    dotColor: Color,
    expanded: Boolean,
    onToggle: (String) -> Unit,
    onMakeNewest: (ClipEntry, (Boolean) -> Unit) -> Unit,
    collapseSignal: Boolean = false,
    onRevealChange: (Boolean) -> Unit = {},
    /** R6k:直控收口注册面(揭示时注册收缩动作/收口时清)。 */
    onRegisterCollapse: ((() -> Unit)?) -> Unit = {},
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var deleting by remember(entry.id) { mutableStateOf(false) }
    // 删除执行体(点揭示钮;失败 toast,行留在)
    fun delete() {
        deleting = true
        vm.deleteHist(entry.id) { ok, attempted ->
            deleting = false
            if (ok) {
                Toast.makeText(context, "已删除", Toast.LENGTH_SHORT).show()
            } else if (attempted) {
                Toast.makeText(context, "删除失败", Toast.LENGTH_SHORT).show()
            }
        }
    }
    // R6k:Animatable 上提到 HistRow——onToggle 可直控收口(绕信号面,
    // 信号机制保留为兜底层)。
    val revealOffsetX = remember(entry.id) { Animatable(0f) }
    val revealScope = rememberCoroutineScope()
    // R6k 直控注册包装:揭示(true)→ 注册收缩动作;收口(false)→ 清槽
    val handleRevealChange: (Boolean) -> Unit = { showing ->
        onRevealChange(showing)
        if (showing) {
            onRegisterCollapse {
                revealScope.launch {
                    revealOffsetX.animateTo(0f, tween(200))
                }
            }
        } else {
            onRegisterCollapse(null)
        }
    }

    // R6e 用户钦定:换 [SwipeRevealRow](浏览行同款自绘皮肤)——左滑
    // 定宽(68dp)揭示删除钮**停驻**,不滑到最左;点钮才删。
    // R6j#1b:展开态禁左滑(actions 空 = 拖拽面不挂)。
    SwipeRevealRow(
        actions = if (expanded) emptyList() else listOf(
            SwipeActionSpec(
                label = "删除",
                tint = SynshuSemantic.Fail,
                // R3#6:白图标 18dp 回齐 SwipeRevealRow 规格与 iOS 18pt
                glyph = { VectorGlyph(AppIcons.actionDelete, 18.dp, Color.White) },
            ),
        ),
        onAction = { /* 点按钮 */ if (it == 0 && !deleting) delete() },
        modifier = Modifier,
        externalOffsetX = revealOffsetX,
        onRevealChange = handleRevealChange,
    ) {

        // R6#5 根修:前景行铺 surface 底——SwipeToDismissBox 的红删底
        // (backgroundContent)恒在前景之下,前景透明=整行透红;铺底后
        // 红只在左滑位移时露出(原设计语义)。
        Column(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surface)) {
            // 收起面头行(点按翻展开)
            Row(
                Modifier
                    .fillMaxWidth()
                    .clickable(onClickLabel = if (expanded) "收起" else "展开") { onToggle(entry.id) }
                    .padding(horizontal = 10.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(9.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                VectorGlyph(kindGlyph(entry.kind), 18.dp, MaterialTheme.colorScheme.onSurfaceVariant)
                Text(
                    rowSnippet(entry),
                    Modifier.weight(1f),
                    color = MaterialTheme.colorScheme.onSurface,
                    fontSize = 15.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Box(Modifier.size(7.dp).background(dotColor, CircleShape))
                Text(
                    deviceName,
                    Modifier.widthIn(max = 110.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    fontSize = 13.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    relTime(entry.lastCopiedMs, now),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    fontSize = 12.5.sp,
                    maxLines = 1,
                )
            }
            if (expanded) {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .padding(start = 8.dp, end = 8.dp, bottom = 6.dp)
                        .background(
                            MaterialTheme.colorScheme.surfaceContainerHigh,
                            RoundedCornerShape(8.dp),
                        )
                        .padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    // 元行唯此一处(clipSubtitle zh 单源;PC metaLine 同位)
                    Text(
                        clipSubtitle(entry),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        fontSize = 11.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    when (entry.kind) {
                        is ClipKind.Text -> TextFullBody(entry, ipc)
                        is ClipKind.Files -> FilesBody(entry, ipc)
                        ClipKind.Image -> ImageBody(entry, ipc)
                    }
                    // 行动动作钮(R6b 用户钦定:icon-only 右下,卡面同语言
                    // ⧉复制/⤒置顶):文字/位图行「复制」(文件行无——手机无
                    // 文件剪贴板,spec §4 口径)+ 全行「设为最新」。在途全钮
                    // 禁用(hub 单槽);成功收起展开+回顶(HistList 收口)
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(top = 4.dp), // R6d:与正文拉开净距,防浏览性点按误触钮
                        horizontalArrangement = Arrangement.spacedBy(7.dp, Alignment.End),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        when (entry.kind) {
                            is ClipKind.Text -> ClipHistIconButton(
                                glyph = AppIcons.actionCopy,
                                label = "复制",
                                enabled = !actions.busy,
                            ) { actions.copyText(entry) }
                            ClipKind.Image -> ClipHistIconButton(
                                glyph = AppIcons.actionCopy,
                                label = "复制",
                                enabled = !actions.busy,
                            ) { actions.dispatch(entry, ClipButton.COPY_IMAGE) }
                            is ClipKind.Files -> Unit
                        }
                        // R6h#4 用户钦定:图片行加「保存到相册」(卡面同款)
                        if (entry.kind == ClipKind.Image) {
                            ClipHistIconButton(
                                glyph = AppIcons.actionGallery,
                                label = "保存到相册",
                                enabled = !actions.busy,
                            ) { actions.dispatch(entry, ClipButton.SAVE_GALLERY) }
                        }
                        ClipHistIconButton(
                            glyph = AppIcons.actionToTop,
                            label = "设为最新",
                            enabled = !actions.busy,
                        ) {
                            onMakeNewest(entry) { ok ->
                                if (ok && expanded) onToggle(entry.id) // 收起展开(PC 同构)
                            }
                        }
                    }
                }
            }
        }
    }
}

/** 历史展开行 icon-only 动作钮(R6b:卡面 ClipIconButton 同形,30dp 圆角方)。 */
@Composable
private fun ClipHistIconButton(
    glyph: ImageVector,
    label: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val shape = RoundedCornerShape(9.dp)
    Box(
        Modifier
            .size(30.dp)
            // R3#6:busy 禁用降透明 0.5(卡面 ClipIconButton 同源,iOS
            // opacity 0.5 同位)
            .graphicsLayer { alpha = if (enabled) 1f else 0.5f }
            .clip(shape)
            .background(MaterialTheme.colorScheme.surfaceContainer, shape)
            .clickable(onClickLabel = label, enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        VectorGlyph(
            glyph,
            15.dp,
            if (enabled) MaterialTheme.colorScheme.primary
            else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

// ── 展开身三分支 ────────────────────────────────────────────────────────────

/** 展开正文高帽(PC FULL_BLOCK_MAX_PX 200 同值;全文/名单内滚)。 */
private val FullBlockMax = 200.dp
/** 文件展开缩略格数帽(裁定 ≤4;ThumbLoader 会话缓存去重)。 */
private const val FILE_THUMB_TILES = 4
/** 位图展开限高(PC ImageExpandedBody maxHeight 260 同值)。 */
private val ImageMaxHeight = 260.dp
/** 文件缩略格边长。 */
private val ThumbTileSize = 56.dp

/**
 * 文字展开身:全文块(仅截断条目发 clipGet,[FullTextLoader] 会话缓存,
 * 命中零发);预览文本恒兜底(full 未决/失败回落 list 页预览——评审 R1-2
 * 同构,取数中/失败不空块),小字缀在块下。
 */
@Composable
private fun TextFullBody(entry: ClipEntry, ipc: IpcClient) {
    var full by remember(entry.id) { mutableStateOf(FullTextLoader.peek(entry.id)) }
    var failed by remember(entry.id) { mutableStateOf(false) }
    LaunchedEffect(entry.id, entry.textTruncated) {
        if (entry.textTruncated && full == null) {
            val got = FullTextLoader.load(ipc, entry.id)
            if (got != null) full = got else failed = true
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            full ?: (entry.text ?: ""),
            Modifier
                .fillMaxWidth()
                .heightIn(max = FullBlockMax)
                .verticalScroll(rememberScrollState()),
            color = MaterialTheme.colorScheme.onSurface,
            fontSize = 12.5.sp,
            // R3#6:iOS 12.5pt + lineSpacing 7 ≈ 22(全文行距对齐)
            lineHeight = 22.sp,
        )
        if (entry.textTruncated && full == null) {
            Text(
                if (failed) "全文加载失败" else "全文加载中…",
                color = if (failed) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
                fontSize = 11.sp,
            )
        }
    }
}

/**
 * 文件展开身:缩略格带(前 [FILE_THUMB_TILES] 格,经共享 [rememberThumb],
 * 张数 = min(thumbsN, files.size, 4))+ 全名单(name+size 行,daemon 收录
 * 帽 ≤64,内滚)。
 */
@Composable
private fun FilesBody(entry: ClipEntry, ipc: IpcClient) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        val tiles = minOf(entry.thumbsN, entry.files.size, FILE_THUMB_TILES)
        if (tiles > 0) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                repeat(tiles) { i -> ThumbCell(ipc, entry.id, i, entry.files[i]) }
            }
        }
        Column(
            Modifier
                .fillMaxWidth()
                .heightIn(max = FullBlockMax)
                .verticalScroll(rememberScrollState()),
        ) {
            entry.files.forEach { f ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(vertical = 3.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        f.name,
                        Modifier.weight(1f),
                        color = MaterialTheme.colorScheme.onSurface,
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        humanSize(f.size),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        fontSize = 11.sp,
                    )
                }
            }
        }
    }
}

/** 文件缩略格(56dp;缩略缺席/失败 = 类型字形兜底,目录/文档分形)。 */
@Composable
private fun ThumbCell(ipc: IpcClient, id: String, index: Int, file: ClipFile) {
    val bitmap = rememberThumb(ipc, id, index)
    Box(
        Modifier
            .size(ThumbTileSize)
            .background(MaterialTheme.colorScheme.surfaceContainer, RoundedCornerShape(6.dp)),
        contentAlignment = Alignment.Center,
    ) {
        if (bitmap != null) {
            Image(
                bitmap = bitmap,
                contentDescription = file.name,
                Modifier.fillMaxSize(),
                contentScale = ContentScale.Crop,
            )
        } else {
            VectorGlyph(
                if (file.isDir) AppIcons.fileDir else AppIcons.fileDoc,
                18.dp,
                if (file.isDir) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** 位图展开身:thumbs[0] 居中等比(限高 contain;缺席/失败 = 图标回退)。 */
@Composable
private fun ImageBody(entry: ClipEntry, ipc: IpcClient) {
    val bitmap = rememberThumb(ipc, entry.id, 0)
    Box(
        Modifier
            .fillMaxWidth()
            .padding(vertical = 4.dp),
        contentAlignment = Alignment.Center,
    ) {
        if (bitmap != null) {
            Image(
                bitmap = bitmap,
                contentDescription = "位图预览",
                Modifier
                    .fillMaxWidth()
                    .heightIn(max = ImageMaxHeight),
                contentScale = ContentScale.Fit,
            )
        } else {
            // R3#6:占位换 mediaImage(原 placeholderBox=Inventory2 与球面
            // 百宝箱字形撞车;iOS `photo` 同位)
            VectorGlyph(AppIcons.mediaImage, 34.dp, MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

// ── 分态面 ──────────────────────────────────────────────────────────────────

/** 居中单行提示(装载中)。 */
@Composable
private fun CenterFace(text: String, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 12.5.sp)
    }
}

/** 首拉错误面(词面 + 重试;复拉成功即恢复,当前页同形)。 */
@Composable
private fun HistErrorFace(onRetry: () -> Unit, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text("加载失败", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 12.5.sp)
            TextButton(onClick = onRetry) { Text("重试") }
        }
    }
}

/**
 * 历史空态三词(PC 同构):史内无条目(total=0)→「暂无历史条目」;过滤
 * /搜索后无可见行但未装尽 →「加载中…」(自动续载在追,不会久停);装尽
 * 仍无命中 →「无匹配条目」。
 */
@Composable
private fun HistEmptyFace(state: ClipboardViewModel.ClipUi, modifier: Modifier = Modifier) {
    val noneYet = state.histTotal == 0L
    val stillHunting = state.histEntries.size < state.histTotal
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Text(
            when {
                noneYet -> "暂无历史条目"
                stillHunting -> "加载中…"
                else -> "无匹配条目"
            },
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            fontSize = 12.5.sp,
        )
    }
}
