package com.mtdss.android.ui.preview

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** V4-1b T11(r62 挂账「open-as 进度面」):open-as 在飞态 holder 钉面——
 *  begin/end 翻面与文案常量(覆盖层 composable 消费同一常量,词面漂移
 *  即红)。Activity 装配面(remember 持有+finally 对称)由编译与实机验。 */
class OpenAsBusyTest {

    @Test
    fun `begin 后在飞,end 落定`() {
        val busy = OpenAsBusy()
        assertFalse(busy.active)
        busy.begin()
        assertTrue(busy.active)
        busy.end()
        assertFalse(busy.active)
    }

    @Test
    fun `重复 begin 幂等`() {
        val busy = OpenAsBusy()
        busy.begin()
        busy.begin()
        busy.end()
        assertTrue("双 begin 单 end 仍有一路在飞(计数面)", busy.active)
        busy.end()
        assertFalse("双 begin 双 end 才落定", busy.active)
    }

    @Test
    fun `文案常量钉面`() {
        assertEquals("正在取数…", OPEN_AS_BUSY_NOTE)
    }
}
