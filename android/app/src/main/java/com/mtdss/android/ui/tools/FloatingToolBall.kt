package com.mtdss.android.ui.tools

import android.content.Context
import android.os.Build
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import com.mtdss.android.ui.common.AppIcons
import com.mtdss.android.ui.common.VectorGlyph
import com.mtdss.android.ui.theme.SynshuColors
import com.mtdss.android.ui.theme.SynshuColorsDark

/**
 * 悬浮球工具集合入口(V4-2m T3;brief
 * .superpowers/sdd/2026-12-09-mtdss-v4p2m-clipboard-android/task-3-brief.md):
 * ~48dp 半透明圆点叠加 app 壳根(全 tab 覆盖但 app 级,非系统层窗),拖动
 * ([androidx.compose.foundation.gestures.detectDragGestures])松手吸边
 * ([BallGeometry.snapEdge])并落档 SharedPreferences("tools" 档单键
 * `tools_ball_pos`,dp 数值 "x,y"——跨密度/跨屏口径);点按展开**竖直弹出
 * 列**菜单,点项回调 [onTool] 并收起;球外点按收菜单(隐形捕获层,无 scrim
 * 视觉)。
 *
 * **评审裁定偏差**(brief vs 实现,Caller 裁定):
 * - 菜单形态:环形扇面 → 竖直弹出列(1-2 工具下视觉等价、测试面更省);
 *   brief 的 `hitMenu` 环形命中纯函数随之撤除,菜单项命中交还 Compose
 *   clickable([BallGeometry] 测试面收敛到 snapEdge/clamp/menuBelow/位置档);
 * - [ToolSpec.glyph]:brief 写 `@DrawableRes Int`,本仓图标单源 = AppIcons
 *   的 Material Rounded ImageVector 表(icons-extended,零 drawable res),
 *   字形槽位随表走 ImageVector;
 * - 键盘避让取 brief 缺省裁定 `.imePadding()`(app 根已垫 safeDrawing 含
 *   ime → 本层实例为已消费后的零垫,根缝未来调整时本层自守)。
 *
 * 视觉沿 SynshuBars 毛玻璃胶囊同语言(CapsuleGlass 半透明 + 1dp 描边 + 同源
 * 投影色;API <31 退化不透明底,布局/描边/投影不变)。
 */
data class ToolSpec(val key: String, val glyph: ImageVector, val label: String)

/**
 * 球位持久化(SharedPreferences "tools" 档两键:[BallGeometry.POS_KEY] 球位
 * + [ENABLED_KEY] 显隐;与 "login"/"browse" 等既有档分立,BrowseViewModeStore
 * 同构裁定:单值同步小读写,SharedPreferences 零额外依赖,不引 DataStore)。
 * 存取皆 runCatching 静默降级(记忆缺位/损坏 = 缺省位,不炸面)。
 *
 * 显隐键(V4-2m Task 8):剪切板页 ⚙ 设置面「悬浮球」开关落档,喂壳级
 * enabled(FloatingToolBall 显隐单源);缺省 = 开(spec §1「设置里可关」)。
 */
class BallPosStore(context: Context) {
    private val prefs =
        context.applicationContext.getSharedPreferences(PREFS_FILE, Context.MODE_PRIVATE)

    /** 档面球心(dp 数值);缺席/损坏 = null。 */
    fun load(): Pair<Float, Float>? =
        runCatching { prefs.getString(BallGeometry.POS_KEY, null) }
            .getOrNull()
            ?.let { BallGeometry.decodePos(it) }

    /** 球心落档(dp 数值);写失败静默(记忆缺位只是降级面)。 */
    fun save(x: Float, y: Float) {
        runCatching {
            prefs.edit().putString(BallGeometry.POS_KEY, BallGeometry.encodePos(x, y)).apply()
        }
    }

    /** 显隐档(缺省 true);读失败同缺省。 */
    fun loadEnabled(): Boolean =
        runCatching { prefs.getBoolean(ENABLED_KEY, true) }.getOrDefault(true)

    /** 显隐落档(写失败静默,显隐记忆只是降级面)。 */
    fun saveEnabled(enabled: Boolean) {
        runCatching { prefs.edit().putBoolean(ENABLED_KEY, enabled).apply() }
    }

