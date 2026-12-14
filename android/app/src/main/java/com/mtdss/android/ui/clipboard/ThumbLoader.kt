package com.mtdss.android.ui.clipboard

import android.graphics.BitmapFactory
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import com.mtdss.android.ipc.IpcClient
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * 剪切板共享取图器(V4-2m Task 5;Task 4 停泊票 #T4c 归还):id+index →
 * JPEG 字节的进程级 LRU 缓存(LinkedHashMap 访问序淘汰,帽 32 张)——
 * 翻卡 wrap 往返/历史列表滚动复现时零重取(此前当前页 ImageFace 每次进
 * 组合都重发 clipboard.thumb,wrap 一圈 = N 次重复取图,#T4c 根因)。
 *
 * **失败负缓存裁定**:取图失败(回执无 jpeg_b64/业务错/传输错)与「无图」
 * 一样记 null 入缓,会话内不再重发——缩略格成片并发时,失败重试风暴会把
 * IPC 打满(PC ThumbTile 模块缓存的防重发同款裁定;代价 = 瞬时传输抖动
 * 会把该图毒到会话结束,重新进页不恢复,可接受:缩略图永远是可降级面,
 * 行内另有类型字形兜底)。成功字节按 [CAP] LRU 驻留。
 * 取数串行化:单 Mutex 包住「查缓→发 RPC→落缓」,并发同键/异键请求天然
 * 单飞(缩略图几十 KB 级,串行耗时可忽略),免 per-key Deferred 账目。
 * 线格式 = daemon clipboard.thumb 臂(IpcClient.[IpcClient.clipThumb] 已
 * 剥 base64 成字节)。
 */
internal object ThumbLoader {

    /** 缓存帽(张;Task 4 评审裁定 ~32,叠卡 4 层 + 历史缩略条绰绰有余)。 */
    private const val CAP = 32

    private val mutex = Mutex()

    /** 访问序 LRU(值可 null = 失败负缓存,同样占位计入帽)。 */
    private val cache = object : LinkedHashMap<String, ByteArray?>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, ByteArray?>): Boolean =
            size > CAP
    }

    /**
     * 取图(缓存命中零 RPC;键 = id + index——文件条目多缩略,键须含下标)。
     * 命中判定用 `containsKey` 而非 `?:`:值可空,**负缓存(null)与缺席
     * 必须可分辨**,否则负命中落穿重发(评审 Fix1 I-2——`?:` 版下负缓存
     * 是空转,防重试风暴不成立)。
     */
    suspend fun load(ipc: IpcClient, id: String, index: Int): ByteArray? = mutex.withLock {
        val key = "$id\n#$index"
        if (cache.containsKey(key)) return cache[key] // 负缓存命中:null 原样回,不再发
        ipc.clipThumb(id, index).getOrNull().also { cache[key] = it }
    }
}

/**
 * 组合级缩略图([rememberThumb] = [ThumbLoader] + 解码):会话缓存命中零
 * 取图,字节经 BitmapFactory 在 Default 调度器解码(不解主线程);失败/
 * 解码不出 = null(组合内回退类型图标)。id/index 变更即重取。
 *
 * [ipc] 显式入参:工程无 Graph 环境注入(ruling 签名无参版缺状态宿点,
 * 剪切板各组件本就显式接 graph.ipc——ClipCardFace 的 loadThumb 缝位同形)。
 */
@Composable
internal fun rememberThumb(ipc: IpcClient, id: String, index: Int): ImageBitmap? {
    var bitmap by remember(id, index) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(id, index) {
        val bytes = ThumbLoader.load(ipc, id, index) ?: return@LaunchedEffect
        bitmap = withContext(Dispatchers.Default) {
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
        }
    }
    return bitmap
}
