package com.mtdss.android.clipboard

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 写回空转闸(终审修复波 Finding 2;spec 同轮裁定逐格钉死):
 * [WriteBackGate.shouldSkip] —— 同 id 条目已在本会话成功写入系统剪贴板者,
 * 重复「写」事件(WriteText/WriteImage)静默跳过(零写板/零 toast/零
 * echo 重挂);异 id 或首事件不跳过照写;ToastOnly(文件指路)不受闸,
 * 同 id 照常提示;[WriteBackGate.reset](登出/开关翻关落点)后记忆清,
 * 同 id 重新放行。
 */
class WriteBackGateTest {

    @Test
    fun `同 id 第二次写事件 → 空转跳过(零写板)`() {
        val gate = WriteBackGate()
        gate.noteWritten("e-1") // 第一轮成功写入(文字)
        assertTrue(gate.shouldSkip("e-1", SyncToSystem.Action.WriteText("同文")))
        gate.noteWritten("e-1") // 位图臂同键域,noteWritten 后同 id 位图事件亦跳过
        assertTrue(gate.shouldSkip("e-1", SyncToSystem.Action.WriteImage))
    }

    @Test
    fun `异 id 事件 → 不跳过照写`() {
        val gate = WriteBackGate()
        gate.noteWritten("e-1")
        assertFalse(gate.shouldSkip("e-2", SyncToSystem.Action.WriteText("新文")))
        assertFalse(gate.shouldSkip("e-2", SyncToSystem.Action.WriteImage))
    }

    @Test
    fun `首事件无写入记忆 → 不跳过`() {
        val gate = WriteBackGate()
        assertFalse(gate.shouldSkip("e-1", SyncToSystem.Action.WriteText("首捕")))
        assertFalse(gate.shouldSkip("e-1", SyncToSystem.Action.WriteImage))
    }

    @Test
    fun `ToastOnly 不受闸(同 id 文件指路照常提示)`() {
        val gate = WriteBackGate()
        gate.noteWritten("e-1")
        assertFalse(
            gate.shouldSkip(
                "e-1",
                SyncToSystem.Action.ToastOnly("文件", SyncToSystem.TOAST_FILES),
            ),
        )
    }

    @Test
    fun `reset 后记忆清(登出与开关翻关落点)——同 id 重新放行`() {
        val gate = WriteBackGate()
        gate.noteWritten("e-1")
        assertTrue(gate.shouldSkip("e-1", SyncToSystem.Action.WriteText("同文")))
        gate.reset()
        assertFalse(gate.shouldSkip("e-1", SyncToSystem.Action.WriteText("同文")))
    }

    @Test
    fun `写失败未记档(noteWritten 未调)→ 同 id 下一轮自然重试`() {
        val gate = WriteBackGate()
        // 写失败路径不调 noteWritten(执行端纪律)——闸内无记忆,不跳过
        assertFalse(gate.shouldSkip("e-1", SyncToSystem.Action.WriteText("失败重试")))
    }
}