    companion object {
        /** SharedPreferences 档名(与 "login"/"browse" 等既有档分立)。 */
        const val PREFS_FILE = "tools"

        /** 显隐开关键(Task 8 设置面写;球位 POS_KEY 同档分键)。 */
        const val ENABLED_KEY = "tools_ball_enabled"
    }
}

/**
 * 悬浮球显隐单源(终审修复波 Finding 1「球关锁死」修复):壳
 * (AppTabView 喂 [FloatingToolBall])/ 主设置页(SettingsScreen 开关行)/
 * 剪切板页 ⚙ 面(ClipSettingsSheet 开关行)三面共写**同一快照态**
 * ([enabled])并同落 [BallPosStore.ENABLED_KEY] 档——任一面翻转其余面
 * 即时同视。此前球关后唯一重开入口在剪切板页内(而剪切板页入口恰是球
 * 本身),主设置页补位 = 特性不再不可达(免清数据恢复)。
 *
 * 快照 = 组合期单源(进程级 object,Compose 快照态);档 = 持久权威:
 * 壳挂载时 [load] 自档回填一次(旋转/进程恢复读档不丢);写路径 [set]
 * 先翻快照后落档(saveEnabled 静默降级,[BallPosStore] 纪律同)。
 */
object BallEnabledState {

    /** 显隐快照(Compose 快照态;读面订阅,翻转即重组)。 */
    val enabled = mutableStateOf(true)

    /** 档值回填快照(壳挂载时一次;读失败 = 缺省 true,BallPosStore 同口径)。 */
    fun load(store: BallPosStore) {
        enabled.value = store.loadEnabled()
    }

    /** 三面统一写口:翻快照 + 落档(先态后档,读面零间隙)。 */
    fun set(store: BallPosStore, value: Boolean) {
        enabled.value = value
        store.saveEnabled(value)
    }
}

/** 毛玻璃 API 门(与 SynshuBars 同裁定:API 31+ 半透明,<31 退化不透明底)。 */
private val GlassCapable: Boolean
    get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

/** 球径 48dp([BallGeometry.BALL_DP] 同源)。 */
private val BallSize = BallGeometry.BALL_DP.dp
/** 菜单间距 8dp(球↔菜单/菜单项间共用,[BallGeometry.MENU_GAP] 同源)。 */
private val MenuGap = BallGeometry.MENU_GAP.dp
/** 菜单胶囊圆角 19(高 38 全圆)。 */
private val PillRadius = 19.dp

/**
 * 锚定弹层承载(fix round 2,评审钦定原语):自报 0×0 尺寸的 layout 节点,
 * 子件以**实测尺寸**相对锚点摆放——[above]=true 时子件底缘中点钉锚点
 * (整层上浮于锚点之上,`(-w/2, -h)`),false 时顶缘中点钉锚点(向下弹出,
 * `(-w/2, 0)`);水平恒以子件宽/2 负偏移,中轴过锚点。零 state、placement
 * 同帧精确,子件宽/高任意值下锚点不动(负坐标 place 不裁剪、命中测试
 * 越父界有效,弹层惯例)。
 */
private fun Modifier.anchoredPopup(above: Boolean): Modifier =
    layout { measurable, constraints ->
        val p = measurable.measure(constraints)
        layout(0, 0) {
            p.place(x = -p.width / 2, y = if (above) -p.height else 0)
        }
    }

/** 玻璃描边色(视觉稿 .capsule 同源:浅黑 8% / 深 Hairline)。 */
private fun glassBorder(dark: Boolean): Color =
    if (dark) SynshuColorsDark.Hairline else Color(0xFF000000).copy(alpha = 0.08f)

/** 玻璃投影色(视觉稿 .capsule 同源:深蓝灰 14%)。 */
private fun glassShadow(): Color = Color(0xFF121628).copy(alpha = 0.14f)

