package com.mtdss.android.ui.clipboard

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.mtdss.android.clipboard.ClipActions
import com.mtdss.android.clipboard.ClipEntry
import com.mtdss.android.clipboard.ClipFile
import com.mtdss.android.clipboard.ClipKind
import com.mtdss.android.clipboard.clipSubtitle
import com.mtdss.android.clipboard.relTime
import com.mtdss.android.ipc.DirectoryDevice
import com.mtdss.android.ipc.IpcClient
import androidx.compose.ui.graphics.vector.ImageVector

import com.mtdss.android.clipboard.ClipButton

import com.mtdss.android.ui.common.AppIcons
import com.mtdss.android.ui.common.VectorGlyph

/**
 * 卡面组件库(V4-2m Task 4;PC EntryCard 移动端镜像,spec §2.1):
 * - 设备徽章投影:[deviceColorHexMap](64 色色板按 created_at 升序取位次,
 *   spec §13.4 终端标志色板 verbatim,PC deviceColorMap 同算法)+ 裸 id
 *   回退(快照缺该设备 → 中性点色/裸 id,PC 同口径);
 * - [ClipCardFace]:设备行(点色/名/相对时间)+ kind chip + 副题 + 正文
 *   三分支(文字 6 行预览 / 文件摘要+四缩略真图 / 位图居中 contain)+
 *   主钮行(Task 6,矩阵 = clipboard.ClipActions 纯决策);
 * - 下层 ghost 卡面不在本件(Task 4 裁定:非顶卡 = 纯表面轮廓无内容零取数,
 *   与 PC R4n 同)。
 *
 * 卡面归属设备恒显 **origin_device**(内容真正来源;last_device 是叠堆分组
 * /置顶排序机制面,不得进显示——PC R4r 同裁定),点名/点色由调用侧投影。
 */

/**
 * 终端标志色板(spec §13.4 用户逐格挑选 64 色 verbatim,8 色系×8 明暗档
 * 行主序矩阵;与 PC ui/src/lib/favorites.ts DEVICE_COLOR_HEX 逐字同源)。
 */
val DeviceColorHex: List<String> = listOf(
    "#158cd5", "#d52c15", "#2fd515", "#d58515", "#1548d5", "#d5158f", "#15cfd5", "#7f15d5",
    "#1679b6", "#b62916", "#2cb616", "#b67316", "#1641b6", "#b6167b", "#16b0b6", "#6e16b6",
    "#1e9deb", "#eb361e", "#39eb1e", "#eb961e", "#1e55eb", "#eb1ea0", "#1ee5eb", "#8f1eeb",
    "#1a6593", "#93281a", "#2a931a", "#93611a", "#1a3a93", "#931a67", "#1a8f93", "#5d1a93",
    "#3faef3", "#f3543f", "#57f33f", "#f3a83f", "#3f6ff3", "#f33fb1", "#3fedf3", "#a23ff3",
    "#1f516f", "#6f291f", "#2a6f1f", "#6f4e1f", "#1f356f", "#6f1f52", "#1f6d6f", "#4b1f6f",
    "#1f3e51", "#51251f", "#26511f", "#513c1f", "#1f2d51", "#511f3f", "#1f4f51", "#3b1f51",
    "#1b2c37", "#371e1b", "#1f371b", "#372b1b", "#1b2237", "#371b2c", "#1b3637", "#2a1b37",
)

/**
 * 设备 → 标志色 hex(镜像 PC deviceColorMap / Swift FavoritesPalette.
 * colorMap):按终端**加入账号顺序**(createdAt 升序)取位次 i → 色板
 * [i mod 64];缺 createdAt(旧 daemon)排尾,彼此按 deviceId;createdAt
 * 并列再按 deviceId。零服务端状态,≤64 台必不撞色,>64 台回绕。
 * 纯函数不改入参。
 */
fun deviceColorHexMap(devices: List<DirectoryDevice>): Map<String, String> {
    val sorted = devices.sortedWith(
        compareBy<DirectoryDevice> { it.createdAt == null }
            .thenBy { it.createdAt ?: Long.MAX_VALUE }
            .thenBy { it.deviceId },
    )
    return sorted.mapIndexed { i, d -> d.deviceId to DeviceColorHex[i % DeviceColorHex.size] }
        .toMap()
}

/** 色板 hex(#rrggbb)→ Compose Color(不透明)。 */
internal fun hexColor(hex: String): Color =
    Color(0xFF000000L or (hex.removePrefix("#").toLong(16) and 0xFFFFFFL))

/** 设备点径(卡面行首 10dp 圆点)。 */
private val DotSize = 10.dp
/** kind chip 圆角(小胶囊)。 */
private val ChipShape = RoundedCornerShape(9.dp)

/**
 * 卡面(顶卡独占;[entry] 一张卡,[deviceName]/[dotColor] = origin_device
 * 投影产物,[ipc] = 取图缝(位图正文/文件缩略经共享 [rememberThumb],#T4c),
 * [actions] = 卡片动作收口(主钮行宿主,Task 6)。
 */
