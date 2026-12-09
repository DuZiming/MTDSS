package com.mtdss.android.ui.clipboard

import com.mtdss.android.clipboard.HistFilter
import com.mtdss.android.ipc.JVal
import com.mtdss.android.ipc.MtdssEvent
import com.mtdss.android.ipc.asLong
import com.mtdss.android.ipc.asString
import com.mtdss.android.ipc.opt
import com.mtdss.android.test.TestEnv
import com.mtdss.android.test.TestKit
import com.mtdss.android.test.TestKit.awaitUntil
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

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

    // ── 历史页(Task 5)──────────────────────────────────────────────────────

    /** 历史金样三 kind(text/files/image;时刻取历史 yesterday 附近定点)。 */
    private val hT1 =
        """{"chars":4,"files":[],"id":"h-t1","kind":"text","last_copied_ms":1760000000000,""" +
            """"last_device":"dev-甲机","origin_device":"dev-甲机","text":"样甲","thumbs_n":0,"total_size":0}"""
    private val hF1 =
        """{"chars":0,"files":[{"is_dir":false,"name":"报告.pdf","path":"C:\\报告.pdf","size":99}],""" +
            """"id":"h-f1","kind":"files","last_copied_ms":1760000060000,"last_device":"dev-乙机",""" +
            """"origin_device":"dev-乙机","thumbs_n":0,"total_size":99}"""
    private val hI1 =
        """{"chars":0,"files":[],"id":"h-i1","kind":"image","last_copied_ms":1760000120000,""" +
            """"last_device":"dev-乙机","origin_device":"dev-乙机","text":"","thumbs_n":1,"total_size":2048}"""

    /**
     * 历史伪 daemon:devices 恒答;clipboard.list 按 tab 分岔——current 恒答
     * 单条占位([currentJson]),history 逐次取 [histPages] 队列尾(耗尽恒空窗
     * 同 total);历史请求的 q/offset 序列记入 [histQSeen]/[histOffsetsSeen]
     * 字节级断言用。clipboard.delete 按 [deleteOk] 分岔;[deleteGate] 非 null
     * 时回执扣住直至测试放行(删除在途单槽闸的确定性窗——内存管道回执快过
     * 测试线程推进,单槽断言需扣回执,实时刷新 Task 8 起时序再被扰动后显钉)。
     */
    private fun histScript(
        e: TestEnv,
        histPages: List<Pair<String, Long>>,
        deleteOk: Boolean = true,
        histQSeen: MutableList<String> = mutableListOf(),
        histOffsetsSeen: MutableList<Long> = mutableListOf(),
        currentJson: String = entryA1,
        failHistAt: Set<Int> = emptySet(),
        deleteGate: CountDownLatch? = null,
    ) {
        val queue = ArrayDeque(histPages)
        var histN = 0
        e.fake.onLine = { conn, line ->
            val req = JVal.parse(String(line, Charsets.UTF_8))
            val id = req.opt("id")!!.asLong()
            when (req.opt("method")!!.asString()) {
                "devices" -> conn.sendLine(
                    """{"id":$id,"result":{"devices":$devicesJson,"stale":false}}""",
                )

                "clipboard.list" -> {
                    val p = req.opt("params")!!
                    if (p.opt("tab")!!.asString() == "current") {
                        conn.sendLine("""{"id":$id,"result":{"entries":[$currentJson],"total":1}}""")
                    } else {
                        histN += 1
                        histQSeen.add(p.opt("q")!!.asString())
                        histOffsetsSeen.add(p.opt("offset")!!.asLong())
                        if (histN in failHistAt) {
                            conn.sendLine("""{"id":$id,"error":{"code":-32000,"message":"续载失败注入"}}""")
                        } else {
                            val page = queue.removeFirstOrNull() ?: ("" to 0L)
                            conn.sendLine("""{"id":$id,"result":{"entries":[${page.first}],"total":${page.second}}}""")
                        }
                    }
                }

                "clipboard.delete" -> {
                    deleteGate?.await(5, TimeUnit.SECONDS)
                    if (deleteOk) {
                        conn.sendLine("""{"id":$id,"result":{"ok":true}}""")
                    } else {
                        conn.sendLine("""{"id":$id,"error":{"code":-32000,"message":"删除失败注入"}}""")
                    }
                }

                else -> error("意外的请求: ${req.opt("method")}")
            }
        }
    }

    @Test
    fun `历史装载 投影分组与请求面`() = TestKit.runTest {
        val e = TestEnv()
        try {
            val qSeen = mutableListOf<String>()
            val offsetsSeen = mutableListOf<Long>()
            histScript(e, listOf("$hT1,$hF1,$hI1" to 3L), histQSeen = qSeen, histOffsetsSeen = offsetsSeen)
            val vm = newVm(e)
            // 惰性装载:未进历史页不拉(构造只发 current + devices)
            awaitUntil { vm.state.value.entries.size == 1 }
            assertEquals(0, vm.state.value.histEntries.size)
            vm.histEnsureLoaded()
            awaitUntil { vm.state.value.histEntries.size == 3 }
            val s = vm.state.value
            assertFalse(s.histLoadFailed)
            assertFalse(s.histLoading)
            assertEquals(3L, s.histTotal)
            // 三条同天(定点 2025-10-09 本地)→ 单组,组内 lastCopiedMs 降序
            assertEquals(1, s.histGroups.size)
            assertEquals(listOf("h-i1", "h-f1", "h-t1"), s.histGroups[0].entries.map { it.id })
            // 请求面:filter=all(daemon 收的字面 verbatim)、q 空串、offset 0
            assertEquals(listOf(""), qSeen)
            assertEquals(listOf(0L), offsetsSeen)
        } finally {
            e.close()
        }
    }

    @Test
    fun `历史过滤四臂 客户端即时不发请求`() = TestKit.runTest {
        val e = TestEnv()
        try {
            val qSeen = mutableListOf<String>()
            histScript(e, listOf("$hT1,$hF1,$hI1" to 3L), histQSeen = qSeen)
            val vm = newVm(e)
            vm.histEnsureLoaded()
            awaitUntil { vm.state.value.histEntries.size == 3 }
            fun visibleIds(): List<String> =
                vm.state.value.histGroups.flatMap { g -> g.entries.map { it.id } }

            vm.histSetFilter(HistFilter.TEXT)
            assertEquals(listOf("h-t1"), visibleIds())
            vm.histSetFilter(HistFilter.FILES)
            assertEquals(listOf("h-f1"), visibleIds())
            vm.histSetFilter(HistFilter.IMAGE)
            assertEquals(listOf("h-i1"), visibleIds())
            vm.histSetFilter(HistFilter.ALL)
            assertEquals(listOf("h-i1", "h-f1", "h-t1"), visibleIds())
            // 客户端即时不发请求:历史 list 请求恒 1 次
            assertEquals(1, qSeen.size)
        } finally {
            e.close()
        }
    }

    @Test
    fun `历史搜索去抖 300ms 落参整拉`() = TestKit.runTest {
        val e = TestEnv()
        try {
            val qSeen = mutableListOf<String>()
            histScript(
                e,
                listOf("$hT1,$hF1,$hI1" to 3L, "$hT1" to 1L),
                histQSeen = qSeen,
            )
            val vm = newVm(e)
            vm.histEnsureLoaded()
            awaitUntil { vm.state.value.histEntries.size == 3 }
            // 输入立即上面(去抖不动输入面)
            vm.histSetQInput("样")
            assertEquals("样", vm.state.value.histQInput)
            assertEquals("", vm.state.value.histQ)
            // 尾沿 300ms 静默后落 effective q → 整单重拉(q 随请求)
            awaitUntil { vm.state.value.histQ == "样" }
            awaitUntil { vm.state.value.histEntries.size == 1 }
            assertEquals(listOf("", "样"), qSeen)
            assertEquals(1L, vm.state.value.histTotal)
        } finally {
            e.close()
        }
    }

    @Test
    fun `历史续载 offset 原始页长推进 拼接去重`() = TestKit.runTest {
        val e = TestEnv()
        try {
            val qSeen = mutableListOf<String>()
            val offsetsSeen = mutableListOf<Long>()
            histScript(
                e,
                listOf("$hT1,$hF1" to 4L, "$hI1,$hT1" to 4L),
                histQSeen = qSeen,
                histOffsetsSeen = offsetsSeen,
            )
            val vm = newVm(e)
            vm.histEnsureLoaded()
            awaitUntil { vm.state.value.histEntries.size == 2 }
            assertEquals(listOf("h-t1", "h-f1"), vm.state.value.histEntries.map { it.id })
            vm.histLoadMore()
            awaitUntil { vm.state.value.histEntries.size == 3 }
            // 拼接去重:窗内重影 h-t1 吞掉,新条 h-i1 接尾;total 口径 = 过滤后计数
            assertEquals(listOf("h-t1", "h-f1", "h-i1"), vm.state.value.histEntries.map { it.id })
            assertEquals(4L, vm.state.value.histTotal)
            assertFalse(vm.state.value.histEndReached)
            // offset = 位置游标(原始页长推进 = 2,非去重后条数 3;PC R1-3)
            assertEquals(listOf(0L, 2L), offsetsSeen)
            // 游标已越过列表尾(4 ≥ total 4):闸住不发(PC offset ≥ total 早退同构;
            // 重影移位残差由换 q/整拉重立归正)
            vm.histLoadMore()
            assertEquals(listOf(0L, 2L), offsetsSeen)
            assertEquals(3, vm.state.value.histEntries.size)
        } finally {
            e.close()
        }
    }

    @Test
    fun `历史续载 窗全重影 fresh零 落耗尽闸`() = TestKit.runTest {
        val e = TestEnv()
        try {
            val offsetsSeen = mutableListOf<Long>()
            histScript(
                e,
                // 第二页整窗重影(头部插入移位所致):fresh=0 且游标越过 total → 耗尽
                listOf("$hT1,$hF1" to 4L, "$hT1,$hF1" to 4L),
                histOffsetsSeen = offsetsSeen,
            )
            val vm = newVm(e)
            vm.histEnsureLoaded()
            awaitUntil { vm.state.value.histEntries.size == 2 }
            vm.histLoadMore()
            awaitUntil { vm.state.value.histEndReached }
            assertEquals(2, vm.state.value.histEntries.size)
            assertEquals(listOf(0L, 2L), offsetsSeen)
            // 耗尽后再滚:闸住不发(offset 序列不再增长,防死循环)
            vm.histLoadMore()
            assertEquals(listOf(0L, 2L), offsetsSeen)
        } finally {
            e.close()
        }
    }

    @Test
    fun `历史续载失败 复位装载面可重试`() = TestKit.runTest {
        val e = TestEnv()
        try {
            val offsetsSeen = mutableListOf<Long>()
            histScript(
                e,
                listOf("$hT1,$hF1" to 4L, "$hI1" to 4L),
                failHistAt = setOf(2), // 第一次续载(request 序 2)失败注入
                histOffsetsSeen = offsetsSeen,
            )
            val vm = newVm(e)
            vm.histEnsureLoaded()
            awaitUntil { vm.state.value.histEntries.size == 2 }

            // 续载失败:静默保旧(已载面不动、不落错误面),但装载面复位
            // ——否则 histLoading 恒真把续载/自动续载双闸永久堵死(I-1)
            vm.histLoadMore()
            awaitUntil { !vm.state.value.histLoading }
            assertEquals(2, vm.state.value.histEntries.size)
            assertFalse(vm.state.value.histLoadFailed)
            assertFalse(vm.state.value.histEndReached)

            // 复位后重试:同游标(2)重发,页面拼上
            vm.histLoadMore()
            awaitUntil { vm.state.value.histEntries.size == 3 }
            assertEquals(listOf("h-t1", "h-f1", "h-i1"), vm.state.value.histEntries.map { it.id })
            assertEquals(4L, vm.state.value.histTotal)
            assertEquals(listOf(0L, 2L, 2L), offsetsSeen)
        } finally {
            e.close()
        }
    }

    @Test
    fun `历史删除 成功摘行 total减 失败保行`() = TestKit.runTest {
        val e = TestEnv()
        try {
            // 删除回执扣住:第一路删除的在途窗确定性(单槽闸断言;内存管道
            // 回执快过测试线程,不扣则单槽断言随调度漂——时序钉面)
            val deleteGate = CountDownLatch(1)
            histScript(e, listOf("$hT1,$hF1,$hI1" to 3L), deleteOk = true, deleteGate = deleteGate)
            val vm = newVm(e)
            vm.histEnsureLoaded()
            awaitUntil { vm.state.value.histEntries.size == 3 }

            // 成功:本地摘行 + total-1(零整拉,滚动位不跳,PC 同)
            var done1: Boolean? = null
            var attempted1: Boolean? = null
            vm.deleteHist("h-f1") { ok, att -> done1 = ok; attempted1 = att }
            // 单槽在途:第二路被闸 = 未尝试 (false, false),UI 免误导 toast(Minor-1)
            var gated: Pair<Boolean, Boolean>? = null
            vm.deleteHist("h-i1") { ok, att -> gated = ok to att }
            assertEquals(false to false, gated)
            // 放行回执:第一路完成(busy 清)+ 摘行
            deleteGate.countDown()
            awaitUntil { done1 != null }
            assertEquals(true, done1)
            assertEquals(true, attempted1)
            assertEquals(listOf("h-t1", "h-i1"), vm.state.value.histEntries.map { it.id })
            assertEquals(2L, vm.state.value.histTotal)

            // 失败:保行不摘(PC 同;回执错误走 toast 面)
            histScript(e, listOf("" to 0L), deleteOk = false)
            var done2: Boolean? = null
            var attempted2: Boolean? = null
            vm.deleteHist("h-t1") { ok, att -> done2 = ok; attempted2 = att }
            awaitUntil { done2 != null }
            assertEquals(false, done2)
            assertEquals(true, attempted2)
            assertEquals(listOf("h-t1", "h-i1"), vm.state.value.histEntries.map { it.id })
            assertEquals(2L, vm.state.value.histTotal)
        } finally {
            e.close()
        }
    }

    // ── 实时刷新(Task 8;clipboard_changed → 去抖 → 两页整单重拉)────────────

    /** clipboard.list 请求帧(current/history 全量,字节级断言用)。 */
    private fun listReqs(e: TestEnv): List<JVal> = e.fake.connections[0].received
        .map { JVal.parse(String(it, Charsets.UTF_8)) }
        .filter { it.opt("method")!!.asString() == "clipboard.list" }

    @Test
    fun `实时刷新 事件去抖后当前页重拉 历史未启动不打扰 突发合并`() = TestKit.runTest {
        val e = TestEnv()
        try {
            val changed = MutableSharedFlow<MtdssEvent.ClipboardChanged>(extraBufferCapacity = 16)
            histScript(e, listOf("$hT1,$hF1,$hI1" to 3L))
            val vm = ClipboardViewModel(e.ipc, e.scope, changed, liveDebounceMs = 20)
            awaitUntil { vm.state.value.entries.size == 1 }
            fun currentCount() = listReqs(e)
                .count { it.opt("params")!!.opt("tab")!!.asString() == "current" }
            // 初拉 = 1(current);历史未启动零 history 请求
            assertEquals(1, currentCount())

            // 单事件:去抖(20ms 短窗)后整单重拉 → current 2
            changed.tryEmit(MtdssEvent.ClipboardChanged(listOf("h-t1")))
            awaitUntil { currentCount() == 2 }
            // 历史未启动:惰性装载闸不被事件打扰(零 history 请求)
            assertTrue(listReqs(e).none { it.opt("params")!!.opt("tab")!!.asString() == "history" })

            // 突发三连:去抖 latest-wins 合并 → 只补一刷(current 3 后不涨)
            repeat(3) { changed.tryEmit(MtdssEvent.ClipboardChanged(listOf("x-$it"))) }
            awaitUntil { currentCount() == 3 }
            delay(120) // > 去抖短窗:若未合并,余事件早已各补一刷
            assertEquals(3, currentCount())
        } finally {
            e.close()
        }
    }

    @Test
    fun `实时刷新 历史已启动随事件整单重拉`() = TestKit.runTest {
        val e = TestEnv()
        try {
            val changed = MutableSharedFlow<MtdssEvent.ClipboardChanged>(extraBufferCapacity = 16)
            histScript(e, listOf("$hT1,$hF1,$hI1" to 3L, "$hT1,$hF1" to 2L))
            val vm = ClipboardViewModel(e.ipc, e.scope, changed, liveDebounceMs = 20)
            vm.histEnsureLoaded()
            awaitUntil { vm.state.value.histEntries.size == 3 }
            // 事件 → 两页整单重拉(历史整拉 offset 0,页序随 daemon 降序)
            changed.tryEmit(MtdssEvent.ClipboardChanged(listOf("h-f1")))
            awaitUntil { vm.state.value.histEntries.size == 2 }
            assertEquals(listOf("h-t1", "h-f1"), vm.state.value.histEntries.map { it.id })
        } finally {
            e.close()
        }
    }
}
