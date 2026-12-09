package com.mtdss.android.clipboard

import com.mtdss.android.ipc.ContractViolationException
import com.mtdss.android.ipc.FakeDaemon
import com.mtdss.android.ipc.IpcClient
import com.mtdss.android.ipc.JVal
import com.mtdss.android.ipc.RpcException
import com.mtdss.android.ipc.asLong
import com.mtdss.android.ipc.asString
import com.mtdss.android.ipc.opt
import com.mtdss.android.ipc.toCanonicalJson
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * 剪切板契约面解析矩阵(V4-2m Task 2):golden JSON 样本(文字 / 文件携
 * path+is_dir / 位图 / 预览截断)→ [ClipboardModels.parseClipEntry] 等解析
 * 逐字段断言;畸形缺键容错口径与 Contract.parse 同风格(可选键缺席 = 默认,
 * 必填键缺席 = 契约违规);参数构造 canonical 字节面与 crates/ipc/contract
 * 的 serde_json 键字母序同炉;clipThumb 走伪 daemon 三态(字节 / 空 / 缺键
 * → null,业务错 → RpcException)。
 */
class ClipboardModelsTest {

    /** 样本 id(与 crates/ipc/contract golden 同源,逐字对齐)。 */
    private val idTextA = "80edc817b06c836c89e3536d8dc8b8d7608135c6d4d89b61166862ebab1be5e4"
    private val idFiles = "3d3c4f6cc539b93c9f9cef4786378d0c21b64a7f57c89b9057f77773bfd13474"

    @Test
    fun `文字条目解析——全字段逐一对齐 daemon 投影`() {
        val e = ClipboardModels.parseClipEntry(
            JVal.parse(
                """{"chars":6,"files":[],"id":"$idTextA","kind":"text",""" +
                    """"last_copied_ms":1760000000000,"last_device":"dev-甲机","origin_device":"dev-甲机",""" +
                    """"text":"契约文本·甲","thumbs_n":0,"total_size":0}""",
            ),
        )
        assertEquals(idTextA, e.id)
        val t = e.kind as ClipKind.Text
        assertEquals(6, t.chars)
        assertEquals("文字", e.kind.label)
        assertEquals("契约文本·甲", e.text)
        assertEquals(false, e.textTruncated)
        assertEquals(0, e.files.size)
        assertEquals(0L, e.totalSize)
        assertNull("未截断整键缺省 → null", e.truncatedTotal)
        assertEquals("dev-甲机", e.originDevice)
        assertEquals("dev-甲机", e.lastDevice)
        assertEquals(1760000000000L, e.lastCopiedMs)
        assertEquals(0, e.thumbsN)
    }

    @Test
    fun `文件条目解析——files 携 path 加 is_dir,text 缺席落 null,truncated_total 披露`() {
        val e = ClipboardModels.parseClipEntry(
            JVal.parse(
                """{"chars":0,"files":[""" +
                    """{"is_dir":false,"name":"样本.png","path":"C:\\契约\\样本.png","size":4096},""" +
                    """{"is_dir":true,"name":"契约 目录","path":"/远端/契约 目录/","size":0}],""" +
                    """"id":"$idFiles","kind":"files","last_copied_ms":1760000100000,""" +
                    """"last_device":"dev-乙机","origin_device":"dev-乙机","thumbs_n":1,""" +
                    """"total_size":4096,"truncated_total":7}""",
            ),
        )
        val f = e.kind as ClipKind.Files
        assertEquals(2, f.count)
        assertEquals("文件", e.kind.label)
        assertNull("文件条目 text 整键缺省 → null", e.text)
        assertEquals(false, e.textTruncated)
        assertEquals(7, e.truncatedTotal)
        assertEquals(4096L, e.totalSize)
        assertEquals(1, e.thumbsN)
        assertEquals(2, e.files.size)
        assertEquals("样本.png", e.files[0].name)
        assertEquals(4096L, e.files[0].size)
        assertEquals("C:\\契约\\样本.png", e.files[0].path)
        assertEquals(false, e.files[0].isDir)
        assertEquals("契约 目录", e.files[1].name)
        assertEquals("/远端/契约 目录/", e.files[1].path)
        assertEquals(true, e.files[1].isDir)
    }

