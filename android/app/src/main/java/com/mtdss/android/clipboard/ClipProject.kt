package com.mtdss.android.clipboard

import java.util.Calendar

/**
 * 当前页卡组投影 + 卡面派生词(V4-2m Task 4;纯 JVM 零 Android 依赖,宿主
 * JVM 单测直驱 [ClipProjectTest])。语义与 PC ui/src/lib/clipboardui.ts 同名
 * 函数逐条镜像(currentCards/relTime/humanSize/entrySubtitle);zh 文案单源
 * 本文件(PC 同裁定:纯函数直接出 zh,单测钉死)。Task 5 增历史页投影面
 * ([HistFilter]/[filterByKind]/[DayGroup]/[groupByDay])。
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
    // R6g#2 根修(用户钦定「同设备不能两张卡」):分组键 lastDevice →
    // originDevice。lastDevice 会随「谁最后放进去」漂(fold 接管)——手机
    // 前台捕获自己剪贴板里的远端内容(lastDevice=本机)后,该设备下一
    // 条新内容(不同 id)就与之并立成两张同源卡。originDevice 永不可变
    // (模型纪律),恒等于「内容来源设备」=用户心智中的「一张卡」。
    val best = HashMap<String, ClipEntry>()
    for (e in entries) {
        val cur = best[e.originDevice]
        if (cur == null ||
            e.lastCopiedMs > cur.lastCopiedMs ||
            (e.lastCopiedMs == cur.lastCopiedMs && e.id < cur.id)
        ) {
            best[e.originDevice] = e
        }
    }
    return best.values.sortedWith(
        compareByDescending<ClipEntry> { it.lastCopiedMs }.thenBy { it.id },
    )
}

// ── 相对时间(七档;R3#5 双端统一 spec)────────────────────────────────────

private const val MIN_MS = 60_000L
private const val HOUR_MS = 3_600_000L
private const val DAY_MS = 86_400_000L

/** 两位补零(HH:mm / yyyy-MM-dd 拼装共用)。 */
private fun pad2(n: Int): String = if (n < 10) "0$n" else n.toString()

/**
 * 相对时间统一七档(R3#5 双端单源:android/iOS 逐字一致;前三档 + 昨天
 * 沿用 android 现场实测字面,后三档 = R3#5 钉的统一 spec 表;iOS relTime
 * 逐条镜像本档):
 * - <60s → 「刚刚」(负差=对端时钟轻漂,同档不炸);
 * - [60s,60m) → 「N 分钟前」(向下取整);
 * - [60m,24h) → 「N 小时前」(跨午夜不跳档——小时差优先于日历);
 * - 本地日历昨天 → 「昨天 HH:mm」(时长档之后才查日历,≥24h 才可达);
 * - [24h,7d) 且非昨天 → 「N 天前」(向下取整);
 * - ≥7d 且本日历年 → 「M月d日」;
 * - 更早(跨年) → 「yyyy年M月d日」(本地时区)。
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
    if (sameCalendarDayAsYesterday) {
        return "昨天 ${pad2(cal.get(Calendar.HOUR_OF_DAY))}:${pad2(cal.get(Calendar.MINUTE))}"
    }
    if (diff < 7 * DAY_MS) return "${diff / DAY_MS} 天前"
    val m = cal.get(Calendar.MONTH) + 1
    val d = cal.get(Calendar.DAY_OF_MONTH)
    val nowYear = Calendar.getInstance().apply { timeInMillis = now }.get(Calendar.YEAR)
    return if (cal.get(Calendar.YEAR) == nowYear) "${m}月${d}日"
    else "${cal.get(Calendar.YEAR)}年${m}月${d}日"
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

// ── 历史页类型过滤片(Task 5;PC filterEntries 的 kind 臂同语义)──────────────

/**
 * 历史页过滤片四臂(spec §2.2 全部/文字/文件/图片;[label] zh 单源)。
 *
 * **客户端过滤裁定点**:daemon `clipboard.list` 的 filter 枚举只有
 * `all|text|files` 三字面(api.rs parse_clip_list_params,未知字面 -32602),
 * 且 `text` 臂 = `!is_files`(文字+位图同收)——「图片」无服务臂、「文字」
 * 服务臂比 UI 词面宽。故 kind 片全客户端(PC HistoryPage 同构),服务端
 * 恒发 `filter="all"`(daemon 收的字面 verbatim)+ q 交 daemon(全文子串,
 * 客户端只见 4 KiB 预览复滤会错杀帽外命中)。
 */
