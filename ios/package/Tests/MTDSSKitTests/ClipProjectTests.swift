import XCTest
import MTDSSKit

/// 当前页 + 历史页投影纯函数单测(V4-2m iOS T3/T4;镜像 android
/// ClipProjectTest):currentCards(R6g 分组键/双 tie-break/R4s 置顶成员
/// 不变)、relTime 七档(R3#5 双端统一 spec)、humanSize 四档、clipSubtitle
/// 三 kind + 截断披露、
/// ClipHistFilter 四臂、filterByKind、groupByDay(今天/昨天/yyyy-MM-dd 三
/// band/组序/组内序/tie-break)。zh 词面逐字钉死。
///
/// 时间样本取「今日正午」锚(避开时区/夏令时把 ±小时样本漂过日历日);
/// 日历断言一律由 Calendar.current 现算期望值,不硬编码日期串。
final class ClipProjectTests: XCTestCase {

    /// 条目构造助手(测试面最小字段;text 形;last 在 ms 前——调用序即声明序。
    /// files 形按 kind.count 造足真实成员——clipSubtitle 数的是 files.count)。
    private func entry(
        id: String, origin: String, last: String? = nil, ms: Int64,
        kind: ClipKind = .text(chars: 1), totalSize: Int64 = 0,
        truncatedTotal: Int? = nil,
    ) -> ClipEntry {
        let files: [ClipFile]
        if case .files(let n) = kind {
            files = (0..<n).map { ClipFile(name: "f\($0)", size: 0, path: nil, isDir: false) }
        } else {
            files = []
        }
        return ClipEntry(
            id: id, kind: kind, text: "样本", textTruncated: false,
            files: files, totalSize: totalSize, truncatedTotal: truncatedTotal,
            originDevice: origin, lastDevice: last ?? origin, lastCopiedMs: ms, thumbsN: 0)
    }

    /// 今日正午(Unix 毫秒;本地时区日历锚)。
    private func noon(_ dayOffset: Int = 0, hour: Int = 12, minute: Int = 0) -> Int64 {
        var cal = Calendar.current
        cal.timeZone = .current
        let today = cal.startOfDay(for: Date())
        let target = cal.date(
            byAdding: .day, value: dayOffset,
            to: today)!.addingTimeInterval(TimeInterval(hour * 3600 + minute * 60))
        return Int64(target.timeIntervalSince1970 * 1000)
    }

    // MARK: currentCards(R6g 分组键)

    /// 单设备多条目:每 originDevice 只留最新一张(R6g:同设备不能两张卡,
    /// lastDevice 漂移不破组——两样本 lastDevice 各异,组键恒 origin)。
    func testCurrentCardsOnePerOriginDeviceLatestWins() {
        let cards = currentCards([
            entry(id: "a", origin: "dev-甲", last: "dev-乙", ms: 100),
            entry(id: "b", origin: "dev-甲", last: "dev-甲", ms: 300),
            entry(id: "c", origin: "dev-甲", ms: 200),
        ])
        XCTAssertEqual(cards.map(\.id), ["b"], "同源三样本折叠为一张,最新胜出")
    }

    /// 多设备:每设备一张,整体按 lastCopiedMs 降序(最新设备卡在最上)。
    func testCurrentCardsMultiDeviceDescending() {
        let cards = currentCards([
            entry(id: "a", origin: "dev-甲", ms: 100),
            entry(id: "b", origin: "dev-乙", ms: 300),
            entry(id: "c", origin: "dev-丙", ms: 200),
        ])
        XCTAssertEqual(cards.map(\.id), ["b", "c", "a"], "每设备一张,降序")
    }

    /// 同设备同毫秒并列:id 升序者胜(确定性,不随入参顺序漂)。
    func testCurrentCardsSameDeviceTieByIdAscending() {
        let forward = currentCards([
            entry(id: "z", origin: "dev-甲", ms: 100),
            entry(id: "a", origin: "dev-甲", ms: 100),
        ])
        let backward = currentCards([
            entry(id: "a", origin: "dev-甲", ms: 100),
            entry(id: "z", origin: "dev-甲", ms: 100),
        ])
        XCTAssertEqual(forward.map(\.id), ["a"], "同设备同毫秒:id 小者胜")
        XCTAssertEqual(backward.map(\.id), ["a"], "入参顺序不影响裁决")
    }

