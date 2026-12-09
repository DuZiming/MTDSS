package com.mtdss.android.ui.tools

/**
 * 悬浮球几何纯函数面(V4-2m T3;brief
 * .superpowers/sdd/2026-12-09-mtdss-v4p2m-clipboard-android/task-3-brief.md)。
 * 全函数无状态、零 Compose/Android 依赖,JVM 单测直接钉面([BallGeometryTest])。
 *
 * **单位口径**:入参/出参均为 dp 数值浮点(调用方经 Density 换算),球径/
 * 吸边净空常量同单位——纯函数与物理像素解耦,跨密度/跨屏口径恒定。
 *
 * **评审裁定偏差**(brief vs 实现):brief 的 `hitMenu(cx, cy, tapX, tapY)`
 * 环形命中随「环形菜单 → 竖直弹出列」裁定一并撤除——菜单项命中交还 Compose
 * clickable,纯函数测试面收敛到 [snapEdge]/[clampX]/[clampY]/[menuBelow]/
 * 位置档编解码。
 */
object BallGeometry {

    /** 球径(dp;半透明圆点 ~48dp,brief 钉死)。 */
    const val BALL_DP = 48f

    /** 吸边后球缘与屏幕缘的最小净空(dp;brief 钉死 8)。 */
    const val EDGE_INSET = 8f

    /** 位置档键(brief 钉死逐字;[BallPosStore.PREFS_FILE] 档单键)。 */
    const val POS_KEY = "tools_ball_pos"

    /** 菜单间距(dp;球↔菜单锚点净距/菜单项间共用,FloatingToolBall 同源)。 */
    const val MENU_GAP = 8f

    /** 球心距屏缘最小可达值 = 净空 + 半径(dp)。 */
    private const val MIN_CENTER = EDGE_INSET + BALL_DP / 2f

    /**
     * 吸边(brief 钉死签名):球心 x + 容器宽 w(dp)→ 松手吸附的球心 x。
     * 归属 = 距左右吸附位近者;恰在中线归右(确定性钉面);越界值吸附即
     * 钳制;容器宽不足两侧吸附位可达(宽 < 2×MIN_CENTER = 64dp,即
     * 「净空+半径」的两倍)退化为水平居中。
     */
    fun snapEdge(x: Float, w: Float): Float {
        val right = w - MIN_CENTER
        if (right < MIN_CENTER) return w / 2f
        return if (x < w / 2f) MIN_CENTER else right
    }

    /** 纵向钳制:球心 y 保持球体全部可见;容器容不下球时居中。 */
    fun clampY(y: Float, h: Float): Float = clampAxis(y, h)

    /** 横向钳制(与 [clampY] 同形对称;拖动中/容器尺寸变化后保持可见)。 */
    fun clampX(x: Float, w: Float): Float = clampAxis(x, w)

    private fun clampAxis(v: Float, span: Float): Float {
        if (span < MIN_CENTER * 2f) return span / 2f
        return v.coerceIn(MIN_CENTER, span - MIN_CENTER)
    }

    /**
     * 菜单弹出方向:球心在容器上半(y < h/2)→ 菜单向球**下方**弹出
     * (防上溢屏顶),否则向**上方**弹出;恰在中线归上方。
     */
    fun menuBelow(y: Float, h: Float): Boolean = y < h / 2f

    /**
     * 菜单锚点 y(dp;fix round 2 约定面):[above]=true(上弹)= 球顶 −
     * 间距——anchoredPopup 把子件**底缘中点**钉在此锚点;false(下弹)=
     * 球底 + 间距——子件**顶缘中点**钉锚点。任一向菜单与球缘净距恒
     * [MENU_GAP],不与球重叠。
     */
    fun menuAnchorY(centerY: Float, above: Boolean): Float =
        if (above) centerY - BALL_DP / 2f - MENU_GAP else centerY + BALL_DP / 2f + MENU_GAP

    /** 球心编码为档值(dp 数值,"x,y" 单行;[decodePos] 可逆)。 */
    fun encodePos(x: Float, y: Float): String = "$x,$y"

    /**
     * 档值 → 球心(dp);null/空串/段数不为 2/任段非数或非有限(NaN/±Inf,
     * `toFloatOrNull` 对 "NaN"/"Infinity"/溢出字面均给得出值但进不得几何
     * 面——NaN 会击穿 coerceIn),一律不猜返回 null。
     */
    fun decodePos(raw: String?): Pair<Float, Float>? {
        if (raw == null) return null
        val parts = raw.split(",")
        if (parts.size != 2) return null
        val x = parts[0].toFloatOrNull() ?: return null
        val y = parts[1].toFloatOrNull() ?: return null
        if (!x.isFinite() || !y.isFinite()) return null
        return x to y
    }
}
