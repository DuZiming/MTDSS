package com.mtdss.android.clipboard

import java.util.Calendar
import org.junit.Assert.assertEquals
import org.junit.Test

/**
 * 当前页叠卡投影 + 卡面派生词纯函数 JVM 单测(V4-2m Task 4;镜像 PC
 * ui/src/lib/clipboardui.ts currentCards/relTime/humanSize/entrySubtitle 同名
 * 语义,单测钉死):
 * - 投影:单设备取最新/多设备每设备一张按时间降序/双 tie-break(id 升序)/
 *   **R4s 置顶语义**(make-newest 只翻 last_copied_ms,last_device 不变 →
 *   叠堆成员不变仅换序);
 * - relTime 七档词面(R3#5 双端统一 spec);humanSize 1024 边界与 GB 封顶;clipSubtitle 三 kind。
 */
class ClipProjectTest {

    /** 条目样板(last_device = 叠堆分组键;origin 缺省同值,R4r 归属常态)。 */
    private fun entry(
        id: String,
        lastDevice: String,
        lastCopiedMs: Long,
        originDevice: String = lastDevice,
        kind: ClipKind = ClipKind.Text(chars = 1),
        text: String? = "样",
        totalSize: Long = 0L,
        files: List<ClipFile> = emptyList(),
        truncatedTotal: Int? = null,
        thumbsN: Int = 0,
    ): ClipEntry = ClipEntry(
        id = id,
        kind = kind,
        text = text,
        textTruncated = false,
        files = files,
        totalSize = totalSize,
        truncatedTotal = truncatedTotal,
        originDevice = originDevice,
        lastDevice = lastDevice,
        lastCopiedMs = lastCopiedMs,
        thumbsN = thumbsN,
    )

    // ── currentCards 投影 ──────────────────────────────────────────────────

    @Test
    fun `单设备 多条目取最新一张`() {
        val a = entry("a", "dev-甲机", 100)
        val b = entry("b", "dev-甲机", 300)
        val c = entry("c", "dev-甲机", 200)
        assertEquals(listOf("b"), currentCards(listOf(a, b, c)).map { it.id })
    }

    @Test
    fun `多设备 每设备一张按时间降序`() {
        val a1 = entry("a1", "dev-甲机", 100)
        val a2 = entry("a2", "dev-甲机", 300)
        val b1 = entry("b1", "dev-乙机", 200)
        // 甲取 a2(300)> 乙 b1(200):降序 [a2, b1];a1 不出现
        assertEquals(listOf("a2", "b1"), currentCards(listOf(a1, b1, a2)).map { it.id })
    }

    @Test
    fun `并列裁决 同设备 id 升序者胜 跨设备整体并列 id 升序稳定次序`() {
        // 同设备并列:ms 相等,id 升序者胜(确定性,不随入参顺序漂)
        val late = entry("z", "dev-甲机", 100)
        val early = entry("a", "dev-甲机", 100)
        assertEquals(listOf("a"), currentCards(listOf(late, early)).map { it.id })
        // 跨设备整体并列:两设备各一张同 ms → id 升序稳定次序
        val b = entry("b", "dev-乙机", 100)
        assertEquals(listOf("a", "b"), currentCards(listOf(late, early, b)).map { it.id })
    }

    @Test
    fun `R4s 置顶后叠堆成员不变仅换序`() {
        val a = entry("a", "dev-甲机", 1000)
        val b = entry("b", "dev-乙机", 2000)
        val before = currentCards(listOf(a, b))
        assertEquals(listOf("b", "a"), before.map { it.id })

        // 置顶 a(make_newest):只翻 last_copied_ms,**last_device 不变**
        // (R4s 用户钦定;卡面归属 origin_device 更与置顶无涉)。
        val bumped = a.copy(lastCopiedMs = 3000)
        assertEquals("dev-甲机", bumped.lastDevice)

        val after = currentCards(listOf(bumped, b))
        // 成员不变(仍 {a,b} 两张,零条目设备不新增/不减),仅换序
        assertEquals(setOf("a", "b"), after.map { it.id }.toSet())
        assertEquals(listOf("a", "b"), after.map { it.id })
    }

    @Test
    fun `R6g 同源设备漂移 lastDevice 不并立两张卡`() {
        // 场景:远端内容被本机前台捕获(lastDevice 漂成本机)后,同源
        // 设备又来一条新内容(不同 id、origin 同源)——originDevice 分组
        // 下仍是一张卡(取更新者)。
        val remote = entry("r", "dev-甲机", 100)
        val captured = remote.copy(lastDevice = "dev-本机", lastCopiedMs = 200)
        val newer = entry("n", "dev-甲机", 300)
        assertEquals(listOf("n"), currentCards(listOf(captured, newer)).map { it.id })
    }

