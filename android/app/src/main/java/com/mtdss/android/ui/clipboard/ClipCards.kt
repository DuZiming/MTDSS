package com.mtdss.android.ui.clipboard

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.AsyncImage
import com.mtdss.android.clipboard.ClipEntry
import com.mtdss.android.clipboard.ClipKind
import com.mtdss.android.clipboard.clipSubtitle
import com.mtdss.android.clipboard.relTime
import com.mtdss.android.ipc.DirectoryDevice
import com.mtdss.android.ui.common.AppIcons
import com.mtdss.android.ui.common.VectorGlyph

/**
 * 卡面组件库(V4-2m Task 4;PC EntryCard 移动端镜像,spec §2.1):
 * - 设备徽章投影:[deviceColorHexMap](64 色色板按 created_at 升序取位次,
 *   spec §13.4 终端标志色板 verbatim,PC deviceColorMap 同算法)+ 裸 id
 *   回退(快照缺该设备 → 中性点色/裸 id,PC 同口径);
 * - [ClipCardFace]:设备行(点色/名/相对时间)+ kind chip + 副题 + 正文
 *   三分支(文字 6 行预览 / 文件摘要+四缩略格 / 位图居中 contain);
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
 * 投影产物,[loadThumb] = 位图取图缝(clipboard.thumb(id, 0))。
 */
@Composable
internal fun ClipCardFace(
    entry: ClipEntry,
    now: Long,
    deviceName: String,
    dotColor: Color,
    loadThumb: suspend (String) -> ByteArray?,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier.padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        // 设备行:点色 + 名 + 相对时间(装载基准时刻,不逐帧抖动)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(DotSize).background(dotColor, CircleShape))
            Spacer(Modifier.width(8.dp))
            Text(
                deviceName,
                Modifier.weight(1f),
                color = MaterialTheme.colorScheme.onSurface,
                fontSize = 14.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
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
            is ClipKind.Files -> FilesFace(entry, Modifier.weight(1f))
            ClipKind.Image -> ImageFace(entry.id, loadThumb, Modifier.weight(1f))
        }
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

/** 文件正文:摘要由 chip 行副题承担;四缩略格 = 前 4 个成员(格 = 类型字形 + 名)。 */
@Composable
private fun FilesFace(entry: ClipEntry, modifier: Modifier = Modifier) {
    Row(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        entry.files.take(4).forEach { f ->
            Column(
                Modifier.weight(1f),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Box(
                    Modifier
                        .fillMaxWidth()
                        .aspectRatio(1f)
                        .background(MaterialTheme.colorScheme.surfaceContainer, ChipShape),
                    contentAlignment = Alignment.Center,
                ) {
                    VectorGlyph(
                        if (f.isDir) AppIcons.fileDir else AppIcons.fileDoc,
                        18.dp,
                        if (f.isDir) {
                            MaterialTheme.colorScheme.primary
                        } else {
                            MaterialTheme.colorScheme.onSurfaceVariant
                        },
                    )
                }
                Text(
                    f.name,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    fontSize = 10.5.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** 位图正文:thumbs[0] JPEG 居中 contain(clipThumb 缺席/失败 = 类型图标回退)。 */
@Composable
private fun ImageFace(
    id: String,
    loadThumb: suspend (String) -> ByteArray?,
    modifier: Modifier = Modifier,
) {
    var bytes by remember(id) { mutableStateOf<ByteArray?>(null) }
    LaunchedEffect(id) { bytes = loadThumb(id) }
    val loaded = bytes
    if (loaded != null) {
        AsyncImage(
            model = loaded,
            contentDescription = "位图预览",
            modifier = modifier.fillMaxSize(),
            contentScale = ContentScale.Fit,
        )
    } else {
        Box(modifier, contentAlignment = Alignment.Center) {
            VectorGlyph(
                AppIcons.placeholderBox,
                28.dp,
                MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
