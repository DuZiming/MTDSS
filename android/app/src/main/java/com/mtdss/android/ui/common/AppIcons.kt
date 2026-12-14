package com.mtdss.android.ui.common

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.ContentPasteGo
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.DeleteSweep
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.CreateNewFolder
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.Fullscreen
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.Inventory2
import androidx.compose.material.icons.rounded.Monitor
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PhotoCamera
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Smartphone
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.SwapHoriz
import androidx.compose.material.icons.rounded.Mail
import androidx.compose.material.icons.rounded.Redeem
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.runtime.Stable
import androidx.compose.ui.graphics.vector.ImageVector

/**
 * 中心图标表(r60 #2:官方 Material Icons Rounded 族全量换装——撤手搓
 * MockGlyph 路径面)。选型原则:
 * - **同族 Rounded**:统一圆角笔触,视觉一致(替代描边/填充两态跳变);
 * - **选中态 = 同字形变色 + 胶囊底**(iOS tab 范式),不再切 fill/stroke;
 * - 语义命名集中于此,后续换族只动本表。
 */
object AppIcons {
    /** tab:快捷目录(文件夹)。 */
    val tabFavorites: ImageVector get() = Icons.Rounded.Folder
    /** tab:设备(显示器)。 */
    val tabDevices: ImageVector get() = Icons.Rounded.Monitor
    /** tab:传输(左右互换)。 */
    val tabTransfers: ImageVector get() = Icons.Rounded.SwapHoriz
    /** tab:我的(人像)。 */
    val tabProfile: ImageVector get() = Icons.Rounded.Person

    /** 文件类型:目录。 */
    val fileDir: ImageVector get() = Icons.Rounded.Folder
    /** 文件类型:通用文档(行首/类型页)。 */
    val fileDoc: ImageVector get() = Icons.Rounded.Description

    /** 动作:下载。 */
    val actionDownload: ImageVector get() = Icons.Rounded.Download
    /** 动作:清除已完成(扫帚)。 */
    val actionDeleteSweep: ImageVector get() = Icons.Rounded.DeleteSweep
    /** 动作:删除(单条;剪切板历史左滑删除底/行内钮)。 */
    val actionDelete: ImageVector get() = Icons.Rounded.Delete
    /** 动作:新建/加入快捷(带 + 的文件夹)。 */
    val actionFolderNew: ImageVector get() = Icons.Rounded.CreateNewFolder
    /** 动作:加号。 */
    val actionPlus: ImageVector get() = Icons.Rounded.Add
    /** 动作:刷新。 */
    val actionRefresh: ImageVector get() = Icons.Rounded.Refresh
    /** 动作:搜索。 */
    val actionSearch: ImageVector get() = Icons.Rounded.Search
    /** 动作:关闭/取消。 */
    val actionClose: ImageVector get() = Icons.Rounded.Close
    /** 确认勾(选择圈/全选)。 */
    val check: ImageVector get() = Icons.Rounded.Check

    /** 导航:左/右尖角。 */
    val chevronLeft: ImageVector get() = Icons.Rounded.ChevronLeft
    val chevronRight: ImageVector get() = Icons.Rounded.ChevronRight

    /** 我的页:扫码。 */
    val scanQr: ImageVector get() = Icons.Rounded.QrCodeScanner
    /** 我的页:设置齿轮。 */
    val settings: ImageVector get() = Icons.Rounded.Settings
    /** 我的页占位:库存/钱包/帮助等占位行。 */
    val placeholderBox: ImageVector get() = Icons.Rounded.Inventory2
    /** 扫码 sheet:相机。 */
    val camera: ImageVector get() = Icons.Rounded.PhotoCamera
    /** 媒体占位:图片(图片卡/历史位图兜底;R3#6 换下 Inventory2——占位
     *  与球面百宝箱字形撞车,iOS `photo` 同位)。 */
    val mediaImage: ImageVector get() = Icons.Rounded.Image

    /** 预览:全屏。 */
    val previewFullscreen: ImageVector get() = Icons.Rounded.Fullscreen

    /** 设备选择:手机。 */
    val devicePhone: ImageVector get() = Icons.Rounded.Smartphone

    /** 我的占位行:邮件/评分/权益。 */
    val placeholderMail: ImageVector get() = Icons.Rounded.Mail
    val placeholderStar: ImageVector get() = Icons.Rounded.Star
    val placeholderGift: ImageVector get() = Icons.Rounded.Redeem

    /** 工具球菜单项「剪切板」节点字形(V4-2m T3 悬浮球入口;球面字形已
     *  换百宝箱,本槽仍指旧剪贴板形——环节点 = 剪切板工具入口,语义面)。 */
    val toolClipboard: ImageVector get() = Icons.Rounded.ContentPaste
    /** 悬浮球面字形(R3#3 双端统一「百宝工具箱」;iOS shippingbox.fill 同位,
     *  库存箱形 = Material Rounded 族内最贴近的闭合箱形)。 */
    val toolBall: ImageVector get() = Icons.Rounded.Inventory2
    // R6#4b 卡片动作钮(PC 同语言 icon-only):复制/相册/下载
    // R3#6 双端一致性:Copy/Gallery/Save 三形换装对齐 iOS——ContentCopy
    // (双文档 = doc.on.doc 同形)/PhotoLibrary(photo.on.rectangle 同形)
    // /Download(arrow.down.circle 同形,撤软盘)。
    val actionCopy: ImageVector get() = Icons.Rounded.ContentCopy
    val actionGallery: ImageVector get() = Icons.Rounded.PhotoLibrary
    val actionSave: ImageVector get() = Icons.Rounded.Download
    val actionToTop: ImageVector get() = Icons.Rounded.ArrowUpward
}
