/// 当前页卡组投影 + 卡面派生词(V4-2m iOS T3;纯 Foundation 零 SwiftUI
/// 依赖,macOS 宿主单测直驱 ClipProjectTests)。语义与 android
/// clipboard/ClipProject.kt 逐条镜像(同出 PC ui/src/lib/clipboardui.ts 同名
/// 函数,currentCards/relTime/humanSize/clipSubtitle);zh 文案单源本文件
/// (PC/安卓同裁定:纯函数直接出 zh,单测钉死)。历史页投影面
/// (HistFilter/filterByKind/groupByDay)随 T4 增。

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

// MARK: - 相对时间(五档;PC relTime 同口径)

private let clipMinuteMs: Int64 = 60_000
private let clipHourMs: Int64 = 3_600_000
private let clipDayMs: Int64 = 86_400_000

/// 两位补零(HH:mm / yyyy-MM-dd 拼装共用)。
private func clipPad2(_ n: Int) -> String { n < 10 ? "0\(n)" : "\(n)" }

/// 相对时间五档(PC relTime 同口径):
/// - <60s → 「刚刚」(负差=对端时钟轻漂,同档不炸);
/// - [60s,60m) → 「N 分钟前」(向下取整);
/// - [60m,24h) → 「N 小时前」(跨午夜不跳档——小时差优先于日历);
/// - 本地日历昨天 → 「昨天 HH:mm」;
/// - 更早 → 「yyyy-MM-dd」(本地时区,补零)。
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
    return String(
        format: "%04ld-%02ld-%02ld",
        comps.year ?? 0, comps.month ?? 0, comps.day ?? 0)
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
