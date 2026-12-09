package com.mtdss.android.clipboard

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 同步写回决策矩阵(V4-2m Task 8;spec §4 + 控制器裁定逐格钉死):
 * [SyncToSystem.apply] 纯面 —— 前台 × 三 kind × 位图能力位全格 + 后台恒
 * None;ToastOnly 词面(spec §4 原文「文件已入剪切板,点保存拉取」/ 控制器
 * 裁定「图片已同步,可保存到相册」)在此钉死,执行端(SyncWriteBack)只
 * 透传不重拼。防御格:文字条目 text 缺席/空白 = 不写空板(契约外降级)。
 */
class SyncToSystemTest {

    private fun entry(kind: ClipKind, text: String? = null) = ClipEntry(
        id = "e-1",
        kind = kind,
        text = text,
        textTruncated = false,
        files = emptyList(),
        totalSize = 0,
        truncatedTotal = null,
        originDevice = "dev-甲机",
        lastDevice = "dev-甲机",
        lastCopiedMs = 1_760_000_000_000,
        thumbsN = 0,
    )

    private val textEntry = entry(ClipKind.Text(chars = 5), text = "你好剪贴板")
    private val imageEntry = entry(ClipKind.Image)
    private val filesEntry = entry(ClipKind.Files(count = 2))

    // ── 前台矩阵(spec §4 逐格)───────────────────────────────────────────

    @Test
    fun `前台 文字 → WriteText 原文入板(能力位不作用)`() {
        assertEquals(
            SyncToSystem.Action.WriteText("你好剪贴板"),
            SyncToSystem.apply(textEntry, foreground = true, canCopyImage = true),
        )
        assertEquals(
            SyncToSystem.Action.WriteText("你好剪贴板"),
            SyncToSystem.apply(textEntry, foreground = true, canCopyImage = false),
        )
    }

    @Test
    fun `前台 位图 能力位真 → WriteImage 尽力写入`() {
        assertEquals(
            SyncToSystem.Action.WriteImage,
            SyncToSystem.apply(imageEntry, foreground = true, canCopyImage = true),
        )
    }

    @Test
    fun `前台 位图降级 → ToastOnly 词面钉死(图片已同步,可保存到相册)`() {
        assertEquals(
            SyncToSystem.Action.ToastOnly("图片", "图片已同步,可保存到相册"),
            SyncToSystem.apply(imageEntry, foreground = true, canCopyImage = false),
        )
    }

    @Test
    fun `前台 文件 → 恒 ToastOnly 词面钉死(文件已入剪切板,点保存拉取)`() {
        assertEquals(
            SyncToSystem.Action.ToastOnly("文件", "文件已入剪切板,点保存拉取"),
            SyncToSystem.apply(filesEntry, foreground = true, canCopyImage = true),
        )
        assertEquals(
            SyncToSystem.Action.ToastOnly("文件", "文件已入剪切板,点保存拉取"),
            SyncToSystem.apply(filesEntry, foreground = true, canCopyImage = false),
        )
    }

    // ── 后台恒 None(安卓 10+ 后台写板被系统拒,spec §4 前提格)────────────

    @Test
    fun `后台 → 六格全熄恒 None`() {
        for (can in listOf(true, false)) {
            assertEquals(SyncToSystem.Action.None, SyncToSystem.apply(textEntry, false, can))
            assertEquals(SyncToSystem.Action.None, SyncToSystem.apply(imageEntry, false, can))
            assertEquals(SyncToSystem.Action.None, SyncToSystem.apply(filesEntry, false, can))
        }
    }

    // ── 防御格(契约外降级:daemon 契约文字条目 text 恒在,缺席不写空板)────

    @Test
    fun `防御 文字条目 text 缺席或空白 → None 不写空板`() {
        assertEquals(
            SyncToSystem.Action.None,
            SyncToSystem.apply(entry(ClipKind.Text(chars = 0), text = null), true, true),
        )
        assertEquals(
            SyncToSystem.Action.None,
            SyncToSystem.apply(entry(ClipKind.Text(chars = 2), text = "  "), true, true),
        )
    }
}