    /// 跨设备整体并列:id 升序稳定次序(降序主键并列后按 id 升)。
    func testCurrentCardsCrossDeviceTieByIdAscending() {
        let cards = currentCards([
            entry(id: "z", origin: "dev-乙", ms: 100),
            entry(id: "a", origin: "dev-甲", ms: 100),
        ])
        XCTAssertEqual(cards.map(\.id), ["a", "z"], "跨设备同毫秒:id 升序稳定次序")
    }

    /// 空入参 → 空卡组。
    func testCurrentCardsEmptyInput() {
        XCTAssertTrue(currentCards([]).isEmpty)
    }

    /// R4s:置顶(make_newest)只翻 lastCopiedMs、originDevice 不变 →
    /// 叠堆成员不变仅换序(置顶设备卡回顶)。
    func testCurrentCardsMakeNewestReordersWithoutMembershipChange() {
        let before = currentCards([
            entry(id: "a", origin: "dev-甲", ms: 100),
            entry(id: "b", origin: "dev-乙", ms: 300),
        ])
        XCTAssertEqual(before.map(\.id), ["b", "a"])
        // 设为最新:a 的 lastCopiedMs 翻到 400(成员仍两卡,次序翻转)
        let after = currentCards([
            entry(id: "a", origin: "dev-甲", ms: 400),
            entry(id: "b", origin: "dev-乙", ms: 300),
        ])
        XCTAssertEqual(after.map(\.id), ["a", "b"], "置顶后换序")
        XCTAssertEqual(Set(after.map(\.id)), Set(before.map(\.id)), "成员集不变")
    }

    // MARK: relTime(七档;R3#5 双端统一 spec)

    func testRelTimeJustNow() {
        let now = noon()
        XCTAssertEqual(relTime(ms: now - 30_000, now: now), "刚刚")
        // 负差 = 对端时钟轻漂,同档不炸
        XCTAssertEqual(relTime(ms: now + 30_000, now: now), "刚刚")
    }

    func testRelTimeMinutes() {
        let now = noon()
        XCTAssertEqual(relTime(ms: now - 60_000, now: now), "1 分钟前", "60s 整入分钟档")
        XCTAssertEqual(relTime(ms: now - 90_000, now: now), "1 分钟前", "90s 向下取整入分钟档")
        XCTAssertEqual(relTime(ms: now - 5 * 60_000, now: now), "5 分钟前")
        XCTAssertEqual(relTime(ms: now - 5 * 60_000 + 59_000, now: now), "4 分钟前", "向下取整")
    }

    func testRelTimeHours() {
        let now = noon()
        XCTAssertEqual(relTime(ms: now - 3_600_000, now: now), "1 小时前", "60m 整入小时档")
        XCTAssertEqual(relTime(ms: now - 3 * 3_600_000, now: now), "3 小时前")
    }

    func testRelTimeYesterdayBand() {
        // 22:00 锚:昨晨样本累计差 ≥24h 才落昨天档(正午锚会先落「N 小时前」
        // ——relTime 前三档是时长语义,可跨日历日;android 同语义)
        let now = noon(hour: 22)
        // 恰 24h 前(正午锚:日历日必为昨天,跨时区/夏令时稳)
        XCTAssertEqual(relTime(ms: noon() - 86_400_000, now: noon()), "昨天 12:00")
        // 昨天任意时刻(非 24h 整;日历日判定,非严格时长)
        XCTAssertEqual(relTime(ms: noon(-1, hour: 8, minute: 5), now: now), "昨天 08:05")
    }

    func testRelTimeDaysBand() {
        // [24h,7d) 且非昨天 → N 天前(R3#5 统一档):昨天档先拦(昨日恒
        // 「昨天 HH:mm」,见 testRelTimeYesterdayBand),非昨天的 24-48h 尾
        // 样本 = 前日 23:00(差 37h,向下取整 1 天)。
        let now = noon()
        XCTAssertEqual(relTime(ms: noon(-2, hour: 23), now: now), "1 天前", "37h 非昨天 → 1 天前")
        XCTAssertEqual(relTime(ms: noon(-2, hour: 6), now: now), "2 天前", "前日 54h 非昨天 → 2 天前")
        XCTAssertEqual(relTime(ms: noon(-3, hour: 9, minute: 7), now: now), "3 天前")
    }