@Composable
fun FloatingToolBall(
    menu: List<ToolSpec>,
    onTool: (ToolSpec) -> Unit,
    enabled: Boolean,
) {
    if (!enabled) return

    val context = LocalContext.current
    val density = LocalDensity.current
    val store = remember { BallPosStore(context) }
    val saved = remember { store.load() }

    // 容器尺寸(px,onSizeChanged 现测)与球心(dp 口径,null = 未落位)
    var container by remember { mutableStateOf(IntSize.Zero) }
    var center by remember { mutableStateOf<Offset?>(null) }
    var menuOpen by remember { mutableStateOf(false) }

    // 落位与容器变化跟随:首测 → 档位恢复(缺省右缘竖直中心);旋转/键盘
    // 收放等容器变化 → 原位钳回可视域(不重吸边)。读写皆走 state 委托,
    // 手势长闭包内读到的恒为现值。
    LaunchedEffect(container) {
        if (container == IntSize.Zero) return@LaunchedEffect
        val cw = with(density) { container.width.toDp().value }
        val ch = with(density) { container.height.toDp().value }
        val cur = center
        center = if (cur == null) {
            val sx = saved?.first ?: cw
            val sy = saved?.second ?: ch / 2f
            Offset(BallGeometry.snapEdge(sx, cw), BallGeometry.clampY(sy, ch))
        } else {
            Offset(BallGeometry.clampX(cur.x, cw), BallGeometry.clampY(cur.y, ch))
        }
    }

    // 拖动/松手回调(球体唯一消费;center/container 为 state 委托,闭包读
    // 现值,无过期捕获面)
    val dragDelta: (Offset) -> Unit = { px ->
        val cur = center
        if (cur != null) {
            with(density) {
                center = Offset(cur.x + px.x.toDp().value, cur.y + px.y.toDp().value)
            }
        }
    }
    val dragEnd: () -> Unit = {
        val cur = center
        if (cur != null) {
            val cw = with(density) { container.width.toDp().value }
            val ch = with(density) { container.height.toDp().value }
            val snapped = Offset(
                BallGeometry.snapEdge(cur.x, cw),
                BallGeometry.clampY(cur.y, ch),
            )
            center = snapped
            store.save(snapped.x, snapped.y)
        }
    }
    val toggle: () -> Unit = { menuOpen = !menuOpen }

    Box(
        Modifier
            .fillMaxSize()
            // 键盘避让(brief 缺省裁定;见 ToolSpec 处偏差说明)
            .imePadding()
            .onSizeChanged { container = it },
    ) {
        val c = center
        if (c != null) {
            val below = BallGeometry.menuBelow(c.y, with(density) { container.height.toDp().value })

            // 菜单开着:球外任意点按收菜单(无 scrim 视觉的隐形捕获层;球/
            // 菜单列声明在后 = z 序更高,自身手势不受影响)
            if (menuOpen) {
                Box(
                    Modifier
                        .matchParentSize()
                        .pointerInput(Unit) { detectTapGestures { menuOpen = false } },
                )
            }

            // 球:恒钉球心 [c](锚左上角 = 球心−半径)——球独立于菜单承载
            // (fix round 1,Critical #1:原「球锚列」以球左上角锚 wrap 列,
            // 菜单展开列宽 > 球径,球作为列内居中子项被横移 (列宽−48)/2 ≈
            // 26dp,缺省吸边位上球出右屏缘;现在任意菜单宽度下球零位移)。
            Box(
                Modifier.offset {
                    val r = BallGeometry.BALL_DP / 2f
                    IntOffset((c.x - r).dp.roundToPx(), (c.y - r).dp.roundToPx())
                },
            ) {
                BallFace(menuOpen, toggle, dragDelta, dragEnd)
            }

            // 菜单承载(fix round 2):0×0 锚定弹层节点以 offset 钉在球心轴
            // 上邻球缘(下弹 = 球底+间距,上弹 = 球顶−间距, BallGeometry.
            // menuAnchorY),子件经 anchoredPopup 以实测尺寸「中轴过锚点 +
            // 整层在锚点之下(下弹)/之上(上弹)」摆放——placement 同帧精确,
            // 零 state 零跨帧位移,菜单宽/高任意值下锚点与球不动。round 1
            // 的 wrapContentSize 被评审驳证(WrapContentNode 将 placeable
            // coerce 进 incoming 约束上报、alignment 只拿 leftover=0,任何
            // align 都不偏移)——撤除。近屏缘时胶囊允许出缘(悬浮球菜单惯例)。
            Box(
                Modifier
                    .offset {
                        IntOffset(
                            c.x.dp.roundToPx(),
                            BallGeometry.menuAnchorY(c.y, above = !below).dp.roundToPx(),
                        )
                    }
                    .anchoredPopup(above = !below),
            ) {
                AnimatedVisibility(
                    visible = menuOpen,
                    enter = expandVertically(
                        // 邻球缘锚定:球下方弹出自顶向下生长,球上方自底向上
                        expandFrom = if (below) Alignment.Top else Alignment.Bottom,
                    ) + fadeIn(),
                    exit = shrinkVertically() + fadeOut(),
                ) {
                    Column(
                        verticalArrangement = Arrangement.spacedBy(MenuGap),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        menu.forEach { spec ->
                            MenuPill(spec) {
                                menuOpen = false
                                onTool(spec)
                            }
                        }
                    }
                }
            }
        }
    }
}