@Composable
internal fun ClipCardFace(
    entry: ClipEntry,
    now: Long,
    deviceName: String,
    dotColor: Color,
    ipc: IpcClient,
    actions: ClipActionHub,
    /** R6b:顶卡若非叠堆原始顶(j>0)可置顶(PC canMakeNewest 同构)。 */
    canNewest: Boolean = false,
    /** R6b#3:最新卡 G 方案 NEW 标识(点变 accent + NEW 跟随,PC 同)。 */
    isNewest: Boolean = false,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier.padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        // 设备行:点色 + 名 + 相对时间(装载基准时刻,不逐帧抖动)
        Row(verticalAlignment = Alignment.CenterVertically) {
            // R6b#3:G 方案——最新卡点变 accent 稍大 + NEW 跟随(PC 同形)
            Box(
                Modifier.size(DotSize).background(
                    if (isNewest) MaterialTheme.colorScheme.primary else dotColor,
                    CircleShape,
                ),
            )
            Spacer(Modifier.width(8.dp))
            // R6d#2:NEW 紧跟设备名(PC 同位——名字自适应宽,时间被
            // weight 推右;此前移动端名字 weight(1f) 把 NEW 顶到最右)。
            Text(
                deviceName,
                color = MaterialTheme.colorScheme.onSurface,
                fontSize = 14.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (isNewest) {
                Text(
                    "NEW",
                    Modifier.padding(start = 6.dp),
                    color = MaterialTheme.colorScheme.primary,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    letterSpacing = 1.sp,
                )
            }
            Spacer(Modifier.weight(1f))
            Text(
                relTime(entry.lastCopiedMs, now),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 12.sp,
                maxLines = 1,
            )
        }
        // kind chip + 副题(zh 词面单源 clipboard.ClipProject)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier
                    .background(MaterialTheme.colorScheme.surfaceContainer, ChipShape)
                    .padding(horizontal = 8.dp, vertical = 3.dp),
            ) {
                Text(
                    entry.kind.label,
                    color = MaterialTheme.colorScheme.primary,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Medium,
                )
            }
            Spacer(Modifier.width(8.dp))
            Text(
                clipSubtitle(entry),
                Modifier.weight(1f),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 12.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        // 正文三分支(spec §2.1)
        when (entry.kind) {
            is ClipKind.Text -> TextFace(entry, Modifier.weight(1f))
            is ClipKind.Files -> FilesFace(ipc, entry, Modifier.weight(1f))
            ClipKind.Image -> ImageFace(ipc, entry.id, Modifier.weight(1f))
        }
        // 主钮行(R6b:置顶钮随 canNewest 入排,PC 同构)
        ClipButtonRow(entry, actions, canNewest)
    }
}

/**
 * 主钮行(矩阵决策 [ClipActions.mainButtons] 直投影;首钮 = 主色实底主面,
 * 点按快捷同源):文字 [确定] / 位图 [复制,保存] / 文件 [保存]。在途
 * ([ClipActionHub.busy])全钮禁用,新点按在收口处吞。
 */
@Composable
private fun ClipButtonRow(entry: ClipEntry, actions: ClipActionHub, canNewest: Boolean = false) {
    // R6#4b/R6b 用户钦定:PC 同语言 icon-only 右下角(确定/复制=⧉ 复制形,
    // 保存相册=照片库形,保存文件=下载形)+ 非原始顶卡置顶钮(⤒);词面留
    // a11y(onClickLabel)。
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(7.dp, Alignment.End),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (canNewest) {
            ClipIconButton(
                glyph = AppIcons.actionToTop,
                label = "设为最新",
                enabled = !actions.busy,
                onClick = { actions.makeNewest(entry) {} },
            )
        }
        val mains = ClipActions.mainButtons(entry.kind, canCopyImage = true)
        mains.forEach { b ->
            ClipIconButton(
                glyph = when (b) {
                    ClipButton.CONFIRM, ClipButton.COPY_IMAGE -> AppIcons.actionCopy
                    ClipButton.SAVE_GALLERY -> AppIcons.actionGallery
                    ClipButton.SAVE_FILES -> AppIcons.actionSave
                },
                label = b.label,
                enabled = !actions.busy,
                onClick = { actions.dispatch(entry, b) },
            )
        }
    }
}

/** icon-only 动作钮(R6c 用户钦定:全 unfilled——置顶钮同款 chrome 底
 * + 主色字形,无主色填充钮)。 */
