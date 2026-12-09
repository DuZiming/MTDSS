package com.mtdss.android.ui.clipboard

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import com.mtdss.android.Graph
import com.mtdss.android.ipc.IpcClient
import com.mtdss.android.ui.common.AppIcons
import com.mtdss.android.ui.common.VectorGlyph
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlin.math.abs

/**
 * 剪切板页(V4-2m Task 4 骨架 + 当前页翻卡;spec §2.1,PC CurrentPage 移动
 * 端镜像):顶栏(‹ 返回 + 标题 + ⚙ 设置位留 Task 8)+ 页签(当前/历史,
 * 历史位 Task 5 填)+ 当前页叠卡。
 *
 * 叠卡(PC R4m 用户钦定 C 方案「微旋牌堆」逐语义镜像):方形同尺寸卡居中
 * (边长 = min(宽, 高−储备),onSizeChanged 现测),顶卡完整,下层微旋错位
 * 露轮廓(±1.6°/−2° 两档几何,深于 2 定格),最多可视 4 层(更深的淡出);
 * **下层 = 纯表面 ghost 面无内容零取数**(PC R4n 同),点按 ghost 翻到该卡。
 * 翻面 = 上滑/下滑(detectVerticalDragGestures 累计过阈一档,单手势单翻闩
 * ——PC WHEEL_STEP/quiet 语义的触摸对应;循环 wrap 首尾相接)。
 * 翻面只动本地游标零 RPC(绝不写系统剪切板,spec §2.1 同语义)。
 *
 * 分态:首拉错误(带重试)/装载中/空组/叠卡(PC 同序)。卡面归属设备恒显
 * origin_device(R4r),点名/点色 = devices 快照投影,缺该设备回退裸 id/
 * 中性点色(PC 同口径)。
 */

/** 卡槽圆角(PC 卡面 10 同值)。 */
private val CardShape = RoundedCornerShape(10.dp)
/** 叠深可视上限(更深的淡出防重复边,PC MAX_PEEK 同值)。 */
private const val MAX_PEEK = 4
/** 叠位区底部储备(第二档 y 偏移 20 + 边缘余量,PC PEEK_RESERVE 同值)。 */
private val PeekReserve = 28.dp
/** 上滑翻面阈值(单手势累计过阈翻一档并闩住;PC WHEEL_STEP 的触摸当量)。 */
private val SwipeStep = 56.dp
/** 卡边下限(极窄窗退化面,不缩没)。 */
private val MinSide = 180.dp

/** 深度 → 微旋几何(PC R4m C 方案两档:深于 2 定格在第二档防糊成一团)。 */
private data class PeekGeom(val rot: Float, val dx: Dp, val dy: Dp)

private fun peekGeom(d: Int): PeekGeom = when {
    d <= 0 -> PeekGeom(0f, 0.dp, 0.dp)
    d == 1 -> PeekGeom(1.6f, 6.dp, 10.dp)
    else -> PeekGeom(-2f, (-4).dp, 20.dp)
}

/** 顶栏高(iOS BrowseNavBar/壳顶栏同量级)。 */
private val ClipTopBarHeight = 44.dp
/** ⚙ 圆钮 34dp(壳「···」同规格)。 */
private val GearButtonSize = 34.dp
/** 页签高。 */
private val ClipTabsHeight = 40.dp

/**
 * 剪切板页(壳内覆盖面调用;[graph] 取 IPC 客户端,[onClose] = 顶栏返回/
 * 系统返回的关页回调——开合态由壳(AppTabView)持有)。
 */
@Composable
fun ClipboardScreen(
    graph: Graph,
    onClose: () -> Unit,
) {
    // 系统返回 = 关页不弹壳(评审 Fix1 #1:处理器在页内而非壳级——本页
    // 组局晚于 tab 屏内容,BackHandler 派发最迟组局者先行,页挂载期间恒
    // 最优先;壳级注册会被 BrowseScreen/ProfileScreen 等后组局面反超,页
    // 开着按返回命中被遮屏的处理器,浏览位丢失)。关页回调仍壳持有
    // (clipOpen 在 AppTabView)。
    BackHandler { onClose() }
    // 屏面级协程域(DevicesScreen 同构:离场即撤,VM 随之失活)
    val scope = remember { CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate) }
    DisposableEffect(Unit) {
        onDispose { scope.cancel() }
    }
    val vm = remember { ClipboardViewModel(graph.ipc, scope) }
    val state by vm.state.collectAsState()
    // 页签:0 = 当前(Task 4)/ 1 = 历史(Task 5 填;saveable 旋转不丢)
    var tab by rememberSaveable { mutableIntStateOf(0) }
    // 相对时间基准 = 装载时刻(卡组变化即重算),不逐帧时钟抖动(PC 同构)
    val now = remember(state.entries) { System.currentTimeMillis() }

    Column(
        // 实体背景(壳内覆盖面:全盖 tab 面;safeDrawing 由 app 根单缝统一垫)
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface),
    ) {
        ClipTopBar(onBack = onClose)
        ClipTabs(tab, onSelect = { tab = it })
        if (tab == 0) {
            CurrentStackPage(vm, state, now, graph.ipc, Modifier.weight(1f))
        } else {
            HistoryPlaceholder(Modifier.weight(1f))
        }
    }
}