    func testRelTimeDateBands() {
        let now = noon()
        let cal = Calendar.current
        // 9 天前样本(恰 7 天边界判定由 android ClipProjectTest 钉,此处取
        // 非边界防夏令时漂档)。样本年 == 现年 → M月d日;年初九天窗口样本
        // 会落跨年 → yyyy年M月d日——期望串按日历现算,词面/无补零/无连字符
        // 形仍钉死。
        let sample = noon(-9)
        let s = cal.dateComponents(
            [.year, .month, .day], from: Date(timeIntervalSince1970: Double(sample) / 1000))
        let n = cal.dateComponents(
            [.year], from: Date(timeIntervalSince1970: Double(now) / 1000))
        let expected = s.year == n.year
            ? "\(s.month!)月\(s.day!)日"
            : "\(s.year!)年\(s.month!)月\(s.day!)日"
        XCTAssertEqual(relTime(ms: sample, now: now), expected, "≥7d 本年/跨年 = M月d日/yyyy年M月d日")
        // 跨年(370 天前必跨年界)→ yyyy年M月d日
        let old = noon(-370, hour: 8, minute: 30)
        let ocomps = cal.dateComponents(
            [.year, .month, .day], from: Date(timeIntervalSince1970: Double(old) / 1000))
        XCTAssertEqual(
            relTime(ms: old, now: now),
            "\(ocomps.year!)年\(ocomps.month!)月\(ocomps.day!)日",
            "跨年 = yyyy年M月d日")
    }

    // MARK: humanSize(四档)

    func testHumanSizeBands() {
        XCTAssertEqual(humanSize(0), "0 B")
        XCTAssertEqual(humanSize(512), "512 B")
        XCTAssertEqual(humanSize(1023), "1023 B")
        XCTAssertEqual(humanSize(1024), "1.0 KB")
        XCTAssertEqual(humanSize(1536), "1.5 KB")
        XCTAssertEqual(humanSize(1024 * 1024), "1.0 MB")
        XCTAssertEqual(humanSize(5 * 1024 * 1024), "5.0 MB")
        XCTAssertEqual(humanSize(1024 * 1024 * 1024), "1.0 GB")
        // 无 TB 档,GB 封顶(封顶值照读)
        XCTAssertEqual(humanSize(10 * 1024 * 1024 * 1024 * 1024), "10240.0 GB")
    }

    // MARK: clipSubtitle(三 kind + 截断披露)

    func testClipSubtitleKinds() {
        XCTAssertEqual(
            clipSubtitle(entry(id: "x", origin: "d", ms: 0, kind: .text(chars: 42))),
            "文字 · 42 字")
        XCTAssertEqual(
            clipSubtitle(entry(id: "x", origin: "d", ms: 0, kind: .image, totalSize: 40_960)),
            "图片 · 40.0 KB")
        XCTAssertEqual(
            clipSubtitle(
                entry(id: "x", origin: "d", ms: 0, kind: .files(count: 2), totalSize: 4096)),
            "2 个文件 · 4.0 KB")
    }

    func testClipSubtitleTruncationDisclosure() {
        XCTAssertEqual(
            clipSubtitle(entry(
                id: "x", origin: "d", ms: 0, kind: .files(count: 2),
                totalSize: 4096, truncatedTotal: 7)),
            "2 个文件 · 4.0 KB(已收录 2/共 7)",
            "截断条目追加收录披露")
        // 未截断(truncatedTotal 缺席)无披露
        XCTAssertEqual(
            clipSubtitle(entry(id: "x", origin: "d", ms: 0, kind: .files(count: 3), totalSize: 1)),
            "3 个文件 · 1 B")
    }

    // MARK: 历史页投影(T4:ClipHistFilter/filterByKind/groupByDay)

    /// yyyy-MM-dd 期望标签(本地时区补零;与 relTime 末档同拼装)。
    private func dateLabel(_ ms: Int64) -> String {
        let comps = Calendar.current.dateComponents(
            [.year, .month, .day], from: Date(timeIntervalSince1970: Double(ms) / 1000))
        return String(format: "%04ld-%02ld-%02ld", comps.year!, comps.month!, comps.day!)
    }

    /// kind 片 zh 词面逐字钉死(四臂全序)。
    func testHistFilterLabels() {
        XCTAssertEqual(
            ClipHistFilter.allCases.map(\.label),
            ["全部", "文字", "文件", "图片"])
    }

