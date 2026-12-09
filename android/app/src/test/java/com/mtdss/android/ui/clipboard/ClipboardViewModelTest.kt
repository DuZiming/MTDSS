package com.mtdss.android.ui.clipboard

import com.mtdss.android.ipc.JVal
import com.mtdss.android.ipc.asLong
import com.mtdss.android.ipc.asString
import com.mtdss.android.ipc.opt
import com.mtdss.android.test.TestEnv
import com.mtdss.android.test.TestKit
import com.mtdss.android.test.TestKit.awaitUntil
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 剪切板 VM JVM 单测(V4-2m Task 4;BrowseViewModelTest 同款 TestEnv 伪
 * daemon 台):list("current") → currentCards 投影(每 last_device 最新一张,
 * 按 last_copied 降序)、devices 快照随行(失败不拖累卡组)、翻面 wrap 双向、
 * **翻面不改写剪切板**(零 RPC——copy/make_newest/capture 一概不发)、单卡
 * 不响应、topCard 缩水钳制、首拉失败落错误面/复拉失败保旧。
 */
class ClipboardViewModelTest {

    /** 金样条目(键面与 crates/ipc/contract clipboard.list.golden 同源)。 */
    private val entryA1 =
        """{"chars":6,"files":[],"id":"e-a1","kind":"text","last_copied_ms":1760000000000,""" +
            """"last_device":"dev-甲机","origin_device":"dev-甲机","text":"甲一","thumbs_n":0,"total_size":0}"""
    private val entryA2 =
        """{"chars":0,"files":[{"is_dir":false,"name":"样本.png","path":"C:\\样本.png","size":4096}],""" +
            """"id":"e-a2","kind":"files","last_copied_ms":1760000060000,"last_device":"dev-甲机",""" +
            """"origin_device":"dev-甲机","thumbs_n":1,"total_size":4096}"""
    private val entryB1 =
        """{"chars":3,"files":[],"id":"e-b1","kind":"text","last_copied_ms":1760000030000,""" +
            """"last_device":"dev-乙机","origin_device":"dev-乙机","text":"乙一","thumbs_n":0,"total_size":0}"""

    private val devicesJson =
        """[{"device_id":"dev-甲机","name":"甲机","platform":"windows","online":true,"created_at":100},""" +
            """{"device_id":"dev-乙机","name":"乙机","platform":"linux","online":true,"created_at":200}]"""

    /** 伪 daemon 脚本:devices 恒答;clipboard.list 按 [listOk]/[entriesJson] 分岔。 */
    private fun script(e: TestEnv, entriesJson: String, total: Int, listOk: Boolean = true) {
        e.fake.onLine = { conn, line ->
            val req = JVal.parse(String(line, Charsets.UTF_8))
            val id = req.opt("id")!!.asLong()
            when (req.opt("method")!!.asString()) {
                "devices" -> conn.sendLine(
                    """{"id":$id,"result":{"devices":$devicesJson,"stale":false}}""",
                )

                "clipboard.list" ->
                    if (listOk) {
                        conn.sendLine("""{"id":$id,"result":{"entries":[$entriesJson],"total":$total}}""")
                    } else {
                        conn.sendLine("""{"id":$id,"error":{"code":3,"message":"未登录,请先 login.verify"}}""")
                    }

                else -> error("意外的请求: ${req.opt("method")}")
            }
        }
    }

    private fun newVm(e: TestEnv): ClipboardViewModel = ClipboardViewModel(e.ipc, e.scope)

    @Test
    fun `装载 current 投影 devices 快照与请求面`() = TestKit.runTest {
        val e = TestEnv()
        try {
            script(e, "$entryA1,$entryA2,$entryB1", total = 3)
            val vm = newVm(e)
            // 投影:甲取最新 e-a2(060000)> 乙 e-b1(030000);e-a1 不出现
            awaitUntil { vm.state.value.entries.size == 2 }
            assertEquals(listOf("e-a2", "e-b1"), vm.state.value.entries.map { it.id })
            assertEquals(2, vm.state.value.devices.size)
            assertFalse(vm.state.value.loading)
            assertFalse(vm.state.value.loadFailed)
            // topCard = 翻面游标所指(初始 0 = 最新卡)
            assertEquals("e-a2", vm.state.value.topCard()!!.id)
            // 请求面:tab = current;无预览过滤(q 空串)
            val listReq = e.fake.connections[0].received
                .map { JVal.parse(String(it, Charsets.UTF_8)) }
                .first { it.opt("method")!!.asString() == "clipboard.list" }
            assertEquals("current", listReq.opt("params")!!.opt("tab")!!.asString())
            assertEquals("", listReq.opt("params")!!.opt("q")!!.asString())
        } finally {
            e.close()
        }
    }

