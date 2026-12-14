package com.mtdss.android.ui.tools

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 悬浮球几何纯函数 JVM 单测(V4-2m T3;brief
 * .superpowers/sdd/2026-12-09-mtdss-v4p2m-clipboard-android/task-3-brief.md,
 * 评审裁定:brief 的 hitMenu 随「环形菜单 → 竖直弹出列」一并撤除,纯函数
 * 测试面收敛到 snapEdge / clampX·clampY / ringNodeOffset / 位置档编解码):
 * - 常量锚:球径 48dp / 吸边净空 8dp / 档名 "tools" / 档键 `tools_ball_pos`
 *   逐字(brief 钉死);
 * - snapEdge:两侧吸附、拖到中线归属右、越界吸附即钳制、窄容器退化居中;
 * - clampY/clampX:越界钳回、区内原样、容器容不下时居中(对称同形);
 * - ringNodeOffset:单工具恒正上方,多工具自正上方顺时针均布(R6#2 环形菜单);
 * - 位置档:encode/decode 往返,垃圾值(null/空串/段数不对/非数)一律
 *   不猜返回 null。
 * 全部入参/出参为 dp 数值浮点(BallGeometry 单位口径),无 Android 框架依赖。
 */
class BallGeometryTest {

    @Test
    fun `常量锚 球径边距档名档键逐字`() {
        assertEquals(48f, BallGeometry.BALL_DP)
        assertEquals(8f, BallGeometry.EDGE_INSET)
        assertEquals("tools", BallPosStore.PREFS_FILE)
        assertEquals("tools_ball_pos", BallGeometry.POS_KEY)
    }

    @Test
    fun `ringNodeOffset 单工具恒在正上方 多工具圆上均布`() {
        // R6#2 选型 B:count=1 → 正上方 (0, -R);count=2 → 上/下对峙;
        // count=3 → 0°/120°/240°(自正上方顺时针);count=0 → Zero。
        val r = BallGeometry.RING_RADIUS
        val one = BallGeometry.ringNodeOffset(0, 1)
        assertEquals(0f, one.x, 0.01f)
        assertEquals(-r, one.y, 0.01f)
        val two0 = BallGeometry.ringNodeOffset(0, 2)
        val two1 = BallGeometry.ringNodeOffset(1, 2)
        assertEquals(0f, two0.x, 0.01f); assertEquals(-r, two0.y, 0.01f)
        assertEquals(0f, two1.x, 0.01f); assertEquals(r, two1.y, 0.01f)
        val three1 = BallGeometry.ringNodeOffset(1, 3)
        // 120°:x = R·cos(30°) = 0.866R;y = R·sin(30°) = 0.5R
        assertEquals(0.866f * r, three1.x, 0.1f)
        assertEquals(0.5f * r, three1.y, 0.1f)
        assertEquals(androidx.compose.ui.geometry.Offset.Zero, BallGeometry.ringNodeOffset(0, 0))
        // 自定义半径同角度
        val half = BallGeometry.ringNodeOffset(0, 1, radius = 50f)
        assertEquals(0f, half.x, 0.01f); assertEquals(-50f, half.y, 0.01f)
    }

    @Test
    fun `snapEdge 边界两侧吸附`() {
        // w=400:吸附位 = 8 + 48/2 = 32(左)/ 400-32 = 368(右)
        assertEquals(32f, BallGeometry.snapEdge(10f, 400f))
        assertEquals(32f, BallGeometry.snapEdge(31.9f, 400f))
        assertEquals(368f, BallGeometry.snapEdge(390f, 400f))
        assertEquals(368f, BallGeometry.snapEdge(368.1f, 400f))
    }

    @Test
    fun `snapEdge 拖到中线归属右侧`() {
        // 恰在中线 = 与两侧等距,归属定右(与 >= 判定同构,确定性钉面)
        assertEquals(368f, BallGeometry.snapEdge(200f, 400f))
        // 中线左毫厘归左
        assertEquals(32f, BallGeometry.snapEdge(199.9f, 400f))
    }

    @Test
    fun `snapEdge 越界吸附即钳制`() {
        assertEquals(32f, BallGeometry.snapEdge(-100f, 400f))
        assertEquals(368f, BallGeometry.snapEdge(10000f, 400f))
    }

    @Test
    fun `snapEdge 窄容器退化居中`() {
        // w=50 < 2×32:两侧吸附位不可达,退化为水平居中
        assertEquals(25f, BallGeometry.snapEdge(10f, 50f))
    }

    @Test
    fun `clampY 越界钳回 区内原样 窄容器居中`() {
        assertEquals(32f, BallGeometry.clampY(-5f, 800f))
        assertEquals(768f, BallGeometry.clampY(1000f, 800f))
        assertEquals(400f, BallGeometry.clampY(400f, 800f))
        // h=40 容不下球(2×32 > 40):居中
        assertEquals(20f, BallGeometry.clampY(30f, 40f))
    }

    @Test
    fun `clampX 与 clampY 同形对称`() {
        assertEquals(32f, BallGeometry.clampX(-5f, 800f))
        assertEquals(768f, BallGeometry.clampX(1000f, 800f))
        assertEquals(400f, BallGeometry.clampX(400f, 800f))
        assertEquals(20f, BallGeometry.clampX(30f, 40f))
    }


    @Test
    fun `位置档 编解码往返`() {
        assertEquals("12.5,300.0", BallGeometry.encodePos(12.5f, 300f))
        assertEquals(Pair(12.5f, 300f), BallGeometry.decodePos("12.5,300.0"))
        assertEquals(Pair(0f, 0f), BallGeometry.decodePos(BallGeometry.encodePos(0f, 0f)))
        assertEquals(Pair(-12.5f, 0.5f), BallGeometry.decodePos(BallGeometry.encodePos(-12.5f, 0.5f)))
    }

    @Test
    fun `位置档 垃圾值一律不猜返回null`() {
        assertNull(BallGeometry.decodePos(null))
        assertNull(BallGeometry.decodePos(""))
        assertNull(BallGeometry.decodePos("a,b"))
        assertNull(BallGeometry.decodePos("1"))
        assertNull(BallGeometry.decodePos("1,2,3"))
        assertNull(BallGeometry.decodePos("1,x"))
        assertNull(BallGeometry.decodePos(",2"))
    }

    @Test
    fun `位置档 非有限值一律不猜返回null`() {
        // toFloatOrNull 对 "NaN"/"Infinity"/溢出字面均给得出值(非有限),
        // 进不得几何面(NaN 会击穿 coerceIn → roundToPx 炸)——decodePos 拒收
        assertNull(BallGeometry.decodePos("NaN,1"))
        assertNull(BallGeometry.decodePos("1,NaN"))
        assertNull(BallGeometry.decodePos("Infinity,1"))
        assertNull(BallGeometry.decodePos("-Infinity,1"))
        assertNull(BallGeometry.decodePos("1e700,1"))
    }
}