// ── 顶栏 / 页签 ─────────────────────────────────────────────────────────────

/** 顶栏:‹ 返回 + 标题「超级剪切板」(绝对居中)+ ⚙ 设置位(Task 8 接开关面)。 */
@Composable
private fun ClipTopBar(onBack: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .height(ClipTopBarHeight)
            .padding(horizontal = 18.dp),
    ) {
        Box(
            Modifier
                .align(Alignment.CenterStart)
                .size(20.dp, 30.dp)
                .clickable(onClickLabel = "返回") { onBack() },
            contentAlignment = Alignment.Center,
        ) {
            VectorGlyph(AppIcons.chevronLeft, 16.dp, MaterialTheme.colorScheme.primary)
        }
        Text(
            "超级剪切板",
            Modifier
                .align(Alignment.Center)
                .fillMaxWidth()
                .padding(horizontal = 100.dp), // 标题两侧净空(壳顶栏同构)
            color = MaterialTheme.colorScheme.onSurface,
            fontSize = 17.sp,
            fontWeight = FontWeight.SemiBold,
            textAlign = TextAlign.Center,
            maxLines = 1,
        )
        // ⚙ 设置位(Task 8 填:同步开关 + 悬浮球显隐;本任务仅占位钮)
        Box(
            Modifier
                .align(Alignment.CenterEnd)
                .size(GearButtonSize)
                .clip(CircleShape)
                .clickable(onClickLabel = "设置") { /* Task 8 接设置面 */ },
            contentAlignment = Alignment.Center,
        ) {
            VectorGlyph(AppIcons.settings, 20.dp, MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** 页签:当前 / 历史(选中 = 主色粗体 + 底缘 2dp 指示条)。 */
@Composable
private fun ClipTabs(selected: Int, onSelect: (Int) -> Unit) {
    Row(Modifier.fillMaxWidth().height(ClipTabsHeight)) {
        listOf("当前", "历史").forEachIndexed { i, label ->
            Column(
                Modifier
                    .weight(1f)
                    .clickable(onClickLabel = label) { onSelect(i) },
            ) {
                Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                    Text(
                        label,
                        color = if (i == selected) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                        fontSize = 14.sp,
                        fontWeight = if (i == selected) FontWeight.SemiBold else FontWeight.Normal,
                    )
                }
                Box(
                    Modifier
                        .fillMaxWidth()
                        .height(2.dp)
                        .background(
                            if (i == selected) {
                                MaterialTheme.colorScheme.primary
                            } else {
                                MaterialTheme.colorScheme.surface
                            },
                        ),
                )
            }
        }
    }
}

// ── 当前页(叠卡)────────────────────────────────────────────────────────────

/** 当前页分态(PC CurrentPage 同序):首拉错误 / 装载中 / 空组 / 叠卡。 */
@Composable
private fun CurrentStackPage(
    vm: ClipboardViewModel,
    state: ClipboardViewModel.ClipUi,
    now: Long,
    ipc: IpcClient,
    modifier: Modifier = Modifier,
) {
    when {
        state.loadFailed -> ErrorFace(onRetry = vm::reload, modifier)
        state.loading && state.entries.isEmpty() -> CenterFace("装载中…", modifier)
        state.entries.isEmpty() -> EmptyFace(modifier)
        else -> ClipStack(vm, state, now, ipc, modifier)
    }
}

/**
 * 叠卡区(卡组投影/手势/ghost 面 PC CurrentPage 逐语义镜像):
 * - 已翻过的卡(j < flip)不进组合(全遮无交互,PC 评审 M② 同);
 * - zIndex = 顶卡最高,其余按深度递减(PC 同形);
 * - 上滑/下滑翻面:累计过阈翻一档并闩住(单手势单翻,松手复位);
 *   循环 wrap 由 VM 承担。
 */
@Composable
private fun ClipStack(
    vm: ClipboardViewModel,
    state: ClipboardViewModel.ClipUi,
    now: Long,
    ipc: IpcClient,
    modifier: Modifier = Modifier,
) {
    val cards = state.entries
    // 设备点名/点色投影(R4r:卡面恒 origin_device;快照缺该设备回退裸 id/中性点)
    val nameById = remember(state.devices) {
        state.devices.associate { it.deviceId to (it.name ?: it.deviceId) }
    }
    val hexById = remember(state.devices) { deviceColorHexMap(state.devices) }
    val loadThumb: suspend (String) -> ByteArray? = remember(ipc) {
        { id: String -> ipc.clipThumb(id, 0).getOrNull() }
    }
    var stackSize by remember { mutableStateOf(IntSize.Zero) }

    Box(
        modifier
            .padding(horizontal = 12.dp)
            .onSizeChanged { stackSize = it }
            .clipToBounds() // 旋转/平移出血裁剪
            .pointerInput(cards.size) {
                // 上滑(负位移)= 下一张;下滑 = 上一张。累计过阈一档并闩住
                // (同手势内不二翻——PC WHEEL_STEP/quiet 语义的触摸对应),
                // 松手复位 = 新手势重开闩。
                val threshold = SwipeStep.toPx()
                var acc = 0f
                var latched = false
                detectVerticalDragGestures(
                    onDragStart = {
                        acc = 0f
                        latched = false
                    },
                    onVerticalDrag = { change, amount ->
                        change.consume()
                        if (!latched) {
                            acc += amount
                            if (abs(acc) >= threshold) {
                                val dir = if (acc < 0f) 1 else -1
                                latched = true
                                acc = 0f
                                vm.flipBy(dir)
                            }
                        }
                    },
                    onDragEnd = {
                        acc = 0f
                        latched = false
                    },
                    onDragCancel = {
                        acc = 0f
                        latched = false
                    },
                )
            },
    ) {
        if (stackSize == IntSize.Zero) return@Box
        // 方形卡边长 = min(宽, 高 − 储备),下限兜底(PC ResizeObserver 同口径)
        val density = LocalDensity.current
        val side = with(density) {
            maxOf(
                minOf(stackSize.width.toFloat(), stackSize.height - PeekReserve.toPx()),
                MinSide.toPx(),
            ).toDp()
        }
        cards.forEachIndexed { j, entry ->
            if (j < state.flip) return@forEachIndexed // 已翻过:全遮无交互,不进组合
            val isTop = j == state.flip
            val depth = j - state.flip
            val g = peekGeom(minOf(depth, 2))
            // 点按收口(评审 Fix1 #2,PC parity 裁定):顶卡**消费点按**——
            // Compose hit-test 按几何/z 序,顶卡无 pointer 节点时卡面中心点
            // 按会穿透到最高 z 的 ghost 触发意外翻面(且顶卡自此挂不上任何
            // 卡面 affordance)。顶卡 no-op clickable 占住命中面(未来主钮
            // 宿主位),ghost 仅暴露的旋出窄条可点翻到该卡(= PC 顶卡全遮
            // /窄条点击同形)。indication null:卡面无 ripple 涂面。
            val tapModifier = if (isTop) {
                Modifier.clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClickLabel = "当前卡",
                ) { /* 消费命中面;卡面动作钮(T6)接管后在此挂 */ }
            } else {
                Modifier.clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClickLabel = "翻到这张",
                ) { vm.flipTo(j) }
            }
            Box(
                Modifier
                    .align(Alignment.TopCenter)
                    .zIndex(if (isTop) (cards.size + 1).toFloat() else (cards.size - j).toFloat())
                    .graphicsLayer {
                        rotationZ = g.rot
                        translationX = g.dx.toPx()
                        translationY = g.dy.toPx()
                        alpha = if (depth > MAX_PEEK) 0f else 1f
                    }
                    .size(side)
                    .then(tapModifier)
                    .shadow(if (isTop) 10.dp else 2.dp, CardShape, clip = false)
                    .background(MaterialTheme.colorScheme.surface, CardShape)
                    .border(1.dp, MaterialTheme.colorScheme.outlineVariant, CardShape),
            ) {
                // 下层 ghost = 纯表面轮廓,无内容零取数(PC R4n 同);顶卡挂卡面
                if (isTop) {
                    ClipCardFace(
                        entry = entry,
                        now = now,
                        deviceName = nameById[entry.originDevice] ?: entry.originDevice,
                        dotColor = hexById[entry.originDevice]?.let { hexColor(it) }
                            ?: MaterialTheme.colorScheme.onSurfaceVariant,
                        loadThumb = loadThumb,
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }
    }
}

// ── 分态面 ──────────────────────────────────────────────────────────────────

/** 居中单行提示(装载中/历史占位)。 */
@Composable
private fun CenterFace(text: String, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 12.5.sp)
    }
}

/** 首拉错误面(词面 + 重试;复拉成功即恢复)。 */
@Composable
private fun ErrorFace(onRetry: () -> Unit, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text("装载失败", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 12.5.sp)
            TextButton(onClick = onRetry) { Text("重试") }
        }
    }
}

/** 空组面(首次使用引导)。 */
@Composable
private fun EmptyFace(modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(
                "剪切板还是空的",
                color = MaterialTheme.colorScheme.onSurface,
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
            )
            Text(
                "各设备复制的内容会出现在这里",
                Modifier.padding(top = 6.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 13.sp,
            )
        }
    }
}

/** 历史页占位(Task 5 填:过滤/搜索/分组/展开/左滑删/续载)。 */
@Composable
private fun HistoryPlaceholder(modifier: Modifier = Modifier) {
    CenterFace("历史页建设中", modifier)
}