/**
 * 球体本体:48dp 圆(SynshuBars 毛玻璃同语言)+ 中央字形(菜单开 = 关闭
 * 叉,关 = 剪切板)。手势双检:拖动(逐帧 consume → tap 检测器在拖后自然
 * 失效)+ 点按(未过 slop 时 drag 检测器不触发);回调经
 * [rememberUpdatedState] 读现值,防长闭包过期捕获。
 */
@Composable
private fun BallFace(
    menuOpen: Boolean,
    onToggle: () -> Unit,
    onDragDelta: (Offset) -> Unit,
    onDragEnd: () -> Unit,
) {
    val dark = isSystemInDarkTheme()
    val glass = if (dark) SynshuColorsDark.CapsuleGlass else SynshuColors.CapsuleGlass
    val opaque = if (dark) SynshuColorsDark.CapsuleOpaque else SynshuColors.CapsuleOpaque
    val shadow = glassShadow()
    val currentToggle by rememberUpdatedState(onToggle)
    val currentDelta by rememberUpdatedState(onDragDelta)
    val currentEnd by rememberUpdatedState(onDragEnd)

    Box(
        Modifier
            .size(BallSize)
            .shadow(8.dp, CircleShape, clip = false, ambientColor = shadow, spotColor = shadow)
            .clip(CircleShape)
            .background(if (GlassCapable) Color.Transparent else opaque, CircleShape)
            .border(1.dp, glassBorder(dark), CircleShape)
            .pointerInput(Unit) {
                detectDragGestures(
                    onDrag = { change, amount ->
                        change.consume()
                        currentDelta(amount)
                    },
                    onDragEnd = { currentEnd() },
                    onDragCancel = { currentEnd() },
                )
            }
            .pointerInput(Unit) {
                detectTapGestures { currentToggle() }
            },
        contentAlignment = Alignment.Center,
    ) {
        if (GlassCapable) {
            // 玻璃面层(SynshuBars GlassLayer 同构:宿主透明,本层承担半透
            // 明玻璃;matchParentSize 不参与父测量,r61 #1 同注)
            Box(Modifier.matchParentSize().blur(20.dp).background(glass, CircleShape))
        }
        VectorGlyph(
            if (menuOpen) AppIcons.actionClose else AppIcons.toolClipboard,
            22.dp,
            MaterialTheme.colorScheme.primary,
        )
    }
}

/** 菜单胶囊项:玻璃胶囊 + 字形/词面;点按收菜单并回调(宿主接导航)。 */
@Composable
private fun MenuPill(spec: ToolSpec, onClick: () -> Unit) {
    val dark = isSystemInDarkTheme()
    val glass = if (dark) SynshuColorsDark.CapsuleGlass else SynshuColors.CapsuleGlass
    val opaque = if (dark) SynshuColorsDark.CapsuleOpaque else SynshuColors.CapsuleOpaque
    val shadow = glassShadow()
    val currentClick by rememberUpdatedState(onClick)
    Row(
        Modifier
            .shadow(6.dp, RoundedCornerShape(PillRadius), clip = false, ambientColor = shadow, spotColor = shadow)
            .clip(RoundedCornerShape(PillRadius))
            .background(if (GlassCapable) glass else opaque, RoundedCornerShape(PillRadius))
            .border(1.dp, glassBorder(dark), RoundedCornerShape(PillRadius))
            .clickable(onClickLabel = spec.label) { currentClick() }
            .padding(horizontal = 14.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        VectorGlyph(spec.glyph, 18.dp, MaterialTheme.colorScheme.primary)
        Text(
            spec.label,
            color = MaterialTheme.colorScheme.onSurface,
            style = MaterialTheme.typography.bodyMedium,
            maxLines = 1,
        )
    }
}
