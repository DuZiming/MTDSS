package com.mtdss.android.clipboard

/**
 * 卡片主钮矩阵(V4-2m Task 6;spec §2.1 裁定 #4 矩阵的纯决策面,PC 无此
 * 面——移动端钦定):kind → 主钮清单。纯 JVM 零 Android 依赖,宿主
 * [com.mtdss.android.clipboard.ClipActionsTest] 直驱。
 */

/** 卡片主钮([label] zh 词面单源,PC clipact.* 同词;显示词同不等于动作同
 *  ——SAVE_GALLERY 落相册、SAVE_FILES 落收件箱,handler 分立)。 */
enum class ClipButton(val label: String) {
    /** 文字卡主钮:写系统剪贴板(setPrimaryClip)→ toast → 去任意 App 粘贴。 */
    CONFIRM("确定"),

    /** 位图卡「复制」:thumbs[0] JPEG → 临时文件 → FileProvider URI →
     *  ClipData.newUri 写板(尽力支持,失败 toast 降级,钮不撤——控制器
     *  裁定:Android 无可靠写入预探针,失败口径在写入期)。 */
    COPY_IMAGE("复制"),

    /** 位图卡「保存」:thumbs[0] JPEG 存相册(MediaStore 插入)。 */
    SAVE_GALLERY("保存"),

    /** 文件卡「保存」:从源设备拉取落盘(download 传输链落收件箱;手机无
     *  文件剪贴板,spec §4 同口径「点保存拉取」)。 */
    SAVE_FILES("保存"),
}

/** 主钮矩阵决策(纯函数;[canCopyImage] 平台能力位——Android 侧无可靠
 *  预探针,UI 恒传 true(失败在写入期降级),参数保留为纯面可测性)。 */
object ClipActions {

    /**
     * 矩阵(spec §2.1 裁定 #4 逐格):
     * - 文字 → [CONFIRM](全支持保底);
     * - 位图 → canCopyImage ? [COPY_IMAGE, SAVE_GALLERY] : [SAVE_GALLERY]
     *   (两钮恒双显,复制失败只 toast 不撤钮);
     * - 文件 → [SAVE_FILES]。
     */
    fun mainButtons(kind: ClipKind, canCopyImage: Boolean): List<ClipButton> = when (kind) {
        is ClipKind.Text -> listOf(ClipButton.CONFIRM)
        ClipKind.Image ->
            if (canCopyImage) {
                listOf(ClipButton.COPY_IMAGE, ClipButton.SAVE_GALLERY)
            } else {
                listOf(ClipButton.SAVE_GALLERY)
            }
        is ClipKind.Files -> listOf(ClipButton.SAVE_FILES)
    }
}