    @Test
    fun `零条目 空卡组`() {
        assertEquals(emptyList<String>(), currentCards(emptyList()).map { it.id })
    }

    // ── relTime 七档词面(R3#5 双端统一 spec)──────────────────────────────

    /** 本地时区定点钟(2026-12-09 12:00;避开各时区夏令时切换窗)。 */
    private fun localMs(year: Int, month: Int, day: Int, hour: Int, minute: Int): Long =
        Calendar.getInstance().apply {
            clear()
            set(year, month - 1, day, hour, minute, 0)
        }.timeInMillis

    @Test
    fun `relTime 七档词面`() {
        val now = localMs(2026, 12, 9, 12, 0)
        // <60s → 刚刚(负差=对端时钟轻漂,同档不炸)
        assertEquals("刚刚", relTime(now - 500, now))
        assertEquals("刚刚", relTime(now - 30_000, now))
        assertEquals("刚刚", relTime(now + 10_000, now))
        // [60s,60m) → N 分钟前
        assertEquals("1 分钟前", relTime(now - 60_000, now))
        assertEquals("1 分钟前", relTime(now - 90_000, now))
        assertEquals("59 分钟前", relTime(now - 59 * 60_000, now))
        // [60m,24h) → N 小时前(跨午夜不跳档)
        assertEquals("2 小时前", relTime(now - 2 * 3_600_000, now))
        // 本地日历昨天 → 昨天 HH:mm(排在 N 天前之前,昨日恒此档)
        assertEquals("昨天 12:00", relTime(localMs(2026, 12, 8, 12, 0), now))
        assertEquals("昨天 09:05", relTime(localMs(2026, 12, 8, 9, 5), now))
        // [24h,7d) 且非昨天 → N 天前(12-08 全天归昨天档;12-07 晚间样本
        // 差 24-48h 而日历非昨天 → 天前档兜住)
        assertEquals("1 天前", relTime(localMs(2026, 12, 7, 23, 0), now))
        assertEquals("2 天前", relTime(localMs(2026, 12, 7, 12, 0), now))
        assertEquals("3 天前", relTime(localMs(2026, 12, 6, 9, 0), now))
        // 恰 7 天 → 出天前档,落 M月d日(本年)
        assertEquals("12月2日", relTime(localMs(2026, 12, 2, 12, 0), now))
        // ≥7d 本年 → M月d日
        assertEquals("12月1日", relTime(localMs(2026, 12, 1, 12, 0), now))
        // 跨年 → yyyy年M月d日
        assertEquals("2025年1月31日", relTime(localMs(2025, 1, 31, 8, 30), now))
    }

    // ── humanSize / clipSubtitle ───────────────────────────────────────────

    @Test
    fun `humanSize 1024 边界与 GB 封顶`() {
        assertEquals("1023 B", humanSize(1023))
        assertEquals("0 B", humanSize(0))
        assertEquals("1.0 KB", humanSize(1024))
        assertEquals("1.5 KB", humanSize(1536))
        assertEquals("1.0 MB", humanSize(1024 * 1024))
        // GB 封顶:超档不再进位,数值照读(PC 同口径)
        assertEquals("1.0 GB", humanSize(1024L * 1024 * 1024))
        assertEquals("1024.0 GB", humanSize(1024L * 1024 * 1024 * 1024))
    }

    @Test
    fun `clipSubtitle 三 kind 词面`() {
        val text = entry("t", "dev-甲机", 1, kind = ClipKind.Text(chars = 6))
        assertEquals("文字 · 6 字", clipSubtitle(text))
        val image = entry("i", "dev-甲机", 1, kind = ClipKind.Image, totalSize = 40_960, text = "")
        assertEquals("图片 · 40.0 KB", clipSubtitle(image))
        val files = entry(
            "f",
            "dev-甲机",
            1,
            kind = ClipKind.Files(count = 2),
            text = null,
            totalSize = 4096,
            files = listOf(
                ClipFile("样本.png", 4096, "C:\\样本.png", isDir = false),
                ClipFile("目录", 0, "/远端/目录/", isDir = true),
            ),
            truncatedTotal = 7,
        )
        assertEquals("2 个文件 · 4.0 KB(已收录 2/共 7)", clipSubtitle(files))
        val filesFull = files.copy(truncatedTotal = null)
        assertEquals("2 个文件 · 4.0 KB", clipSubtitle(filesFull))
    }