    @Test
    fun `位图条目解析——image 判别与缩略图张数`() {
        val e = ClipboardModels.parseClipEntry(
            JVal.parse(
                """{"chars":0,"files":[],"id":"img-fixed-0001","kind":"image",""" +
                    """"last_copied_ms":1760000200000,"last_device":"dev-甲机","origin_device":"dev-甲机",""" +
                    """"text":"","thumbs_n":2,"total_size":40960}""",
            ),
        )
        assertEquals(ClipKind.Image, e.kind)
        assertEquals("图片", e.kind.label)
        assertEquals("", e.text)
        assertEquals(2, e.thumbsN)
        assertEquals(40960L, e.totalSize)
    }

    @Test
    fun `list 页预览截断——text_truncated 在册即 true`() {
        val e = ClipboardModels.parseClipEntry(
            JVal.parse(
                """{"chars":5005,"files":[],"id":"ef3d85d4b6f60ee687edc6245a2ea6c48e90b41e93b3ae26f62ac85f7612c9f4",""" +
                    """"kind":"text","last_copied_ms":1759999999000,"last_device":"dev-甲机",""" +
                    """"origin_device":"dev-甲机","text":"契约长文:xxxx","text_truncated":true,""" +
                    """"thumbs_n":0,"total_size":5013}""",
            ),
        )
        assertEquals(true, e.textTruncated)
        assertEquals("契约长文:xxxx", e.text)
    }

    @Test
    fun `缺键容错——可选键缺席落默认(与既有 parse 同口径)`() {
        // text_truncated / truncated_total / text(仅文件条目整键缺省)缺席面。
        val minimal = ClipboardModels.parseClipEntry(
            JVal.parse(
                """{"chars":1,"files":[],"id":"x1","kind":"text","last_copied_ms":0,""" +
                    """"last_device":"dev-甲机","origin_device":"dev-甲机","text":"a","thumbs_n":0,"total_size":1}""",
            ),
        )
        assertEquals(false, minimal.textTruncated)
        assertNull(minimal.truncatedTotal)
    }

    @Test
    fun `畸形必填缺键与未知 kind——契约违规不猜`() {
        // 必填键缺席(origin_device)→ ContractViolationException。
        try {
            ClipboardModels.parseClipEntry(
                JVal.parse(
                    """{"chars":1,"files":[],"id":"x2","kind":"text","last_copied_ms":0,""" +
                        """"text":"a","thumbs_n":0,"total_size":1}""",
                ),
            )
            fail("必填键缺席须契约违规")
        } catch (e: ContractViolationException) {
            assertTrue(e.message!!.contains("origin_device"))
        }
        // 未知 kind 字面 → 契约违规(kind 集合 text|files|image,daemon 投影恒在集内)。
        try {
            ClipboardModels.parseClipEntry(
                JVal.parse(
                    """{"chars":1,"files":[],"id":"x3","kind":"video","last_copied_ms":0,""" +
                        """"origin_device":"d","text":"a","thumbs_n":0,"total_size":1}""",
                ),
            )
            fail("未知 kind 须契约违规")
        } catch (e: ContractViolationException) {
            assertTrue(e.message!!.contains("video"))
        }
    }

    @Test
    fun `last_device 解析——在册必收 缺席契约违规(#T2a 增补)`() {
        // 在册:last_device 与 origin_device 独立两键(置顶翻 last_device 不翻
        // origin,R4s/R4r),解析逐字必收。
        val e = ClipboardModels.parseClipEntry(
            JVal.parse(
                """{"chars":1,"files":[],"id":"x9","kind":"text","last_copied_ms":5,""" +
                    """"last_device":"dev-乙机","origin_device":"dev-甲机","text":"a","thumbs_n":0,"total_size":1}""",
            ),
        )
        assertEquals("dev-乙机", e.lastDevice)
        assertEquals("dev-甲机", e.originDevice)
        // 缺席:必填键缺席 = 契约违规(daemon 投影恒发,缺席即协议漂移不猜)。
        try {
            ClipboardModels.parseClipEntry(
                JVal.parse(
                    """{"chars":1,"files":[],"id":"x10","kind":"text","last_copied_ms":5,""" +
                        """"origin_device":"dev-甲机","text":"a","thumbs_n":0,"total_size":1}""",
                ),
            )
            fail("last_device 缺席须契约违规")
        } catch (e: ContractViolationException) {
            assertTrue(e.message!!.contains("last_device"))
        }
    }