@Composable
private fun ClipIconButton(
    glyph: ImageVector,
    label: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val shape = RoundedCornerShape(9.dp)
    Box(
        Modifier
            .size(30.dp)
            // R3#6:busy 禁用降透明 0.5(iOS opacity 0.5 同源;字形色仍按
            // enabled 分支,叠透明后观感向对端靠)
            .graphicsLayer { alpha = if (enabled) 1f else 0.5f }
            .clip(shape)
            .background(MaterialTheme.colorScheme.surfaceContainer, shape)
            .clickable(onClickLabel = label, enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        VectorGlyph(
            glyph,
            15.dp,
            if (enabled) MaterialTheme.colorScheme.primary
            else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/**
 * 胶囊动作钮(Task 6;页内 chip 胶囊同炉:全圆角 + surfaceContainer 底,
 * 首钮主色实底;禁用降透明,LoginScreen PrimaryButton 同款)。历史展开行
 * 复制/设为最新 同钮复用。
 */
@Composable
internal fun ClipPillButton(
    label: String,
    filled: Boolean,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val shape = RoundedCornerShape(999.dp)
    Box(
        modifier
            .clip(shape)
            .background(
                when {
                    filled && enabled -> MaterialTheme.colorScheme.primary
                    filled -> MaterialTheme.colorScheme.primary.copy(alpha = 0.4f)
                    else -> MaterialTheme.colorScheme.surfaceContainer
                },
                shape,
            )
            .clickable(onClickLabel = label, enabled = enabled, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 7.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            color = when {
                filled -> MaterialTheme.colorScheme.onPrimary
                enabled -> MaterialTheme.colorScheme.primary
                else -> MaterialTheme.colorScheme.onSurfaceVariant
            },
            fontSize = 13.sp,
            fontWeight = FontWeight.SemiBold,
        )
    }
}

/** 文字正文:6 行预览(list 页 4 KiB 帽内文;截断披露小字)。 */
@Composable
private fun TextFace(entry: ClipEntry, modifier: Modifier = Modifier) {
    Column(modifier) {
        Text(
            entry.text ?: "",
            Modifier.fillMaxSize(),
            color = MaterialTheme.colorScheme.onSurface,
            fontSize = 14.sp,
            lineHeight = 22.sp,
            maxLines = 6,
            overflow = TextOverflow.Ellipsis,
        )
        if (entry.textTruncated) {
            Text(
                "已截断,历史页可看全文",
                Modifier.padding(top = 6.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 11.sp,
            )
        }
    }
}

/** 文件正文:摘要由 chip 行副题承担;四缩略格 = 前 4 个成员(真缩略经
 *  共享 [rememberThumb] 取图,#T4c 缓存去重;缩略缺席/失败 = 类型字形兜底,
 *  历史页 ThumbCell 同构;行垂直居中 = iOS filesBody alignment .center 同)。 */
@Composable
private fun FilesFace(
    ipc: IpcClient,
    entry: ClipEntry,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        entry.files.take(4).forEachIndexed { i, f ->
            FileThumbCell(ipc, entry.id, i, f, Modifier.weight(1f))
        }
    }
}

/** 文件缩略格(缩略下标 = 成员位次,daemon thumbs 逐成员序同前;真图
 *  Crop 满格,字形兜底分目录/文档两形)。
 *  R2#1:方格边 = min(格宽, 剩高)——格宽 = 卡面内容宽/N(weight 定宽),
 *  成员少时格宽可达整卡宽,而 fillMaxWidth+aspectRatio(1f) 在定宽入参下
 *  恒取宽为边(高仅被 maxHeight 钳制),满宽方格撑满整个正文区且文件名
 *  被挤到零高不可见;改为 weight(fill=false) 喂剩高(正文高 − 名高),
 *  BoxWithConstraints 双界取小定方(iOS aspectRatio(1, .fit) 同口径,
 *  名恒可见)。 */
@Composable
private fun FileThumbCell(
    ipc: IpcClient,
    id: String,
    index: Int,
    file: ClipFile,
    modifier: Modifier = Modifier,
) {
    val bitmap = rememberThumb(ipc, id, index)
    Column(
        modifier,
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        BoxWithConstraints(
            Modifier.weight(1f, fill = false),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier
                    .size(minOf(maxWidth, maxHeight))
                    .background(MaterialTheme.colorScheme.surfaceContainer, ChipShape),
                contentAlignment = Alignment.Center,
            ) {
                if (bitmap != null) {
                    Image(
                        bitmap = bitmap,
                        contentDescription = file.name,
                        modifier = Modifier.fillMaxSize(),
                        contentScale = ContentScale.Crop,
                    )
                } else {
                    VectorGlyph(
                        if (file.isDir) AppIcons.fileDir else AppIcons.fileDoc,
                        18.dp,
                        if (file.isDir) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                    )
                }
            }
        }
        Text(
            file.name,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            fontSize = 10.5.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** 位图正文:thumbs[0] JPEG 居中 contain(共享 [rememberThumb] 取图——
 *  #T4c:翻卡 wrap 往返会重进组合,进程级缓存保证零重发;缺席/失败 =
 *  类型图标回退)。 */
@Composable
private fun ImageFace(
    ipc: IpcClient,
    id: String,
    modifier: Modifier = Modifier,
) {
    val bitmap = rememberThumb(ipc, id, 0)
    if (bitmap != null) {
        Image(
            bitmap = bitmap,
            contentDescription = "位图预览",
            modifier = modifier.fillMaxSize(),
            contentScale = ContentScale.Fit,
        )
    } else {
        Box(modifier, contentAlignment = Alignment.Center) {
            // R3#6:占位换 mediaImage(原 placeholderBox=Inventory2 与球面
            // 百宝箱字形撞车;iOS `photo` 同位)
            VectorGlyph(
                AppIcons.mediaImage,
                28.dp,
                MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
