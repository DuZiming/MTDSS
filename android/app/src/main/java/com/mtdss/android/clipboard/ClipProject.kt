package com.mtdss.android.clipboard

import java.util.Calendar

/**
 * 当前页卡组投影 + 卡面派生词(V4-2m Task 4;纯 JVM 零 Android 依赖,宿主
 * JVM 单测直驱 [ClipProjectTest])。语义与 PC ui/src/lib/clipboardui.ts 同名
 * 函数逐条镜像(currentCards/relTime/humanSize/entrySubtitle);zh 文案单源
 * 本文件(PC 同裁定:纯函数直接出 zh,单测钉死)。
 */

/**
 * 当前页叠卡投影(PC clipboardui.currentCards 同语义):每 `lastDevice`
 * 取 `lastCopiedMs` 最新一条 = 一张卡;整体按该时间降序(最新设备卡在最上)。
 * 并列裁决双 tie-break(PC 同):
 * - 同设备并列:id 升序者胜(确定性,不随入参顺序漂);
 * - 跨设备整体并列:id 升序稳定次序。
 *
 * 零条目设备不出现(投影只看 entries 在场的 lastDevice)。
 * **R4s 语义**:置顶(make_newest)只翻 lastCopiedMs、lastDevice 不变 →
 * 叠堆成员不变仅换序(成员集与换序后次序由 [ClipProjectTest] 钉)。
 *
 * 纯函数:不改入参,返回新列表。
 */
fun currentCards(entries: List<ClipEntry>): List<ClipEntry> {
    val best = HashMap<String, ClipEntry>()
    for (e in entries) {
        val cur = best[e.lastDevice]
        if (cur == null ||
            e.lastCopiedMs > cur.lastCopiedMs ||
            (e.lastCopiedMs == cur.lastCopiedMs && e.id < cur.id)
        ) {
            best[e.lastDevice] = e
        }
    }
    return best.values.sortedWith(
        compareByDescending<ClipEntry> { it.lastCopiedMs }.thenBy { it.id },
    )
}

// ── 相对时间(五档;PC relTime 同口径)──────────────────────────────────────

private const val MIN_MS = 60_000L
private const val HOUR_MS = 3_600_000L
private const val DAY_MS = 86_400_000L

/** 两位补零(HH:mm / yyyy-MM-dd 拼装共用)。 */
private fun pad2(n: Int): String = if (n < 10) "0$n" else n.toString()

/**
 * 相对时间五档(PC relTime 同口径):
 * - <60s → 「刚刚」(负差=对端时钟轻漂,同档不炸);
 * - [60s,60m) → 「N 分钟前」(向下取整);
 * - [60m,24h) → 「N 小时前」(跨午夜不跳档——小时差优先于日历);
 * - 本地日历昨天 → 「昨天 HH:mm」;
 * - 更早 → 「yyyy-MM-dd」(本地时区,补零)。
 */
fun relTime(ms: Long, now: Long): String {
    val diff = now - ms
    if (diff < MIN_MS) return "刚刚"
    if (diff < HOUR_MS) return "${diff / MIN_MS} 分钟前"
    if (diff < DAY_MS) return "${diff / HOUR_MS} 小时前"
    val cal = Calendar.getInstance().apply { timeInMillis = ms }
    val yesterday = Calendar.getInstance().apply { timeInMillis = now - DAY_MS }
    val sameCalendarDayAsYesterday =
        cal.get(Calendar.YEAR) == yesterday.get(Calendar.YEAR) &&
            cal.get(Calendar.MONTH) == yesterday.get(Calendar.MONTH) &&
            cal.get(Calendar.DAY_OF_MONTH) == yesterday.get(Calendar.DAY_OF_MONTH)
    return if (sameCalendarDayAsYesterday) {
        "昨天 ${pad2(cal.get(Calendar.HOUR_OF_DAY))}:${pad2(cal.get(Calendar.MINUTE))}"
    } else {
        String.format(
            java.util.Locale.ROOT,
            "%04d-%02d-%02d",
            cal.get(Calendar.YEAR),
            cal.get(Calendar.MONTH) + 1,
            cal.get(Calendar.DAY_OF_MONTH),
        )
    }
}

// ── 人读大小(PC humanSize 同口径)──────────────────────────────────────────

/**
 * B/KB/MB/GB(1024 进制,KB 起保留 1 位小数;无 TB 档,GB 封顶——剪切板
 * 条目粒度用不到,封顶值照读,PC 同口径)。
 */
fun humanSize(bytes: Long): String {
    if (bytes < 1024) return "$bytes B"
    val units = listOf("KB", "MB", "GB")
    var v = bytes.toDouble()
    var i = 0
    do {
        v /= 1024.0
        i += 1
    } while (v >= 1024.0 && i < units.size)
    return String.format(java.util.Locale.ROOT, "%.1f %s", v, units[i - 1])
}

// ── 卡面 kind/size 副题(PC entrySubtitle 同口径,zh 单源)───────────────────

/**
 * 卡面 kind/size 副题:
 * - 位图:「图片 · 人读大小」;
 * - 文字:「文字 · N 字」(chars 为 daemon 权威计数);
 * - 文件:「N 个文件 · 人读大小」;截断条目(truncatedTotal 在册)追加
 *   「(已收录 X/共 Y)」——X = 收录面 files.size,Y = 真实总数。
 */
fun clipSubtitle(e: ClipEntry): String = when (val k = e.kind) {
    is ClipKind.Image -> "图片 · ${humanSize(e.totalSize)}"
    is ClipKind.Text -> "文字 · ${k.chars} 字"
    is ClipKind.Files -> {
        val base = "${e.files.size} 个文件 · ${humanSize(e.totalSize)}"
        val t = e.truncatedTotal
        if (t != null) "$base(已收录 ${e.files.size}/共 $t)" else base
    }
}
