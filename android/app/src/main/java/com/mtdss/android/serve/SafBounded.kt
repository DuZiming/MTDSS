package com.mtdss.android.serve

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.async
import kotlinx.coroutines.withTimeoutOrNull
import java.util.concurrent.Executors

/** SAF 开链逐调用界共享缝(V4-1b 终审#1:T13 三桥同面收口——r70h 根修
 *  票「SAF/rendition open 共面」的完整落地面):SAF/MediaStore 开链是不
 *  可取消的阻塞面(ContentResolver 交叉点无 suspension/中断缝)——
 *  withTimeoutOrNull 直包无效,真界 = 竞面:open 落专用双线程池(r70q
 *  照片桥调度器同款房形,Executors.newFixedThreadPool——limitedParallelism
 *  在本仓 coroutines 面不可解,且 Unconfined 测试注入下 async 内联挂死
 *  测试线程),应答协程 withTimeoutOrNull 竞;超时 = 调用方 refuse 稳定
 *  词收口(挂死工作线程自亡,池帽 = 泄漏上界 2 枚/桥;daemon ctrl 面预
 *  算内得词面走导出回退,不再死等)。 */
internal const val SAF_CALL_TIMEOUT_MS: Long = 30_000L

/** 超界稳定词(daemon 透传客户端错误面)。 */
internal const val SAF_CALL_TIMEOUT_WORD: String =
    "SAF 取件超时(30s),系统提供方响应缓慢,请稍后重试"

/** SAF 开链专用池(每桥一份,2 线程守护;挂死泄漏帽 = 2 枚/桥)。 */
internal fun safPool(name: String): CoroutineDispatcher =
    Executors.newFixedThreadPool(2) { r ->
        Thread(r, "mtdss-saf-$name").apply { isDaemon = true }
    }.asCoroutineDispatcher()

/** 竞面:work 落 [scope]×[dispatcher],应答协程限时竞——null = 超界
 *  (调用方 refuse [SAF_CALL_TIMEOUT_WORD];工作协程 cancel 后线程
 *  自亡不占应答面)。 */
internal suspend fun <T> boundedSafCall(
    scope: CoroutineScope,
    dispatcher: CoroutineDispatcher,
    timeoutMs: Long,
    work: suspend CoroutineScope.() -> T,
): T? = withTimeoutOrNull(timeoutMs) {
    scope.async(dispatcher) { work() }.await()
}