    /// kind 闸四臂:文字=纯文字;文件=文件;图片=位图;all 恒真(daemon
    /// text 臂含位图的宽面在此收窄到 UI 词面)。
    func testHistFilterMatches() {
        let text = entry(id: "t", origin: "d", ms: 1, kind: .text(chars: 1))
        let files = entry(id: "f", origin: "d", ms: 1, kind: .files(count: 2))
        let image = entry(id: "i", origin: "d", ms: 1, kind: .image)
        XCTAssertTrue(ClipHistFilter.all.matches(text))
        XCTAssertTrue(ClipHistFilter.all.matches(files))
        XCTAssertTrue(ClipHistFilter.all.matches(image))
        XCTAssertTrue(ClipHistFilter.text.matches(text))
        XCTAssertFalse(ClipHistFilter.text.matches(files))
        XCTAssertFalse(ClipHistFilter.text.matches(image), "位图不落文字片")
        XCTAssertTrue(ClipHistFilter.files.matches(files))
        XCTAssertFalse(ClipHistFilter.files.matches(text))
        XCTAssertFalse(ClipHistFilter.files.matches(image))
        XCTAssertTrue(ClipHistFilter.image.matches(image))
        XCTAssertFalse(ClipHistFilter.image.matches(text))
        XCTAssertFalse(ClipHistFilter.image.matches(files))
    }

    /// filterByKind:all 恒原列表(顺序保持);余臂精确选。
    func testFilterByKind() {
        let entries = [
            entry(id: "t", origin: "d", ms: 3, kind: .text(chars: 1)),
            entry(id: "f", origin: "d", ms: 2, kind: .files(count: 1)),
            entry(id: "i", origin: "d", ms: 1, kind: .image),
        ]
        XCTAssertEqual(filterByKind(entries, .all).map(\.id), ["t", "f", "i"], "all 不复制不重排")
        XCTAssertEqual(filterByKind(entries, .text).map(\.id), ["t"])
        XCTAssertEqual(filterByKind(entries, .files).map(\.id), ["f"])
        XCTAssertEqual(filterByKind(entries, .image).map(\.id), ["i"])
    }

    /// 按天分组:今天/昨天/更早三组,组序日历日倒序,组内 lastCopiedMs 降序。
    func testGroupByDayThreeBands() {
        let now = noon()
        let olderMs = noon(-3, hour: 9)
        let groups = groupByDay([
            entry(id: "old", origin: "d", ms: olderMs),
            entry(id: "y", origin: "d", ms: noon(-1, hour: 8)),
            entry(id: "t1", origin: "d", ms: noon(hour: 9)),
            entry(id: "t2", origin: "d", ms: noon(hour: 10)),
        ], nowMs: now)
        XCTAssertEqual(groups.map(\.label), ["今天", "昨天", dateLabel(olderMs)])
        XCTAssertEqual(groups[0].entries.map(\.id), ["t2", "t1"], "组内 lastCopiedMs 降序")
        XCTAssertEqual(groups[1].entries.map(\.id), ["y"])
        XCTAssertEqual(groups[2].entries.map(\.id), ["old"])
    }

    /// 组内并列 lastCopiedMs:id 升序(确定性,不随入参顺序漂)。
    func testGroupByDayTieByIdAscending() {
        let forward = groupByDay([
            entry(id: "z", origin: "d", ms: noon(hour: 10)),
            entry(id: "a", origin: "d", ms: noon(hour: 10)),
            entry(id: "m", origin: "d", ms: noon(hour: 10)),
        ], nowMs: noon())
        XCTAssertEqual(forward.count, 1)
        XCTAssertEqual(forward[0].entries.map(\.id), ["a", "m", "z"])
    }

    /// 空入参 → 空组;昨天 band 与 relTime 同一算形(now−24h 日历分量)。
    func testGroupByDayEmptyAndYesterdayBand() {
        XCTAssertTrue(groupByDay([], nowMs: noon()).isEmpty)
        let now = noon()
        // now−24h 的日历分量 = 昨日:恰 24h 前样本归「昨天」组
        let groups = groupByDay(
            [entry(id: "e", origin: "d", ms: now - 86_400_000)], nowMs: now)
        XCTAssertEqual(groups.map(\.label), ["昨天"])
    }
}
