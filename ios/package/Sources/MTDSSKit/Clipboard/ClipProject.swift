/// 当前页卡组投影 + 卡面派生词(V4-2m iOS T3/T4;纯 Foundation 零 SwiftUI
/// 依赖,macOS 宿主单测直驱 ClipProjectTests)。语义与 android
/// clipboard/ClipProject.kt 逐条镜像(同出 PC ui/src/lib/clipboardui.ts 同名
/// 函数,currentCards/relTime/humanSize/clipSubtitle);zh 文案单源本文件
/// (PC/安卓同裁定:纯函数直接出 zh,单测钉死)。历史页投影面
/// (``ClipHistFilter``/``filterByKind``/``ClipDayGroup``/``groupByDay``)= T4 增。

import Foundation

/// 当前页叠卡投影(PC clipboardui.currentCards 同语义):每 ``ClipEntry/originDevice``
/// 取 `lastCopiedMs` 最新一条 = 一张卡;整体按该时间降序(最新设备卡在最上)。
/// 并列裁决双 tie-break(PC 同):
/// - 同设备并列:id 升序者胜(确定性,不随入参顺序漂);
/// - 跨设备整体并列:id 升序稳定次序。
///
/// 零条目设备不出现(投影只看 entries 在场的 originDevice)。
/// **R4s 语义**:置顶(make_newest)只翻 lastCopiedMs、originDevice 不变 →
/// 叠堆成员不变仅换序(ClipboardViewModelTests 钉)。
/// **R6g 分组键**:originDevice 而非 lastDevice——lastDevice 会随「谁最后
/// 放进去」漂(fold 接管),同源设备会并立成两张卡;originDevice 永不可变
/// (模型纪律),恒等于「内容来源设备」=用户心智中的「一张卡」。
///
/// 纯函数:不改入参,返回新列表。
public func currentCards(_ entries: [ClipEntry]) -> [ClipEntry] {
    var best: [String: ClipEntry] = [:]
    for e in entries {
        if let cur = best[e.originDevice] {
            if e.lastCopiedMs > cur.lastCopiedMs
                || (e.lastCopiedMs == cur.lastCopiedMs && e.id < cur.id) {
                best[e.originDevice] = e
            }
        } else {
            best[e.originDevice] = e
        }
    }
    return best.values.sorted { a, b in
        if a.lastCopiedMs != b.lastCopiedMs { return a.lastCopiedMs > b.lastCopiedMs }
        return a.id < b.id
    }
}

// MARK: - 相对时间(七档;R3#5 双端统一 spec,android ClipProject.kt relTime
// 逐条镜像——zh 词面逐字一致)

private let clipMinuteMs: Int64 = 60_000
private let clipHourMs: Int64 = 3_600_000
private let clipDayMs: Int64 = 86_400_000

/// 两位补零(HH:mm 拼装共用)。
private func clipPad2(_ n: Int) -> String { n < 10 ? "0\(n)" : "\(n)" }

/// 相对时间统一七档(R3#5 双端单源,android 同档同字面;前三档 + 昨天
/// 沿用 android 现场实测字面,后三档 = R3#5 钉的统一 spec 表):
/// - <60s → 「刚刚」(负差=对端时钟轻漂,同档不炸);
/// - [60s,60m) → 「N 分钟前」(向下取整);
/// - [60m,24h) → 「N 小时前」(跨午夜不跳档——小时差优先于日历);
/// - 本地日历昨天 → 「昨天 HH:mm」(时长档之后才查日历,≥24h 才可达);
/// - [24h,7d) 且非昨天 → 「N 天前」(向下取整);
/// - ≥7d 且本日历年 → 「M月d日」;
/// - 更早(跨年) → 「yyyy年M月d日」(本地时区)。
public func relTime(ms: Int64, now: Int64) -> String {
    let diff = now - ms
    if diff < clipMinuteMs { return "刚刚" }
    if diff < clipHourMs { return "\(diff / clipMinuteMs) 分钟前" }
    if diff < clipDayMs { return "\(diff / clipHourMs) 小时前" }
    let cal = Calendar.current
    let comps = cal.dateComponents(
        [.year, .month, .day, .hour, .minute],
        from: Date(timeIntervalSince1970: Double(ms) / 1000))
    let yesterday = cal.dateComponents(
        [.year, .month, .day],
        from: Date(timeIntervalSince1970: Double(now - clipDayMs) / 1000))
    let sameCalendarDayAsYesterday =
        comps.year == yesterday.year && comps.month == yesterday.month && comps.day == yesterday.day
    if sameCalendarDayAsYesterday {
        return "昨天 \(clipPad2(comps.hour ?? 0)):\(clipPad2(comps.minute ?? 0))"
    }
    if diff < 7 * clipDayMs { return "\(diff / clipDayMs) 天前" }
    let nowYear = cal.component(
        .year, from: Date(timeIntervalSince1970: Double(now) / 1000))
    let m = comps.month ?? 0
    let d = comps.day ?? 0
    if comps.year == nowYear { return "\(m)月\(d)日" }
    return "\(comps.year ?? 0)年\(m)月\(d)日"
}

