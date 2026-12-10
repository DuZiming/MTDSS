package com.mtdss.android.ui.clipboard

import android.content.Context
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import com.mtdss.android.Graph
import com.mtdss.android.clipboard.ClipActions
import com.mtdss.android.clipboard.ClipButton
import com.mtdss.android.clipboard.ClipEntry
import com.mtdss.android.clipboard.ClipKind
import com.mtdss.android.clipboard.ClipboardWriter
import com.mtdss.android.ipc.IpcClient
import com.mtdss.android.ui.common.AppIcons
import com.mtdss.android.ui.common.VectorGlyph
import com.mtdss.android.ui.theme.SynshuSemantic
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.abs

/**
 * 剪切板页(V4-2m Task 4 骨架 + 当前页翻卡;spec §2.1,PC CurrentPage 移动
 * 端镜像):顶栏(‹ 返回 + 标题 + ⚙ 设置面 Task 8)+ 页签(当前/历史)+
 * 当前页叠卡。
 *
 * ⚙ 设置面(Task 8,spec §2.1/§4):半屏弹层双开关——「自动同步到系统
 * 剪切板」(clipboard.sync_get/set RPC 权威值,开层读/翻转乐观更新败回滚,
 * PC SettingsDialog 同构;成功回填 app 级同步写回缓存)+「悬浮球」(壳级
 * 显隐态,翻转经回调上提回壳落档,BallPosStore 键)。
 *
 * 叠卡(PC R4m 用户钦定 C 方案「微旋牌堆」逐语义镜像):方形同尺寸卡居中
 * (边长 = min(宽, 高−储备),onSizeChanged 现测),顶卡完整,下层微旋错位
 * 露轮廓(±1.6°/−2° 两档几何,深于 2 定格),最多可视 4 层(更深的淡出);
 * **下层 = 纯表面 ghost 面无内容零取数**(PC R4n 同),点按 ghost 翻到该卡。
 * 翻面 = 上滑/下滑(detectVerticalDragGestures 累计过阈一档,单手势单翻闩
 * ——PC WHEEL_STEP/quiet 语义的触摸对应;循环 wrap 首尾相接)。
 * 翻面只动本地游标零 RPC(绝不写系统剪切板,spec §2.1 同语义)。
 *
 * 主钮矩阵(Task 6,spec §2.1 裁定 #4):顶卡卡底主钮行(文字 [确定] /
 * 位图 [复制,保存] / 文件 [保存],矩阵 = clipboard.ClipActions 纯决策)+
 * 顶卡点按 = 首钮快捷;动作执行收口 [ClipActionHub](平台写入
 * ClipboardWriter / 相册 MediaStore / 文件 transfer.start 落收件箱,单槽
 * 在途,toast 反馈)。历史展开行 复制/设为最新 同 hub(ClipHistory)。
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
 * 剪切板页(壳内覆盖面调用;[graph] 取 IPC 客户端/事件流/同步写回环,
 * [onClose] = 顶栏返回/系统返回的关页回调——开合态由壳(AppTabView)持有;
 * [ballEnabled]/[onBallEnabledChange] = 壳级悬浮球显隐态与其翻转(设置面
 * 写档落壳,AppTabView 单源))。
 */
