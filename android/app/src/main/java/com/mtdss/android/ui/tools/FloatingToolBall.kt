package com.mtdss.android.ui.tools

import android.content.Context
import android.os.Build
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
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
/** 环形节点直径 52dp(选型稿 .node 同形)。 */
private val RingNodeSize = 52.dp

/** 环形中心核心直径 44dp(选型稿 .core 同形)。 */
private val CoreSize = 44.dp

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
            // R6#2 用户选型 B:菜单开 = 半透明 scrim(任意点按收菜单;球/
            // 环节点声明在后 = z 序更高,自身手势不受影响)+ **屏幕居中**
            // 环形工具盘(与球位置无关)。
            if (menuOpen) {
                Box(
                    Modifier
                        .matchParentSize()
                        .background(Color.Black.copy(alpha = 0.28f))
                        .pointerInput(Unit) { detectTapGestures { menuOpen = false } },
                )
                Box(
                    Modifier
                        .align(Alignment.Center)
                        .offset { IntOffset(0, (-40).dp.roundToPx()) }, // 略高于几何中心(视觉重心)
                ) {
                    AnimatedVisibility(
                        visible = menuOpen,
                        enter = scaleIn(initialScale = 0.6f, animationSpec = tween(180)) + fadeIn(tween(150)),
                        // R3#6:出场参数对齐 iOS 单段 easeOut 0.18s——
                        // scale 0.6/180 + fade 180(原 0.75/120+100 过快过浅)
                        exit = scaleOut(targetScale = 0.6f, animationSpec = tween(180)) + fadeOut(tween(180)),
                    ) {
                        ToolRing(
                            menu = menu,
                            onTool = { spec ->
                                menuOpen = false
                                onTool(spec)
                            },
                            onCoreTap = { menuOpen = false },
                        )
                    }
                }
            }

            // 球(R6c 用户钦定:iPhone 控制小圆点同形)——菜单开 = **原位
            // 球隐身**(中心核心即球的化身,scrim 任意点按/核心点按收盘),
            // 菜单关 = 球回原拖放位。菜单关时球独立承载(fix round 1 几何
            // 不变)。
            if (!menuOpen) {
                Box(
                    Modifier.offset {
                        val r = BallGeometry.BALL_DP / 2f
                        IntOffset((c.x - r).dp.roundToPx(), (c.y - r).dp.roundToPx())
                    },
                ) {
                    BallFace(menuOpen, toggle, dragDelta, dragEnd)
                }
            }

        }
    }
}

/**
 * 环形工具盘(R6#2 用户选型 B):中心核心(关盘字形)+ 工具节点圆上均布
 * (自正上方顺时针,[BallGeometry.ringNodeOffset] 同源);节点 = 圆形毛
 * 玻璃 + 字形 + 下缀标签。单工具恒在正上方——后续工具加枚自动均布。
 */
@Composable
private fun ToolRing(menu: List<ToolSpec>, onTool: (ToolSpec) -> Unit, onCoreTap: () -> Unit = {}) {
    val dark = isSystemInDarkTheme()
    Box(
        Modifier
            .size((BallGeometry.RING_RADIUS * 2 + 80).dp), // 环外接方 + 标签余量
    ) {
        // 中心核心(R6c:球的化身——点按关盘,字形 = 关闭叉)
        Box(Modifier.align(Alignment.Center).size(CoreSize), contentAlignment = Alignment.Center) {
            Box(
                Modifier
                    .fillMaxSize()
                    // R3#6:环件投影同源(球本体 :391 已同——#121628@14%,
                    // 撤默认黑双影)
                    .shadow(
                        4.dp, CircleShape, clip = false,
                        ambientColor = glassShadow(), spotColor = glassShadow(),
                    )
                    .background(
                        if (dark) SynshuColorsDark.CapsuleGlass else SynshuColors.CapsuleGlass,
                        CircleShape,
                    )
                    .border(1.dp, glassBorder(dark), CircleShape)
                    .clickable(onClickLabel = "收起菜单") { onCoreTap() },
            )
            VectorGlyph(AppIcons.actionClose, 18.dp, MaterialTheme.colorScheme.onSurfaceVariant)
        }
        // 工具节点
        menu.forEachIndexed { i, spec ->
            val off = BallGeometry.ringNodeOffset(i, menu.size)
            Box(
                Modifier
                    .align(Alignment.Center)
                    .offset { IntOffset(off.x.dp.roundToPx(), off.y.dp.roundToPx()) },
            ) {
                Box(Modifier.size(RingNodeSize + 26.dp, RingNodeSize + 22.dp)) {
                    Column(
                        Modifier.align(Alignment.Center),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Box(
                            Modifier
                                .size(RingNodeSize)
                                // R3#6:环件投影同源(核心/球本体同款
                                // glassShadow = #121628@14%)
                                .shadow(
                                    4.dp, CircleShape, clip = false,
                                    ambientColor = glassShadow(), spotColor = glassShadow(),
                                )
                                .background(
                                    if (dark) SynshuColorsDark.CapsuleGlass else SynshuColors.CapsuleGlass,
                                    CircleShape,
                                )
                                .border(1.dp, glassBorder(dark), CircleShape)
                                .clickable(onClickLabel = spec.label) { onTool(spec) },
                            contentAlignment = Alignment.Center,
                        ) {
                            VectorGlyph(spec.glyph, 22.dp, MaterialTheme.colorScheme.primary)
                        }
                        Text(
                            spec.label,
                            fontSize = 10.sp,
                            color = MaterialTheme.colorScheme.onSurface,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                }
            }
        }
    }
}

/**
 * 球体本体:48dp 圆(SynshuBars 毛玻璃同语言)+ 中央字形(R3#3 双端统一
 * 「百宝工具箱」AppIcons.toolBall;iOS shippingbox.fill 同位。菜单开 = 关闭
 * 叉,关 = 百宝箱)。手势双检:拖动(逐帧 consume → tap 检测器在拖后自然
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
            if (menuOpen) AppIcons.actionClose else AppIcons.toolBall,
            22.dp,
            MaterialTheme.colorScheme.primary,
        )
    }
}

