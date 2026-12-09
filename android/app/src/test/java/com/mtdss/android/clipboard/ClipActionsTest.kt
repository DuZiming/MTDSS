package com.mtdss.android.clipboard

import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 卡片主钮矩阵纯决策 JVM 单测(V4-2m Task 6;spec §2.1 裁定 #4 矩阵钉死):
 * - 文字卡 → [确定](写系统剪贴板,全支持保底);
 * - 位图卡 canCopyImage=true → [复制, 保存](两钮恒双显——Android 无可靠
 *   预探针,复制失败 = 写入期 toast 降级,钮不撤;控制器裁定);
 * - 位图卡 canCopyImage=false → [保存](降级面:只留保存,文字保底同款);
 * - 文件卡 → [保存](拉取落盘收件箱;手机无文件剪贴板)。
 * 另钉 zh 词面单源(确定/复制/保存/保存;PC clipact.* 同词)。
 */
class ClipActionsTest {

    @Test
    fun `文字卡主钮 只有确定`() {
        assertEquals(
            listOf(ClipButton.CONFIRM),
            ClipActions.mainButtons(ClipKind.Text(chars = 3), canCopyImage = true),
        )
        // canCopyImage 只作用于位图臂,文字臂不受扰
        assertEquals(
            listOf(ClipButton.CONFIRM),
            ClipActions.mainButtons(ClipKind.Text(chars = 0), canCopyImage = false),
        )
    }

    @Test
    fun `位图卡可复制 复制与保存恒双显`() {
        assertEquals(
            listOf(ClipButton.COPY_IMAGE, ClipButton.SAVE_GALLERY),
            ClipActions.mainButtons(ClipKind.Image, canCopyImage = true),
        )
    }

    @Test
    fun `位图卡不可复制 降级只留保存`() {
        assertEquals(
            listOf(ClipButton.SAVE_GALLERY),
            ClipActions.mainButtons(ClipKind.Image, canCopyImage = false),
        )
    }

    @Test
    fun `文件卡主钮 只有保存`() {
        assertEquals(
            listOf(ClipButton.SAVE_FILES),
            ClipActions.mainButtons(ClipKind.Files(count = 2), canCopyImage = true),
        )
        assertEquals(
            listOf(ClipButton.SAVE_FILES),
            ClipActions.mainButtons(ClipKind.Files(count = 0), canCopyImage = false),
        )
    }

    @Test
    fun `主钮词面 zh 单源`() {
        assertEquals("确定", ClipButton.CONFIRM.label)
        assertEquals("复制", ClipButton.COPY_IMAGE.label)
        // 保存两枚(save 目标不同:相册 / 收件箱落盘),显示词同源
        assertEquals("保存", ClipButton.SAVE_GALLERY.label)
        assertEquals("保存", ClipButton.SAVE_FILES.label)
    }
}
