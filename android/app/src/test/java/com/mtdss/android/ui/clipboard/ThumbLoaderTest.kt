package com.mtdss.android.ui.clipboard

import com.mtdss.android.ipc.JVal
import com.mtdss.android.ipc.asLong
import com.mtdss.android.ipc.asString
import com.mtdss.android.ipc.opt
import com.mtdss.android.test.TestEnv
import com.mtdss.android.test.TestKit
import org.junit.Assert.assertEquals
import org.junit.Test
import java.util.Base64

/**
 * 共享 ThumbLoader JVM 单测(V4-2m Task 5;评审 Fix1 Important-2 钉面):
 * - 失败负缓存命中**不再发**(containsKey 判命中,null 与缺席可分辨——
 *   `?:` 版负命中落穿重发,防重试风暴不成立,I-2 根因);
 * - 负缓存会话驻留:注入翻转后仍不发(裁定代价,KDoc 钉明);
 * - 成功字节入缓,复用零重发。
 *
 * ThumbLoader 是进程单例:测试键用 t5fix- 前缀防跨测试串缓存。
 */
class ThumbLoaderTest {

    @Test
    fun `负缓存命中不再发 成功缓存复用`() = TestKit.runTest {
        val e = TestEnv()
        try {
            var thumbReqs = 0
            var fail = true
            e.fake.onLine = { conn, line ->
                val req = JVal.parse(String(line, Charsets.UTF_8))
                val id = req.opt("id")!!.asLong()
                when (req.opt("method")!!.asString()) {
                    "clipboard.thumb" -> {
                        thumbReqs += 1
                        if (fail) {
                            conn.sendLine("""{"id":$id,"error":{"code":-32000,"message":"无图注入"}}""")
                        } else {
                            val b64 = Base64.getEncoder().encodeToString(byteArrayOf(1, 2, 3))
                            conn.sendLine("""{"id":$id,"result":{"jpeg_b64":"$b64"}}""")
                        }
                    }
                    else -> error("意外的请求: ${req.opt("method")}")
                }
            }
            // 失败 → null 负缓存入缓
            assertEquals(null, ThumbLoader.load(e.ipc, "t5fix-e1", 0))
            // 负缓存命中:零重发
            assertEquals(null, ThumbLoader.load(e.ipc, "t5fix-e1", 0))
            assertEquals(1, thumbReqs)
            // 会话毒化:注入翻到成功面仍不发(负缓存驻留代价,裁定接受)
            fail = false
            assertEquals(null, ThumbLoader.load(e.ipc, "t5fix-e1", 0))
            assertEquals(1, thumbReqs)
            // 成功面:另键入缓,复用零重发
            assertEquals(listOf<Byte>(1, 2, 3), ThumbLoader.load(e.ipc, "t5fix-e2", 0)?.toList())
            assertEquals(listOf<Byte>(1, 2, 3), ThumbLoader.load(e.ipc, "t5fix-e2", 0)?.toList())
            assertEquals(2, thumbReqs)
        } finally {
            e.close()
        }
    }
}