    @Test
    fun `翻面 wrap 双向 零写板请求`() = TestKit.runTest {
        val e = TestEnv()
        try {
            script(e, "$entryA1,$entryA2,$entryB1", total = 3)
            val vm = newVm(e)
            awaitUntil { vm.state.value.entries.size == 2 }

            // 翻面:0 → 1 → 0(向下 wrap)
            vm.flipBy(1)
            assertEquals(1, vm.state.value.flip)
            assertEquals("e-b1", vm.state.value.topCard()!!.id)
            vm.flipBy(1)
            assertEquals(0, vm.state.value.flip)
            // 向上翻(滑下):0 → wrap 回末张
            vm.flipBy(-1)
            assertEquals(1, vm.state.value.flip)
            // 绝对位(点 ghost 卡)
            vm.flipTo(0)
            assertEquals(0, vm.state.value.flip)
            vm.flipTo(9) // 越界钳制
            assertEquals(1, vm.state.value.flip)

            // 翻面不改写剪切板:全程零 RPC(copy/make_newest/capture 一概不发;
            // 在册请求仅装载两件 = devices + clipboard.list)
            val methods = e.fake.connections[0].received
                .map { JVal.parse(String(it, Charsets.UTF_8)).opt("method")!!.asString() }
            assertTrue(methods.all { it == "devices" || it == "clipboard.list" })
            assertEquals(2, methods.size)
        } finally {
            e.close()
        }
    }

    @Test
    fun `单卡翻面不响应 缩水后 topCard 钳制`() = TestKit.runTest {
        val e = TestEnv()
        try {
            script(e, "$entryA1,$entryA2,$entryB1", total = 3)
            val vm = newVm(e)
            awaitUntil { vm.state.value.entries.size == 2 }
            vm.flipTo(1)

            // 卡组缩水(重拉只余一张):flip=1 越界 → topCard 钳到现存末张
            script(e, entryA1, total = 1)
            vm.reload()
            awaitUntil { vm.state.value.entries.size == 1 }
            assertEquals("e-a1", vm.state.value.topCard()!!.id)

            // 单卡:翻面不响应(恒 0)
            vm.flipBy(1)
            assertEquals(0, vm.state.value.flip)
            vm.flipBy(-1)
            assertEquals(0, vm.state.value.flip)
        } finally {
            e.close()
        }
    }

    @Test
    fun `首拉失败落错误面 复拉成功清错误面`() = TestKit.runTest {
        val e = TestEnv()
        try {
            script(e, entryA1, total = 1, listOk = false)
            val vm = newVm(e)
            awaitUntil { vm.state.value.loadFailed }
            assertFalse(vm.state.value.loading)
            assertTrue(vm.state.value.entries.isEmpty())
            assertNull(vm.state.value.topCard())

            // 复拉成功:错误面清,卡组就位
            script(e, entryA1, total = 1)
            vm.reload()
            awaitUntil { vm.state.value.entries.size == 1 }
            assertFalse(vm.state.value.loadFailed)
            assertEquals("e-a1", vm.state.value.topCard()!!.id)
        } finally {
            e.close()
        }
    }

    @Test
    fun `复拉失败保旧数据`() = TestKit.runTest {
        val e = TestEnv()
        try {
            script(e, "$entryA1,$entryA2,$entryB1", total = 3)
            val vm = newVm(e)
            awaitUntil { vm.state.value.entries.size == 2 }

            script(e, entryA1, total = 1, listOk = false)
            vm.reload()
            awaitUntil { !vm.state.value.loading }
            // 保旧:卡组/快照不动,不落错误面(PC loadedRef 同构)
            assertFalse(vm.state.value.loadFailed)
            assertEquals(2, vm.state.value.entries.size)
            assertEquals(2, vm.state.value.devices.size)
        } finally {
            e.close()
        }
    }
}