    // ── 历史页类型过滤片(Task 5)────────────────────────────────────────────

    @Test
    fun `filterByKind 四臂精确选 kind`() {
        val text = entry("t", "dev-甲机", 1, kind = ClipKind.Text(chars = 1))
        val image = entry("i", "dev-甲机", 2, kind = ClipKind.Image)
        val files = entry(
            "f",
            "dev-甲机",
            3,
            kind = ClipKind.Files(count = 1),
            text = null,
            files = listOf(ClipFile("a.png", 8, "C:\\a.png", isDir = false)),
        )
        val all = listOf(text, image, files)
        // ALL 恒原列表(不重排)
        assertEquals(all, filterByKind(all, HistFilter.ALL))
        // 文字臂精确选:daemon text 服务臂含位图(!is_files),客户端收窄到纯文字
        assertEquals(listOf("t"), filterByKind(all, HistFilter.TEXT).map { it.id })
        assertEquals(listOf("f"), filterByKind(all, HistFilter.FILES).map { it.id })
        assertEquals(listOf("i"), filterByKind(all, HistFilter.IMAGE).map { it.id })
        // 空入参
        assertEquals(emptyList<String>(), filterByKind(emptyList(), HistFilter.IMAGE).map { it.id })
        // 词面(zh 单源钉死)
        assertEquals("全部", HistFilter.ALL.label)
        assertEquals("文字", HistFilter.TEXT.label)
        assertEquals("文件", HistFilter.FILES.label)
        assertEquals("图片", HistFilter.IMAGE.label)
    }

    // ── 历史页按天分组(Task 5)──────────────────────────────────────────────

    @Test
    fun `groupByDay 今天昨天与更早分桶 组序日历日倒序`() {
        val now = localMs(2026, 12, 9, 12, 0)
        val todayNoon = entry("tn", "dev-甲机", now)
        val todayMorn = entry("tm", "dev-甲机", localMs(2026, 12, 9, 9, 0))
        val yestNight = entry("yn", "dev-甲机", localMs(2026, 12, 8, 23, 30))
        val older1 = entry("o1", "dev-甲机", localMs(2026, 12, 1, 8, 0))
        val older2 = entry("o2", "dev-甲机", localMs(2025, 1, 31, 8, 30))
        val groups = groupByDay(listOf(todayNoon, todayMorn, yestNight, older1, older2), now)
        // 组序:今天 → 昨天 → 更早按日历日倒序(跨年也归位)
        assertEquals(listOf("今天", "昨天", "2026-12-01", "2025-01-31"), groups.map { it.label })
        assertEquals(2, groups[0].entries.size)
        assertEquals(1, groups[1].entries.size)
        assertEquals(listOf("o1"), groups[2].entries.map { it.id })
        assertEquals(listOf("o2"), groups[3].entries.map { it.id })
    }

    @Test
    fun `groupByDay 组内按 lastCopiedMs 降序 并列 id 升序`() {
        val now = localMs(2026, 12, 9, 12, 0)
        // 乱序入参(含一组并列 ms):组内显式降序,并列 id 升序(裁定,乱序不漂)
        val a = entry("a", "dev-甲机", now - 3_000)
        val b = entry("b", "dev-甲机", now - 1_000)
        val c1 = entry("z", "dev-甲机", now - 2_000)
        val c2 = entry("y", "dev-甲机", now - 2_000)
        val groups = groupByDay(listOf(a, b, c1, c2), now)
        assertEquals(1, groups.size)
        assertEquals("今天", groups[0].label)
        assertEquals(listOf("b", "y", "z", "a"), groups[0].entries.map { it.id })
    }

    @Test
    fun `groupByDay 跨午夜昨天判定与日历日归桶分离`() {
        // now = 12-09 00:30:昨日 23:59 → 「昨天」(日历分量);前日 → 日期桶
        // (relTime 此刻会说「N 小时前」,分组只看日历日——两各有其面,PC 同注)
        val now = localMs(2026, 12, 9, 0, 30)
        val lateNight = entry("ln", "dev-甲机", localMs(2026, 12, 8, 23, 59))
        val twoDaysAgo = entry("td", "dev-甲机", localMs(2026, 12, 7, 23, 0))
        val groups = groupByDay(listOf(lateNight, twoDaysAgo), now)
        assertEquals(listOf("昨天", "2026-12-07"), groups.map { it.label })
    }

    @Test
    fun `groupByDay 零条目空组`() {
        assertEquals(emptyList<DayGroup>(), groupByDay(emptyList(), localMs(2026, 12, 9, 12, 0)))
    }
}