// MARK: - 人读大小(PC humanSize 同口径)

/// B/KB/MB/GB(1024 进制,KB 起保留 1 位小数;无 TB 档,GB 封顶——剪切板
/// 条目粒度用不到,封顶值照读,PC 同口径)。
public func humanSize(_ bytes: Int64) -> String {
    if bytes < 1024 { return "\(bytes) B" }
    let units = ["KB", "MB", "GB"]
    var v = Double(bytes)
    var i = 0
    repeat {
        v /= 1024.0
        i += 1
    } while v >= 1024.0 && i < units.count
    // printf 语义恒点号小数(Locale.ROOT 同面),不随宿主地区漂。
    return String(format: "%.1f %@", v, units[i - 1])
}

// MARK: - 卡面 kind/size 副题(PC entrySubtitle 同口径,zh 单源)

/// 卡面 kind/size 副题:
/// - 位图:「图片 · 人读大小」;
/// - 文字:「文字 · N 字」(chars 为 daemon 权威计数);
/// - 文件:「N 个文件 · 人读大小」;截断条目(``ClipEntry/truncatedTotal``
///   在册)追加「(已收录 X/共 Y)」——X = 收录面 files.count,Y = 真实总数。
public func clipSubtitle(_ e: ClipEntry) -> String {
    switch e.kind {
    case .image:
        return "图片 · \(humanSize(e.totalSize))"
    case .text(let chars):
        return "文字 · \(chars) 字"
    case .files:
        let base = "\(e.files.count) 个文件 · \(humanSize(e.totalSize))"
        if let t = e.truncatedTotal {
            return "\(base)(已收录 \(e.files.count)/共 \(t))"
        }
        return base
    }
}

// MARK: - 历史页类型过滤片(T4;PC filterEntries 的 kind 臂同语义)

/**
 * 历史页过滤片四臂(spec §2.2 全部/文字/文件/图片;``label`` zh 单源)。
 *
 * **客户端过滤裁定点**(android HistFilter 同注):daemon `clipboard.list`
 * 的 filter 枚举只有 all|text|files 三字面(api.rs parse_clip_list_params,
 * 未知字面 -32602),且 `text` 臂 = !is_files(文字+位图同收)——「图片」
 * 无服务臂、「文字」服务臂比 UI 词面宽。故 kind 片全客户端(PC HistoryPage
 * 同构),服务端恒发 `filter="all"`(daemon 收的字面 verbatim)+ q 交
 * daemon(全文子串,客户端只见 4 KiB 预览复滤会错杀帽外命中)。
 */
public enum ClipHistFilter: CaseIterable, Sendable, Equatable {
    case all
    case text
    case files
    case image

    /// 片面 zh 词(单源,单测钉死)。
    public var label: String {
        switch self {
        case .all: return "全部"
        case .text: return "文字"
        case .files: return "文件"
        case .image: return "图片"
        }
    }

    /// kind 闸:文字=纯文字条目;文件=文件条目;图片=位图条目;all 恒真。
    public func matches(_ e: ClipEntry) -> Bool {
        switch self {
        case .all: return true
        case .text:
            if case .text = e.kind { return true }
            return false
        case .files:
            if case .files = e.kind { return true }
            return false
        case .image:
            if case .image = e.kind { return true }
            return false
        }
    }
}