enum class HistFilter(val label: String) {
    ALL("全部"),
    TEXT("文字"),
    FILES("文件"),
    IMAGE("图片"),
    ;

    /** kind 闸:文字=纯文字条目;文件=文件条目;图片=位图条目;ALL 恒真。 */
    fun matches(e: ClipEntry): Boolean = when (this) {
        ALL -> true
        TEXT -> e.kind is ClipKind.Text
        FILES -> e.kind is ClipKind.Files
        IMAGE -> e.kind is ClipKind.Image
    }
}

/**
 * kind 片过滤(纯函数,不改入参):ALL 恒原列表(不复制);余臂按
 * [HistFilter.matches] 精确 kind 选(文字=纯文字条目,daemon text 臂含
 * 位图的宽面在此收窄到 UI 词面)。
 */
fun filterByKind(entries: List<ClipEntry>, filter: HistFilter): List<ClipEntry> =
    if (filter == HistFilter.ALL) entries else entries.filter(filter::matches)

// ── 历史页按天分组(Task 5;PC groupByDay 同语义)────────────────────────────

/** 按天分组的单组([label] = 今天/昨天/yyyy-MM-dd;[entries] = 组内条目)。 */
data class DayGroup(val label: String, val entries: List<ClipEntry>)

/**
 * 历史页按天分组(纯函数,单测钉死;PC groupByDay 同语义):本地时区日历
 * 日桶。组标签——本地日历今天 → 「今天」、日历昨天 → 「昨天」、更早 →
 * 「yyyy-MM-dd」(补零;R3#5 起 [relTime] 末三档改 天前/M月d日/yyyy年M月d日,
 * 分组标签仍 yyyy-MM-dd 不随——分组是历史页日历桶面,PC 同)。**昨天判定与
 * relTime 昨天 band 同一算形**:`now − 24h` 的日历分量比较(非严格本地午夜减法,
 * PC 同)——两处共用同一语义。组序 = 日历日倒序(最新日在前);空桶不出现。
 *
 * 组内排序:按 `lastCopiedMs` 降序(并列 id 升序,确定性)。PC 版组内保持
 * 入参序不重排(daemon 降序入参下两者等价);此处按控制器裁定改显式排序,
 * 乱序入参也不漂,与 currentCards 的 tie-break 同炉。
 *
 * 与 relTime 的分工(PC 同注):relTime 前三档是时长语义可跨日历日;分组
 * 只看日历日——昨日深夜条目次日晨看,relTime 显示「N 小时前」但归「昨天」
 * 组,两者各有其面不互改。
 */
fun groupByDay(entries: List<ClipEntry>, nowMs: Long): List<DayGroup> {
    val today = Calendar.getInstance().apply { timeInMillis = nowMs }
    val yesterday = Calendar.getInstance().apply { timeInMillis = nowMs - DAY_MS }
    fun dayNum(c: Calendar): Int =
        c.get(Calendar.YEAR) * 10_000 + (c.get(Calendar.MONTH) + 1) * 100 + c.get(Calendar.DAY_OF_MONTH)
    fun sameDay(a: Calendar, b: Calendar): Boolean =
        a.get(Calendar.YEAR) == b.get(Calendar.YEAR) &&
            a.get(Calendar.MONTH) == b.get(Calendar.MONTH) &&
            a.get(Calendar.DAY_OF_MONTH) == b.get(Calendar.DAY_OF_MONTH)
    class Bucket(val key: Int, val label: String, val items: MutableList<ClipEntry>)
    val buckets = LinkedHashMap<String, Bucket>()
    for (e in entries) {
        val d = Calendar.getInstance().apply { timeInMillis = e.lastCopiedMs }
        val label: String
        val key: Int
        when {
            sameDay(d, today) -> {
                label = "今天"
                key = dayNum(today)
            }
            sameDay(d, yesterday) -> {
                label = "昨天"
                key = dayNum(yesterday)
            }
            else -> {
                label = String.format(
                    java.util.Locale.ROOT,
                    "%04d-%02d-%02d",
                    d.get(Calendar.YEAR),
                    d.get(Calendar.MONTH) + 1,
                    d.get(Calendar.DAY_OF_MONTH),
                )
                key = dayNum(d)
            }
        }
        buckets.getOrPut(label) { Bucket(key, label, mutableListOf()) }.items.add(e)
    }
    return buckets.values
        .sortedByDescending { it.key }
        .map {
            DayGroup(
                it.label,
                it.items.sortedWith(
                    compareByDescending<ClipEntry> { it.lastCopiedMs }.thenBy { it.id },
                ),
            )
        }
}