    @Test
    fun `list 分页解析——entries 加 total 双字段与空仓形态`() {
        val empty = ClipboardModels.parseClipPage(JVal.parse("""{"entries":[],"total":0}"""))
        assertEquals(0, empty.entries.size)
        assertEquals(0L, empty.total)
        val page = ClipboardModels.parseClipPage(
            JVal.parse(
                """{"entries":[""" +
                    """{"chars":6,"files":[],"id":"$idTextA","kind":"text","last_copied_ms":1760000000000,""" +
                    """"last_device":"dev-甲机","origin_device":"dev-甲机","text":"契约文本·甲","thumbs_n":0,"total_size":0}],"total":4}""",
            ),
        )
        assertEquals(1, page.entries.size)
        assertEquals(4L, page.total)
        assertEquals(idTextA, page.entries[0].id)
    }

    @Test
    fun `开关与回执解析——sync_get enabled 与 ok 回执`() {
        assertEquals(true, ClipboardModels.parseClipSyncEnabled(JVal.parse("""{"enabled":true}""")))
        assertEquals(false, ClipboardModels.parseClipSyncEnabled(JVal.parse("""{"enabled":false}""")))
        ClipboardModels.parseClipOk(JVal.parse("""{"ok":true}"""))
        try {
            ClipboardModels.parseClipOk(JVal.parse("""{}"""))
            fail("ok 键缺席须契约违规")
        } catch (e: ContractViolationException) {
            assertTrue(e.message!!.contains("ok"))
        }
    }

    @Test
    fun `参数构造——canonical 键字母序字节面与 golden 同炉`() {
        assertEquals(
            """{"filter":"text","limit":60,"offset":0,"q":"契约","tab":"history"}""",
            ClipboardModels.clipListParams("history", "text", "契约", 0L, 60L).toCanonicalJson(),
        )
        assertEquals("""{"id":"$idFiles"}""", ClipboardModels.clipIdParams(idFiles).toCanonicalJson())
        assertEquals(
            """{"id":"$idFiles","index":0}""",
            ClipboardModels.clipThumbParams(idFiles, 0).toCanonicalJson(),
        )
        assertEquals("""{"enabled":true}""", ClipboardModels.clipSyncSetParams(true).toCanonicalJson())
        assertEquals("""{"text":"契约样本"}""", ClipboardModels.clipCaptureTextParams("契约样本").toCanonicalJson())
    }

    @Test
    fun `clipThumb 三态——字节原样、空缺键 null、业务错 failure`() = runBlocking {
        val fake = FakeDaemon()
        fake.onLine = { conn, line ->
            val req = JVal.parse(String(line, Charsets.UTF_8))
            val id = req.opt("id")!!.asLong()
            when (req.opt("params")!!.opt("id")!!.asString()) {
                "bytes" -> conn.sendLine("""{"id":$id,"result":{"jpeg_b64":"AQI="}}""")
                "empty" -> conn.sendLine("""{"id":$id,"result":{"jpeg_b64":""}}""")
                "nokey" -> conn.sendLine("""{"id":$id,"result":{}}""")
                "err" -> conn.sendLine("""{"id":$id,"error":{"code":1,"message":"缩略图缺席"}}""")
            }
        }
        val client = IpcClient(fake, CoroutineScope(SupervisorJob()), backoff = { 25L })
        try {
            withTimeout(10_000) {
                // 在场:base64 标准 alphabet 解码 = 原样字节(0x01 0x02)。
                assertArrayEquals(byteArrayOf(0x01, 0x02), client.clipThumb("bytes", 0).getOrThrow()!!)
                // 缺席(空串 / 键缺省):null,调用方回退类型图标。
                assertNull("空串 = 缺席 → null", client.clipThumb("empty", 0).getOrThrow())
                assertNull("键缺省 = 缺席 → null", client.clipThumb("nokey", 0).getOrThrow())
                // blob 悬空引用:daemon 业务错「缩略图缺席」→ Result.failure。
                val e = client.clipThumb("err", 0).exceptionOrNull() as RpcException
                assertEquals(1L, e.code)
                assertEquals("缩略图缺席", e.message)
            }
        } finally {
            client.close()
        }
    }
}