@Composable
fun ClipboardScreen(
    graph: Graph,
    onClose: () -> Unit,
    ballEnabled: Boolean,
    onBallEnabledChange: (Boolean) -> Unit,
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
    val context = LocalContext.current
    // VM 订阅 clipboard_changed(Task 8 实时刷新):scope 屏面级 = 仅页开
    // 时刷新,订阅随页消亡(控制器折入裁定的免门语义)
    val vm = remember { ClipboardViewModel(graph.ipc, scope, graph.hub.clipboardChanged) }
    // 卡片动作收口(Task 6):顶卡主钮/点按快捷与历史展开行动作同一 hub
    val actions = remember { ClipActionHub(context, graph.ipc, vm, scope) }
    val state by vm.state.collectAsState()
    // 页签:0 = 当前(Task 4)/ 1 = 历史(Task 5 填;saveable 旋转不丢)
    var tab by rememberSaveable { mutableIntStateOf(0) }
    // ⚙ 设置面开合(Task 8;saveable 旋转不丢弹层面)
    var settingsOpen by rememberSaveable { mutableStateOf(false) }
    // 相对时间基准 = 装载时刻(卡组变化即重算),不逐帧时钟抖动(PC 同构)
    val now = remember(state.entries) { System.currentTimeMillis() }

    Column(
        // 实体背景(壳内覆盖面:全盖 tab 面;safeDrawing 由 app 根单缝统一垫)
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface),
    ) {
        ClipTopBar(onBack = onClose, onSettings = { settingsOpen = true })
        ClipTabs(tab, onSelect = { tab = it })
        if (tab == 0) {
            CurrentStackPage(vm, state, now, graph.ipc, actions, Modifier.weight(1f))
        } else {
            ClipHistoryPage(vm, state, graph.ipc, actions, Modifier.weight(1f))
        }
    }
    if (settingsOpen) {
        ClipSettingsSheet(
            graph = graph,
            ballEnabled = ballEnabled,
            onBallEnabledChange = onBallEnabledChange,
            onDismissed = { settingsOpen = false },
        )
    }
}

// ── 顶栏 / 页签 ─────────────────────────────────────────────────────────────

