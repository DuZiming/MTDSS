package com.mtdss.android.clipboard

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 前台捕获门矩阵(V4-2m Task 7;spec §3):[CaptureGate] 纯决策面 ——
 * 新文本透传、同 id 幂等跳过(上轮已捕获同文不再发)、echo 表命中跳过
 * (同步写回刚写入的条目不得自捕回环)、空/空白与超帽(UTF-8 字节 > 1 MiB,
 * 镜像 daemon TEXT_CAPTURE_CAP,恰帽必收)静默跳过;
 * [CaptureGate.noteEcho]/[CaptureGate.trim] 环形表 ≤32 条(最老先退役);
 * [textEntryId] 与 daemon model.rs text_entry_id 同域(sha256 UTF-8 字节
 * hex 小写,golden 向量逐字节钉死)。
 */
class ForegroundCaptureTest {

    private val idOf = ::textEntryId
    private val cap = 1024 * 1024

    @Test
    fun `新文本透传`() {
        assertEquals("hello", CaptureGate.shouldCapture("hello", null, emptySet(), idOf, cap))
        val other = "另一个剪贴板文本"
        assertEquals(other, CaptureGate.shouldCapture(other, idOf("别的文本"), emptySet(), idOf, cap))
    }

    @Test
    fun `同 id 幂等跳过——上轮已捕获的同文不再发`() {
        val text = "hello"
        assertNull(CaptureGate.shouldCapture(text, idOf(text), emptySet(), idOf, cap))
    }

    @Test
    fun `echo 命中跳过——同步写回刚写入的条目不得自捕(spec §3)`() {
        val text = "同步写回的文字"
        val id = idOf(text)
        assertNull(CaptureGate.shouldCapture(text, null, setOf(id), idOf, cap))
        // 表里其他 id 不误杀
        assertEquals(text, CaptureGate.shouldCapture(text, null, setOf("not-this-id"), idOf, cap))
    }

    @Test
    fun `空与空白文本静默跳过`() {
        assertNull(CaptureGate.shouldCapture(null, null, emptySet(), idOf, cap))
        assertNull(CaptureGate.shouldCapture("", null, emptySet(), idOf, cap))
        assertNull(CaptureGate.shouldCapture("   ", null, emptySet(), idOf, cap))
        assertNull(CaptureGate.shouldCapture("\n\t", null, emptySet(), idOf, cap))
    }

    @Test
    fun `超帽按 UTF-8 字节拒收恰帽必收(镜像 daemon 口径)`() {
        // 恰 1 MiB ASCII 字节 = 恰帽:过(> 才拒)
        val exact = "a".repeat(cap)
        assertEquals(exact, CaptureGate.shouldCapture(exact, null, emptySet(), idOf, cap))
        // 1 MiB + 1 字节:拒
        assertNull(CaptureGate.shouldCapture("a".repeat(cap + 1), null, emptySet(), idOf, cap))
        // 多字节字符按字节算:字符数远小于帽、字节数已越帽仍拒
        val wide = "你".repeat(cap / 3 + 1) // 3 字节/字 ×(帽/3+1)> 帽
        assertNull(CaptureGate.shouldCapture(wide, null, emptySet(), idOf, cap))
    }

    @Test
    fun `textEntryId 与 daemon text_entry_id 同域——sha256 UTF-8 hex 小写`() {
        // sha256("hello") 公认向量(与 Rust text_entry_id("hello") 同值同域)
        assertEquals(
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            textEntryId("hello"),
        )
        val id = textEntryId("你好,剪贴板")
        assertEquals("sha256 hex 恒 64 字符", 64, id.length)
        assertTrue("id 须小写 hex", id.all { it.isDigit() || it in 'a'..'f' })
        assertNotEquals("异文异 id", textEntryId("hello"), textEntryId("hellp"))
        assertEquals("同文同 id(去重/echo 表键域)", textEntryId("hello"), idOf("hello"))
    }

    @Test
    fun `echo 表环形——noteEcho 超帽最老先退役(≤32)`() {
        CaptureGate.clearEchoes()
        for (i in 1..40) CaptureGate.noteEcho("id-$i")
        val ids = CaptureGate.echoIds()
        assertEquals(32, ids.size)
        assertFalse("最老 8 条应退役", ids.contains("id-1"))
        assertFalse(ids.contains("id-8"))
        assertTrue("最新 32 条在册", ids.contains("id-9"))
        assertTrue(ids.contains("id-40"))
    }

    @Test
    fun `trim 幂等——未超帽不动表`() {
        CaptureGate.clearEchoes()
        CaptureGate.noteEcho("solo")
        CaptureGate.trim()
        assertEquals(setOf("solo"), CaptureGate.echoIds())
    }
}
