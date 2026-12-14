package com.mtdss.android.clipboard

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.provider.MediaStore
import androidx.core.content.FileProvider
import java.io.File
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * 卡片动作平台写入面(V4-2m Task 6;spec §2.1 裁定 #4 的执行端,矩阵决策
 * 见 [ClipActions]):文字/位图写系统剪贴板 + 位图落相册。纯 Android 面,
 * 无 JVM 单测(决策矩阵已被 [ClipActionsTest] 钉死;本件失败即返回值/false,
 * 调用方 toast 降级,spec「尽力支持」口径)。
 *
 * 线程语义(控制器裁定):[writeText] 在调用线程(Main)直发——
 * ClipboardManager 主线程亲和,前台写合法(Android 10+ 后台写被系统拒,
 * spec §4 同注,卡面动作恒用户前台点按);[writeImage] 线程自包
 * (IO 组装 + Main 落板,调用方调度器无关——终审 F5 补齐),[saveToGallery]
 * 走 [Dispatchers.IO](由调用方裹)。
 */
object ClipboardWriter {

    /** 写板 label(ClipData 描述词,App 品牌单字源)。 */
    private const val CLIP_LABEL = "Synshu"

    /** 位图临时目录(cache/clip_share;FileProvider cache-path 同名)。 */
    private const val CLIP_SHARE_DIR = "clip_share"

    /** FileProvider authority 后缀(manifest `${applicationId}.fileprovider` 同源)。 */
    private const val FILEPROVIDER_SUFFIX = ".fileprovider"

    /** 相册落点(spec §2.1:Pictures/Synshu)。 */
    private const val GALLERY_RELATIVE_PATH = "Pictures/Synshu"

    /** 临时文件滞留窗(过龄清扫;粘出即读、读后即弃,1 天 = 宽限余量)。 */
    private const val STALE_MS = 24L * 60 * 60 * 1000

    /** 取 ClipboardManager(系统服务面)。 */
    private fun clipboard(context: Context): ClipboardManager =
        context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    /**
     * 文字写板([writeText] = setPrimaryClip 纯文本):成功 true;失败
     * false(调用方 toast「复制失败」,PC copyEntry 同降级面)。
     */
    fun writeText(context: Context, text: String): Boolean = try {
        clipboard(context).setPrimaryClip(ClipData.newPlainText(CLIP_LABEL, text))
        true
    } catch (t: Throwable) {
        false
    }

    /**
     * 位图写板(尽力支持,失败 = 降级面 false):JPEG 字节落临时文件
     * `cache/clip_share/clip_<ts>.jpg` → FileProvider content:// URI(粘出
     * 端按 URI 读,无可靠写入预探针,失败口径在写入期——控制器裁定)→
     * `ClipData.newUri`(mime 由 FileProvider 按扩展名探得 image/jpeg)→
     * setPrimaryClip。粘出端读 URI 的读权由系统在粘贴时授予(clip URI
     * grant,FileProvider grantUriPermissions=true 已备)。
     *
     * 破损字节先经 BitmapFactory 校验(解码不出 = 拒写,粘出端白图不如
     * 写前失败);过龄临时文件顺手清扫(目录自净,预览屏 cache 面 同款)。
     *
     * 线程自包(终审修复波 F5 + 复审补齐):IO 段 = 解码校验 + 临时文件 +
     * URI + ClipData 组装(纯数据面,[Dispatchers.IO]);**setPrimaryClip
     * 段自包 [Dispatchers.Main]**(ClipboardManager 主线程亲和,[writeText]
     * 同口径)——自包 = 调用方线程无关(卡面动作 Main.immediate 与同步写回
     * 环 appScope=Default 两类宿主皆正位;复审指出外置 Main 只护住前者,
     * 同步写回路径落板仍在 Default)。IO 段失败 = null 即 false 返回,不落板。
     */
    suspend fun writeImage(context: Context, jpeg: ByteArray): Boolean {
        val clip: ClipData? = withContext(Dispatchers.IO) {
            try {
                if (android.graphics.BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size) == null) {
                    return@withContext null
                }
                val dir = File(context.cacheDir, CLIP_SHARE_DIR)
                if (!dir.exists() && !dir.mkdirs()) return@withContext null
                pruneStale(dir)
                val file = File(dir, "clip_${System.currentTimeMillis()}.jpg")
                file.writeBytes(jpeg)
                val uri = FileProvider.getUriForFile(
                    context,
                    context.packageName + FILEPROVIDER_SUFFIX,
                    file,
                )
                ClipData.newUri(context.contentResolver, CLIP_LABEL, uri)
            } catch (t: Throwable) {
                null
            }
        }
        val data = clip ?: return false
        // 落板自包 Main(与调用方调度器无关;见类注线程语义)
        return withContext(Dispatchers.Main) {
            try {
                clipboard(context).setPrimaryClip(data)
                true
            } catch (t: Throwable) {
                false
            }
        }
    }

    /**
     * 位图落相册(MediaStore Images 插入,spec §2.1:RELATIVE_PATH =
     * Pictures/Synshu):IS_PENDING 舞步(插 pending → 写字节 → 清 pending
     * 发布);mime 恒 image/jpeg(daemon thumbs JPEG 原样字节,IpcClient.
     * clipThumb 同口径)。失败 = 删半成品记录 + Result.failure(调用方
     * toast「保存到相册失败」)。IO 面,调用方裹 Dispatchers.IO。
     */
    fun saveToGallery(context: Context, jpeg: ByteArray): Result<Uri> = runCatching {
        val resolver = context.contentResolver
        val pending = ContentValues().apply {
            put(MediaStore.Images.Media.DISPLAY_NAME, "Synshu-${System.currentTimeMillis()}.jpg")
            put(MediaStore.Images.Media.MIME_TYPE, "image/jpeg")
            put(MediaStore.Images.Media.RELATIVE_PATH, GALLERY_RELATIVE_PATH)
            put(MediaStore.Images.Media.IS_PENDING, 1)
        }
        val uri = resolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, pending)
            ?: throw IOException("MediaStore insert 返回空")
        try {
            resolver.openOutputStream(uri)?.use { it.write(jpeg) }
                ?: throw IOException("openOutputStream 为空")
            val publish = ContentValues().apply {
                put(MediaStore.Images.Media.IS_PENDING, 0)
            }
            resolver.update(uri, publish, null, null)
            uri
        } catch (t: Throwable) {
            runCatching { resolver.delete(uri, null, null) } // 半成品不留在册
            throw t
        }
    }

    /** 过龄临时文件清扫(> 滞留窗即删,尽力面不抛)。 */
    private fun pruneStale(dir: File) {
        val cutoff = System.currentTimeMillis() - STALE_MS
        dir.listFiles()?.forEach { f ->
            if (f.isFile && f.lastModified() < cutoff) runCatching { f.delete() }
        }
    }
}