/** 顶栏:‹ 返回 + 标题「超级剪切板」(绝对居中)+ ⚙ 设置位(Task 8 接开关面)。 */
@Composable
private fun ClipTopBar(onBack: () -> Unit, onSettings: () -> Unit) {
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
        // ⚙ 设置位(Task 8:同步开关 + 悬浮球显隐弹层)
        Box(
            Modifier
                .align(Alignment.CenterEnd)
                .size(GearButtonSize)
                .clip(CircleShape)
                .clickable(onClickLabel = "设置") { onSettings() },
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
                // R6#3 用户钦定:文本居中——Box 须 fillMaxWidth(内容自适应宽
                // 时 contentAlignment 只在自身宽度内居中=词贴半区左缘)。
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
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
    actions: ClipActionHub,
    modifier: Modifier = Modifier,
) {
    when {
        state.loadFailed -> ErrorFace(onRetry = vm::reload, modifier)
        state.loading && state.entries.isEmpty() -> CenterFace("装载中…", modifier)
        state.entries.isEmpty() -> EmptyFace(modifier)
        else -> ClipStack(vm, state, now, ipc, actions, modifier)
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
    actions: ClipActionHub,
    modifier: Modifier = Modifier,
) {
    val cards = state.entries
    // 设备点名/点色投影(R4r:卡面恒 origin_device;快照缺该设备回退裸 id/中性点)
    val nameById = remember(state.devices) {
        state.devices.associate { it.deviceId to (it.name ?: it.deviceId) }
    }
    val hexById = remember(state.devices) { deviceColorHexMap(state.devices) }
    var stackSize by remember { mutableStateOf(IntSize.Zero) }

    Box(
        // R6#4 根修:fillMaxWidth——原 wrap 宽自洽死环(空拍量得宽 0→
        // MinSide 180 地板→卡 180→区随卡 180),卡恒 180dp 小卡且贴左;
        // 铺满后 side=min(满宽-边距, 高-储备)≈屏宽,TopCenter 居中。
        modifier
            .fillMaxWidth()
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
            // Compose hit-test 按几何/z 序,顶卡无 pointer 节点时卡面中心
            // 点按会穿透到最高 z 的 ghost 触发意外翻面。R6b 用户钦定撤
            // 「点卡=首主钮」快捷(复制等动作只在右下钮行,防误触);本点
            // 按保留但零动作(纯消费)。ghost 仅暴露的旋出窄条可点翻到该卡。
            val tapModifier = if (isTop) {
                Modifier.clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClickLabel = "当前卡",
                ) { /* 纯消费:动作走右下钮行 */ }
            } else {
                Modifier.clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClickLabel = "翻到这张",
                ) { vm.flipTo(j) }
            }
            // R6c#3:翻面动画——几何值经 animate*AsState 过渡(240ms
            // spring;翻面/循环滚时卡从微旋错位平滑归位/离位,PC 同款)。
            val aRot by animateFloatAsState(g.rot, animationSpec = spring(dampingRatio = 0.8f, stiffness = 400f), label = "rot")
            val aDx by animateDpAsState(g.dx, animationSpec = spring(dampingRatio = 0.8f, stiffness = 400f), label = "dx")
            val aDy by animateDpAsState(g.dy, animationSpec = spring(dampingRatio = 0.8f, stiffness = 400f), label = "dy")
            val aAlpha by animateFloatAsState(if (depth > MAX_PEEK) 0f else 1f, tween(200), label = "alpha")
            Box(
                // R6e#3 用户钦定:垂直居中(原 TopStart 顶对齐)
                Modifier
                    .align(Alignment.Center)
                    .zIndex(if (isTop) (cards.size + 1).toFloat() else (cards.size - j).toFloat())
                    .graphicsLayer {
                        rotationZ = aRot
                        translationX = aDx.toPx()
                        translationY = aDy.toPx()
                        alpha = aAlpha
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
                        ipc = ipc,
                        actions = actions,
                        canNewest = j > 0,
                        isNewest = j == 0,
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }
    }
}

// ── 卡片动作收口(Task 6)────────────────────────────────────────────────────

/** 位图写板能力位(控制器裁定:Android 无可靠写入预探针,恒 true,失败
 *  口径在写入期;参数保留在 [ClipActions] 纯决策面为可测性)。 */
private const val CAN_COPY_IMAGE = true

/**
 * 卡片动作收口(V4-2m Task 6):主钮矩阵决策([ClipActions] 纯面)+ 平台
 * 写入([ClipboardWriter])+ 取图(共享 [ThumbLoader])+ IPC 臂
 * (vm.makeNewest / vm.saveFilesToInbox)的屏级编排。当前页顶卡主钮行/
 * 点按快捷与历史展开行 复制/设为最新 同走此件。
 *
 * **单槽在途**([busyKey] 非 null = 有动作在飞,期间一切动作钮禁用、新
 * 点按吞掉——PC busyId 同构);文字写板在 Main 直发(ClipboardManager
 * 主线程亲和,卡面动作恒用户前台点按,Android 10+ 后台写被系统拒——
 * spec §4 同注),位图/相册落盘面走 IO;toast 反馈走系统 Toast(本页左
 * 滑删除同款)。词面:PC clipact.* 同词(已复制/复制失败/剪切板已更新/
 * 设为最新失败)+ 移动端专有(图片已复制失败,可保存到相册——降级口径
 * toast、已保存到相册/保存到相册失败、已开始下载到收件箱/下载发起失败)。
 */
internal class ClipActionHub(
    private val context: Context,
    private val ipc: IpcClient,
    private val vm: ClipboardViewModel,
    private val scope: CoroutineScope,
) {

    /** 在途动作键("$id|$button" 形;null = 空闲)。 */
    var busyKey by mutableStateOf<String?>(null)
        private set

    /** 在途即全钮禁用(单槽;PC busyId 同构)。 */
    val busy: Boolean get() = busyKey != null

    /** 主钮分发(卡面主钮行 + 顶卡点按快捷同一收口)。空闲外新点按吞掉。 */
    fun dispatch(entry: ClipEntry, button: ClipButton) {
        if (busyKey != null) return
        busyKey = "${entry.id}|$button"
        scope.launch {
            when (button) {
                ClipButton.CONFIRM -> runTextCopy(entry)
                ClipButton.COPY_IMAGE -> runImageCopy(entry)
                ClipButton.SAVE_GALLERY -> runGallerySave(entry)
                ClipButton.SAVE_FILES -> runInboxSave(entry)
            }
            busyKey = null
        }
    }

    /** 历史行「复制」文字臂(卡面 CONFIRM 同一写入面,词面「复制」)。 */
    fun copyText(entry: ClipEntry) {
        if (busyKey != null) return
        busyKey = "${entry.id}|copyText"
        scope.launch {
            runTextCopy(entry)
            busyKey = null
        }
    }

    /**
     * 历史行「设为最新」:IPC 臂在 vm(成功 = 回顶 + 两页整单重拉);收口
     * toast + [onSettled](UI 收起展开/回顶,PC onMakeNewest 同构)。
     */
    fun makeNewest(entry: ClipEntry, onSettled: (Boolean) -> Unit) {
        if (busyKey != null) return
        busyKey = "${entry.id}|makeNewest"
        vm.makeNewest(entry.id) { ok ->
            toast(if (ok) "剪切板已更新" else "设为最新失败")
            busyKey = null
            onSettled(ok)
        }
    }

    // ── 动作体(toast 全在收口;词面见类注)───────────────────────────────

    /**
     * 文字写板:截断条目先经 clipGet 取全文——**复制必须是全量**(list 页
     * text 有 4 KiB 预览帽,预览文本不入板,PC clipboard.copy daemon 侧
     * 全文同语义),取文失败回预览文本兜底(截断超帽文本复制不全但可降
     * 级,好于拒绝)。
     */
    private suspend fun runTextCopy(entry: ClipEntry) {
        val text = if (entry.textTruncated) {
            FullTextLoader.load(ipc, entry.id) ?: entry.text.orEmpty()
        } else {
            entry.text.orEmpty()
        }
        val ok = text.isNotEmpty() && ClipboardWriter.writeText(context, text)
        toast(if (ok) "已复制" else "复制失败")
    }

    /** 位图写板(尽力):thumbs[0] → writeImage;失败 = 降级口径 toast
     *  「图片已复制失败,可保存到相册」(保存钮恒在不撤)。 */
    private suspend fun runImageCopy(entry: ClipEntry) {
        val bytes = ThumbLoader.load(ipc, entry.id, 0)
        val ok = bytes != null && ClipboardWriter.writeImage(context, bytes)
        toast(if (ok) "已复制" else "图片已复制失败,可保存到相册")
    }

    /** 位图落相册:thumbs[0] → saveToGallery(MediaStore 插入,IO 面)。 */
    private suspend fun runGallerySave(entry: ClipEntry) {
        val bytes = ThumbLoader.load(ipc, entry.id, 0)
        val ok = bytes != null &&
            withContext(Dispatchers.IO) {
                ClipboardWriter.saveToGallery(context, bytes)
            }.isSuccess
        toast(if (ok) "已保存到相册" else "保存到相册失败")
    }

    /** 文件落收件箱:vm IPC 臂(transfer.start download);发起成功即回,
     *  进度 = 传输列表既有行,卡面零进度(spec §2.1)。 */
    private suspend fun runInboxSave(entry: ClipEntry) {
        val ok = vm.saveFilesToInbox(entry)
        toast(if (ok) "已开始下载到收件箱" else "下载发起失败")
    }

    private fun toast(msg: String) {
        Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
    }
}

// ── ⚙ 设置面(Task 8;spec §2.1/§4)───────────────────────────────────────────

/** 拖把手 36×5dp #D1D1D6(DevicePickerSheet 同规格同色)。 */
private val SheetGrabColor = Color(0xFFD1D1D6)

/**
 * 剪切板设置弹层(Task 8;DevicePickerSheet 弹层形同构:自持可见面 + 自绘
 * 把手 + M3 ModalBottomSheet)。双开关:
 * - 「自动同步到系统剪切板」= clipboard.sync_get/set RPC 权威(spec §4
 *   「跟随现有 sync_to_system 设置,默认与桌面一致」):开层读权威值
 *   (null = 读取中灰显不预设),翻转乐观更新败回滚 + 组内错误行(PC
 *   SettingsDialog 同构);**成功回填 app 级同步写回缓存**
 *   (graph.syncWriteBack.onSyncSetApplied——watcher 侧「toggle change
 *   即知」,不重发 RPC)。
 * - 「悬浮球」= 壳级显隐态即时翻转(回调上提 AppTabView 落档
 *   BallPosStore.ENABLED_KEY,零 RPC 本地面)。
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ClipSettingsSheet(
    graph: Graph,
    ballEnabled: Boolean,
    onBallEnabledChange: (Boolean) -> Unit,
    onDismissed: () -> Unit,
) {
    // 自持可见面(组合即弹层;下滑/点外收口后自卸载,DevicePickerSheet 同形)
    var visible by rememberSaveable { mutableStateOf(true) }
    if (!visible) return
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val scope = rememberCoroutineScope()
    // 同步开关面(null = 权威值读取中,灰显;PC syncEnabled 同构)
    var syncEnabled by remember { mutableStateOf<Boolean?>(null) }
    var syncBusy by remember { mutableStateOf(false) }
    var syncErr by remember { mutableStateOf<String?>(null) }
    // 开层读权威值(每次开层拉,PC「每次开组拉权威值」同构;失败落错误行)
    LaunchedEffect(Unit) {
        syncEnabled = graph.ipc.clipSyncGet().getOrNull()
        if (syncEnabled == null) syncErr = "同步开关读取失败"
    }
    val toggleSync: (Boolean) -> Unit = { next ->
        val cur = syncEnabled
        if (cur != null && !syncBusy) {
            scope.launch {
                syncEnabled = next // 乐观翻转(败回滚,PC toggleSync 同构)
                syncBusy = true
                graph.ipc.clipSyncSet(next).fold(
                    onSuccess = {
                        graph.syncWriteBack.onSyncSetApplied(next) // 写回缓存即时对齐
                        syncErr = null
                    },
                    onFailure = {
                        syncEnabled = cur
                        syncErr = "同步开关设置失败"
                    },
                )
                syncBusy = false
            }
        }
    }

    ModalBottomSheet(
        onDismissRequest = {
            visible = false
            onDismissed()
        },
        sheetState = sheetState,
        dragHandle = null, // 自绘把手(DevicePickerSheet 同款)
        shape = RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp),
        containerColor = MaterialTheme.colorScheme.surface,
        contentWindowInsets = { WindowInsets(0, 0, 0, 0) },
    ) {
        Column(Modifier.fillMaxWidth().padding(bottom = 26.dp)) {
            Box(
                Modifier
                    .align(Alignment.CenterHorizontally)
                    .padding(top = 8.dp)
                    .size(36.dp, 5.dp)
                    .background(SheetGrabColor, RoundedCornerShape(2.5.dp)),
            )
            Text(
                "设置",
                Modifier
                    .fillMaxWidth()
                    .padding(top = 10.dp, bottom = 10.dp),
                color = MaterialTheme.colorScheme.onSurface,
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
                textAlign = TextAlign.Center,
                maxLines = 1,
            )
            SettingsToggleRow(
                label = "自动同步到系统剪切板",
                sub = "App 在前台时,最新内容自动写入本机剪贴板",
                checked = syncEnabled == true,
                enabled = syncEnabled != null && !syncBusy,
                onToggle = toggleSync,
            )
            HorizontalDivider(
                Modifier.padding(start = 16.dp),
                thickness = 0.5.dp,
                color = MaterialTheme.colorScheme.outlineVariant,
            )
            SettingsToggleRow(
                label = "悬浮球",
                sub = "屏幕边缘的剪切板工具入口",
                checked = ballEnabled,
                enabled = true,
                onToggle = onBallEnabledChange,
            )
            if (syncErr != null) {
                Text(
                    syncErr ?: "",
                    Modifier.padding(start = 16.dp, end = 16.dp, top = 4.dp),
                    color = SynshuSemantic.Fail,
                    fontSize = 12.5.sp,
                )
            }
        }
    }
}

/** 开关行(label + 副文 + M3 Switch;SettingsScreen ToggleRow 同语言)。 */
@Composable
private fun SettingsToggleRow(
    label: String,
    sub: String,
    checked: Boolean,
    enabled: Boolean,
    onToggle: (Boolean) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 58.dp)
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(label, color = MaterialTheme.colorScheme.onSurface, fontSize = 17.sp)
            Text(
                sub,
                Modifier.padding(top = 2.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 12.5.sp,
            )
        }
        Spacer(Modifier.width(10.dp))
        Switch(checked = checked, onCheckedChange = onToggle, enabled = enabled)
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