/// kind 片过滤(纯函数,不改入参):all 恒原列表(不复制);余臂按
/// ``ClipHistFilter/matches(_:)`` 精确 kind 选(daemon text 臂含位图的宽面
/// 在此收窄到 UI 词面)。
public func filterByKind(_ entries: [ClipEntry], _ filter: ClipHistFilter) -> [ClipEntry] {
    if filter == .all { return entries }
    return entries.filter(filter.matches)
}

// MARK: - 历史页按天分组(T4;PC groupByDay 同语义)

/// 按天分组的单组(``label`` = 今天/昨天/yyyy-MM-dd;``entries`` = 组内条目)。
public struct ClipDayGroup: Equatable, Sendable {
    public let label: String
    public let entries: [ClipEntry]

    public init(label: String, entries: [ClipEntry]) {
        self.label = label
        self.entries = entries
    }
}

/**
 * 历史页按天分组(纯函数,单测钉死;PC groupByDay 同语义,android
 * ClipProject.kt groupByDay 逐条镜像):本地时区日历日桶。组标签——本地日历
 * 今天 → 「今天」、日历昨天 → 「昨天」、更早 → 「yyyy-MM-dd」(补零;R3#5
 * 起 ``relTime(ms:now:)`` 末三档改 天前/M月d日/yyyy年M月d日,分组标签仍
 * yyyy-MM-dd 不随——分组是历史页日历桶面,android 同)。**昨天判定与
 * relTime 昨天 band 同一
 * 算形**:`now − 24h` 的日历分量比较(非严格本地午夜减法,PC 同)——两处
 * 共用同一语义。组序 = 日历日倒序(最新日在前);空桶不出现。
 *
 * 组内排序:按 `lastCopiedMs` 降序(并列 id 升序,确定性)。PC 版组内保持
 * 入参序不重排(daemon 降序入参下两者等价);此处按 android 控制器裁定改
 * 显式排序,乱序入参也不漂,与 ``currentCards(_:)`` 的 tie-break 同炉。
 *
 * 与 relTime 的分工(PC 同注):relTime 前三档是时长语义可跨日历日;分组
 * 只看日历日——昨日深夜条目次日晨看,relTime 显示「N 小时前」但归「昨天」
 * 组,两者各有其面不互改。
 */
public func groupByDay(_ entries: [ClipEntry], nowMs: Int64) -> [ClipDayGroup] {
    let cal = Calendar.current
    func dayComps(_ ms: Int64) -> (y: Int, m: Int, d: Int) {
        let c = cal.dateComponents(
            [.year, .month, .day],
            from: Date(timeIntervalSince1970: Double(ms) / 1000))
        return (c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }
    func dayNum(_ c: (y: Int, m: Int, d: Int)) -> Int {
        c.y * 10_000 + c.m * 100 + c.d
    }
    func sameDay(_ a: (y: Int, m: Int, d: Int), _ b: (y: Int, m: Int, d: Int)) -> Bool {
        a.y == b.y && a.m == b.m && a.d == b.d
    }
    let today = dayComps(nowMs)
    let yesterday = dayComps(nowMs - clipDayMs)
    struct Bucket {
        let key: Int
        let label: String
        var items: [ClipEntry]
    }
    var order: [String] = []
    var buckets: [String: Bucket] = [:]
    for e in entries {
        let d = dayComps(e.lastCopiedMs)
        let label: String
        let key: Int
        if sameDay(d, today) {
            label = "今天"
            key = dayNum(today)
        } else if sameDay(d, yesterday) {
            label = "昨天"
            key = dayNum(yesterday)
        } else {
            label = String(format: "%04ld-%02ld-%02ld", d.y, d.m, d.d)
            key = dayNum(d)
        }
        if buckets[label] == nil {
            buckets[label] = Bucket(key: key, label: label, items: [])
            order.append(label)
        }
        buckets[label]!.items.append(e)
    }
    return order
        .compactMap { buckets[$0] }
        .sorted { $0.key > $1.key }
        .map { b in
            ClipDayGroup(label: b.label, entries: b.items.sorted { a, z in
                if a.lastCopiedMs != z.lastCopiedMs { return a.lastCopiedMs > z.lastCopiedMs }
                return a.id < z.id
            })
        }
}
