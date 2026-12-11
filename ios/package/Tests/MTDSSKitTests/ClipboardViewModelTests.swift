import XCTest
import MTDSSKit

/// 剪切板视图模型单测(V4-2m iOS T3 当前页 + T4 历史页 + T5 卡片动作;
/// android ClipboardViewModelTest 镜像,伪 daemon 直驱):装载投影
/// (currentCards 管道/devices 快照失败不拖累)、翻面游标(wrap/钳制/≤1
/// 卡不响应)、卡组缩水游标归位、首拉失败错误面(复拉成功收口/复拉失败
/// 保旧)、置顶(成功回顶重拉/失败保序/历史已启动随两页整拉)、请求帧
/// 形状、历史装载投影分组与请求面(limit 50/filter=all verbatim)、惰性
/// 装载闸、kind 片客户端过滤零 RPC、搜索去抖 300ms 落参整拉、续载 offset
/// 位置游标推进/拼接去重/耗尽闸/失败复位装载面、删除成功摘行 total 减/
/// 失败保行/在途单槽闸、文件落收件箱(transfer.start download 帧逐字段
/// + R6f 总量提示/合成面摘除/全合成面零外发/受理失败 false)。
@MainActor
final class ClipboardViewModelTests: XCTestCase {

    // MARK: 脚本助手

    /// 条目 JSON(daemon list 页投影最小字段;text 形)。
    private nonisolated static func entryJSON(
        id: String, origin: String, ms: Int64, last: String? = nil,
    ) -> JSONValue {
        .object([
            "id": .string(id),
            "kind": .string("text"),
            "chars": .int(1),
            "text": .string("样本"),
            "files": .array([]),
            "thumbs_n": .int(0),
            "total_size": .int(0),
            "origin_device": .string(origin),
            "last_device": .string(last ?? origin),
            "last_copied_ms": .int(ms),
        ])
    }

    /// 设备 JSON。
    private nonisolated static func deviceJSON(_ d: DirectoryDevice) -> JSONValue {
        .object([
            "device_id": .string(d.deviceId),
            "name": d.name.map { .string($0) } ?? .null,
            "platform": d.platform.map { .string($0) } ?? .null,
            "online": .bool(d.online),
        ])
    }

    /// 应答帧(id 重写为请求 id)。
    private nonisolated static func reply(_ id: JSONValue, _ result: JSONValue) -> String {
        JSONValue.object(["id": id, "result": result]).canonical
    }

    /// 错误帧。
    private nonisolated static func replyError(_ id: JSONValue, code: Int64, message: String) -> String {
        JSONValue.object([
            "id": id,
            "error": .object(["code": .int(code), "message": .string(message)]),
        ]).canonical
    }

    /// 条目 JSON(daemon list 页投影;kind 三形——text 含 chars、files 造足
    /// 真实成员、image 带缩略张数;末档 yyyy-MM-dd 分组断言用正午锚样本)。
    private nonisolated static func histEntryJSON(
        id: String, ms: Int64, kind: String, chars: Int = 0, files: Int = 0,
        thumbs: Int = 0, totalSize: Int64 = 0,
    ) -> JSONValue {
        var obj: [String: JSONValue] = [
            "id": .string(id),
            "kind": .string(kind),
            "files": .array((0..<files).map { f in
                .object([
                    "name": .string("f\(f)"),
                    "size": .int(0),
                    "path": .null,
                    "is_dir": .bool(false),
                ])
            }),
            "total_size": .int(totalSize),
            "origin_device": .string("dev-a"),
            "last_device": .string("dev-a"),
            "last_copied_ms": .int(ms),
            "thumbs_n": .int(Int64(thumbs)),
        ]
        if kind == "text" {
            obj["chars"] = .int(Int64(chars))
            obj["text"] = .string("样本")
        }
        return .object(obj)
    }

    /// 今日正午(Unix 毫秒;本地时区日历锚——避开午夜边界把样本漂过日历日;
    /// 历史用例样本统一落「3 天前正午」= 任意时刻运行的稳定日历日)。
    private nonisolated static func noon(_ dayOffset: Int = 0, hour: Int = 12) -> Int64 {
        var cal = Calendar.current
        cal.timeZone = .current
        let today = cal.startOfDay(for: Date())
        let target = cal.date(byAdding: .day, value: dayOffset, to: today)!
            .addingTimeInterval(TimeInterval(hour * 3600))
        return Int64(target.timeIntervalSince1970 * 1000)
    }

    /// yyyy-MM-dd 期望标签(本地时区补零)。
    private nonisolated static func dateLabel(_ ms: Int64) -> String {
        let comps = Calendar.current.dateComponents(
            [.year, .month, .day], from: Date(timeIntervalSince1970: Double(ms) / 1000))
        return String(format: "%04ld-%02ld-%02ld", comps.year!, comps.month!, comps.day!)
    }

    /// 轮询至条件成立(VM fire-and-forget 装载面;25ms 步进,缺省 5s 上界)。
    private func awaitUntil(timeout: TimeInterval = 5, _ cond: @escaping () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(timeout)
        while !cond() {
            if Date() > deadline {
                XCTFail("awaitUntil 超时")
                return
            }
            try await Task.sleep(nanoseconds: 25_000_000)
        }
    }

    /// 已收 clipboard.list 帧中 tab=history 的请求 params(tab 过滤)。
    private nonisolated static func histListParams(_ frames: [JSONValue]) -> [JSONValue] {
        frames.compactMap { f in
            guard f["method"] == .string("clipboard.list") else { return nil }
            guard case .object(let p)? = f["params"] else { return nil }
            guard case .string(let t)? = p["tab"], t == "history" else { return nil }
            return .object(p)
        }
    }

    /// 已收 clipboard.list 帧中 tab=history 的 offset 序列(续载游标断言;
    /// JSONValue 整型 = .number 原文面,.int 是静态工厂非 case)。
    private nonisolated static func histOffsets(_ frames: [JSONValue]) -> [Int64] {
        frames.compactMap { f in
            guard f["method"] == .string("clipboard.list") else { return nil }
            guard case .object(let p)? = f["params"] else { return nil }
            guard case .string(let t)? = p["tab"], t == "history" else { return nil }
            guard case .number(let raw)? = p["offset"], let o = Int64(raw) else { return nil }
            return o
        }
    }

    /// 脚本盒(clip.list/devices/make_newest/delete 各自队列;队列耗尽 =
    /// 静默吞,调用挂起由限时闸收口)。list 按 params.tab 分流:current 走
    /// listPages(现有用例面),history 走 histPages(独立游标,各自复读
    /// 末页);devices 队列元素 = 设备表或错误;newest/delete = ok 或错误。
    private final class ScriptBox: @unchecked Sendable {
        private let lock = NSLock()
        var listPages: [([JSONValue], Int64)] = []
        var listErrors: [String] = []
        var histPages: [([JSONValue], Int64)] = []
        var histErrors: [String] = []
        /// 历史请求序注入失败(1 起;首拉 = 1,首次续载 = 2——android
        /// failHistAt 同手法,时序钉面)。
        var histFailAt: Set<Int> = []
        var deviceSets: [[DirectoryDevice]] = []
        var deviceErrors: [String] = []
        var newestOk: [Bool] = []
        var newestErrors: [String] = []
        var deleteOk: [Bool] = []
        /// transfer.start 失败注入(错误帧;空 = 恒 ok 回 job_id)。
        var transferErrors: [String] = []


        /// 逐方法应答(伪 daemon 读线程上执行)。
        func handle(conn: FakeDaemon.ServerSide, frame: JSONValue) {
            lock.lock()
            defer { lock.unlock() }
            guard let id = frame["id"],
                  case .string(let method) = frame["method"] else { return }
            func next<T>(_ queue: [T], _ at: inout Int) -> T? {
                guard at < queue.count else { return nil }
                defer { at += 1 }
                return queue[at]
            }
            switch method {
            case "clipboard.list":
                let isHistory: Bool
                if case .object(let p)? = frame["params"],
                    case .string(let t)? = p["tab"] {
                    isHistory = t == "history"
                } else {
                    isHistory = false
                }
                if isHistory {
                    histReqN += 1
                    if histFailAt.contains(histReqN) {
                        conn.sendLine(Data((replyError(id, code: 1, message: "历史请求失败注入") + "\n").utf8))
                    } else if !histErrors.isEmpty {
                        let msg = histErrors.removeFirst()
                        conn.sendLine(Data((replyError(id, code: 1, message: msg) + "\n").utf8))
                    } else if let (entries, total) = next(histPages, &histAt) ?? histPages.last {
                        conn.sendLine(Data((reply(id, .object([
                            "entries": .array(entries),
                            "total": .int(total),
                        ])) + "\n").utf8))
                    }
                } else if !listErrors.isEmpty {
                    let msg = listErrors.removeFirst()
                    conn.sendLine(Data((replyError(id, code: 1, message: msg) + "\n").utf8))
                } else if let (entries, total) = next(listPages, &listAt) ?? listPages.last {
                    // 队列耗尽 = 复读末页(幂等重拉面,免限时闸拖慢用例)
                    conn.sendLine(Data((reply(id, .object([
                        "entries": .array(entries),
                        "total": .int(total),
                    ])) + "\n").utf8))
                }
            case "devices":
                if !deviceErrors.isEmpty {
                    let msg = deviceErrors.removeFirst()
                    conn.sendLine(Data((replyError(id, code: 1, message: msg) + "\n").utf8))
                } else if let devices = next(deviceSets, &deviceAt) ?? deviceSets.last {
                    conn.sendLine(Data((reply(id, .object([
                        "devices": .array(devices.map(deviceJSON)),
                        "stale": .bool(false),
                    ])) + "\n").utf8))
                }
            case "clipboard.make_newest":
                if let msg = newestErrors.first {
                    newestErrors.removeFirst()
                    conn.sendLine(Data((replyError(id, code: 1, message: msg) + "\n").utf8))
                } else {
                    let ok = newestOk.isEmpty ? false : newestOk.removeFirst()
                    conn.sendLine(Data((reply(id, .object(["ok": .bool(ok)])) + "\n").utf8))
                }
            case "clipboard.delete":
                // 失败 = 错误帧(ok:false 的 result 不构成失败——parseClipOk
                // 只剥壳不断言,android 测试同手法发 error 帧)
                let ok = deleteOk.isEmpty ? false : deleteOk.removeFirst()
                if ok {
                    conn.sendLine(Data((reply(id, .object(["ok": .bool(true)])) + "\n").utf8))
                } else {
                    conn.sendLine(Data((replyError(id, code: 1, message: "删除失败注入") + "\n").utf8))
                }
            case "transfer.start":
                // T5 saveFilesToInbox 臂:受理回 job_id;失败注入 = 错误帧
                if let msg = transferErrors.first {
                    transferErrors.removeFirst()
                    conn.sendLine(Data((replyError(id, code: 1, message: msg) + "\n").utf8))
                } else {
                    conn.sendLine(Data((reply(id, .object(["job_id": .string("t-clip-1")])) + "\n").utf8))
                }
            default:
                break
            }
        }
        private var listAt = 0
        private var deviceAt = 0
        private var histAt = 0
        private var histReqN = 0

        /// 已收请求行(逐帧解析缓存:方法 + params 原值)。
        private var framesStorage: [JSONValue] = []
        var frames: [JSONValue] {
            lock.withLock { framesStorage }
        }
        func record(_ frame: JSONValue) {
            lock.withLock { framesStorage.append(frame) }
        }
    }

    private func makeVM(_ box: ScriptBox) -> ClipboardViewModel {
        let fake = FakeDaemon()
        fake.onLine = { conn, line in
            guard let frame = try? JSONParser.parse(String(decoding: line, as: UTF8.self)) else {
                return
            }
            box.record(frame)
            box.handle(conn: conn, frame: frame)
        }
        let client = IpcClient(endpoint: fake)
        return ClipboardViewModel(repo: MtdssRepository(client: client))
    }

    /// 实时刷新形态 VM(事件流注入 + 短去抖窗;android liveDebounceMs = 20
    /// 同裁)。返回伪 daemon 句柄供事件帧直推(events = client.events 单消费
    /// 直驱——app 面 = hub.subscribe 分接,测试面无 hub 同语义)。
    private func makeLiveVM(_ box: ScriptBox, debounceNs: UInt64 = 20_000_000)
        -> (vm: ClipboardViewModel, fake: FakeDaemon) {
        let fake = FakeDaemon()
        fake.onLine = { conn, line in
            guard let frame = try? JSONParser.parse(String(decoding: line, as: UTF8.self)) else {
                return
            }
            box.record(frame)
            box.handle(conn: conn, frame: frame)
        }
        let client = IpcClient(endpoint: fake)
        let vm = ClipboardViewModel(
            repo: MtdssRepository(client: client), events: client.events,
            liveDebounceNs: debounceNs)
        return (vm, fake)
    }

    /// 直推 event.clipboard_changed 通知帧(daemon 通知帧形状:无 id,方法
    /// + params;ids 载荷本 VM 不消费,恒整拉)。
    private nonisolated static func pushClipChanged(_ fake: FakeDaemon, ids: [String]) {
        let frame = JSONValue.object([
            "jsonrpc": .string("2.0"),
            "method": .string("event.clipboard_changed"),
            "params": .object(["ids": .array(ids.map { .string($0) })]),
        ])
        fake.connections.first?.sendLine(frame.canonical + "\n")
    }

    /// 已收 clipboard.list 帧中 tab=current 的请求计数(实时刷新刷数断言)。
    private nonisolated static func currentCount(_ frames: [JSONValue]) -> Int {
        frames.filter {
            $0["method"] == .string("clipboard.list")
                && $0["params"].flatMap { p -> Bool in
                    guard case .object(let o) = p,
                        case .string(let t)? = o["tab"] else { return false }
                    return t == "current"
                } ?? false
        }.count
    }

    /// 标准卡组脚本:三设备各一条(dev-a 100 / dev-b 300 / dev-c 200)+
    /// devices 快照(两台)。list 第二页 = 缩水两卡(dev-b/dev-c)。
    private func seedStandard(_ box: ScriptBox) {
        box.listPages = [(
            [
                Self.entryJSON(id: "a", origin: "dev-a", ms: 100),
                Self.entryJSON(id: "b", origin: "dev-b", ms: 300),
                Self.entryJSON(id: "c", origin: "dev-c", ms: 200),
            ],
            3,
        )]
        box.deviceSets = [[
            DirectoryDevice(deviceId: "dev-a", name: "甲机", platform: "windows", online: true),
            DirectoryDevice(deviceId: "dev-b", name: "乙机", platform: "linux", online: false),
        ]]
    }

    // MARK: 装载投影

    /// 首拉:卡组 = currentCards 投影(降序最新在前),devices 快照落位。
    func testReloadProjectsCardsAndDevices() async {
        let box = ScriptBox()
        seedStandard(box)
        let vm = makeVM(box)
        await vm.reload()

        XCTAssertFalse(vm.loadFailed)
        XCTAssertFalse(vm.loading)
        XCTAssertEqual(vm.cards.map(\.id), ["b", "c", "a"], "卡组 = currentCards 投影(降序)")
        XCTAssertEqual(vm.devices.map(\.deviceId), ["dev-a", "dev-b"], "设备快照落位(点名/点色源)")
        XCTAssertEqual(vm.flip, 0)
    }

    /// devices 失败不拖累卡组(卡面回退裸 id/中性点色,VM 保空快照)。
    func testDevicesFailureDoesNotBlockCards() async {
        let box = ScriptBox()
        seedStandard(box)
        box.deviceErrors = ["设备目录失败"]
        let vm = makeVM(box)
        await vm.reload()

        XCTAssertEqual(vm.cards.map(\.id), ["b", "c", "a"], "卡组照常落位")
        XCTAssertTrue(vm.devices.isEmpty, "快照失败静默,不覆盖既有命名")
        XCTAssertFalse(vm.loadFailed)
    }

    /// 首拉失败落错误面;重试成功收口;已装载后的复拉失败静默保旧。
    func testLoadFailureFacesAndStaleKeep() async {
        let box = ScriptBox()
        box.listErrors = ["第一次失败"]
        let vm = makeVM(box)
        await vm.reload()
        XCTAssertTrue(vm.loadFailed, "首拉失败落错误面(带重试)")
        XCTAssertTrue(vm.cards.isEmpty)

        seedStandard(box)
        await vm.reload()
        XCTAssertFalse(vm.loadFailed, "重试成功收口")
        XCTAssertEqual(vm.cards.map(\.id), ["b", "c", "a"])

        box.listErrors = ["第二次失败"]
        await vm.reload()
        XCTAssertFalse(vm.loadFailed, "复拉失败静默保旧(loadedRef 同构)")
        XCTAssertEqual(vm.cards.map(\.id), ["b", "c", "a"], "旧卡组不动")
        XCTAssertFalse(vm.loading)
    }

    /// 卡组缩水:翻面游标 coerce 回现存末张;空组回顶。
    func testReloadShrunkDeckCoercesFlip() async {
        let box = ScriptBox()
        seedStandard(box)
        let vm = makeVM(box)
        await vm.reload()
        vm.flipTo(2)
        XCTAssertEqual(vm.flip, 2)

        box.listPages = [(
            [
                Self.entryJSON(id: "b", origin: "dev-b", ms: 300),
                Self.entryJSON(id: "c", origin: "dev-c", ms: 200),
            ],
            2,
        )]
        await vm.reload()
        XCTAssertEqual(vm.flip, 1, "三卡翻到末张后缩水成两卡:钳回现存末张")

        box.listPages = [([], 0)]
        await vm.reload()
        XCTAssertEqual(vm.flip, 0, "空组回顶")
    }

    // MARK: 翻面游标(本地,零 RPC)

    func testFlipByWrapsBothDirections() async {
        let box = ScriptBox()
        seedStandard(box)
        let vm = makeVM(box)
        await vm.reload()

        vm.flipBy(1) // 上滑下一张:0 → 1
        XCTAssertEqual(vm.flip, 1)
        vm.flipBy(1) // 1 → 2
        vm.flipBy(1) // 2 → wrap 0
        XCTAssertEqual(vm.flip, 0, "上滑循环 wrap 首尾相接")

        vm.flipBy(-1) // 下滑上一张:0 → wrap 2
        XCTAssertEqual(vm.flip, 2, "下滑反向 wrap")
    }

    func testFlipIgnoredOnSingleCardDeck() async {
        let box = ScriptBox()
        box.listPages = [([Self.entryJSON(id: "a", origin: "dev-a", ms: 1)], 1)]
        let vm = makeVM(box)
        await vm.reload()
        XCTAssertEqual(vm.cards.count, 1)
        vm.flipBy(1)
        vm.flipBy(-1)
        XCTAssertEqual(vm.flip, 0, "≤1 张卡不响应")
        vm.flipTo(5)
        XCTAssertEqual(vm.flip, 0, "单卡钳制")
    }

    func testFlipToClamps() async {
        let box = ScriptBox()
        seedStandard(box)
        let vm = makeVM(box)
        await vm.reload()
        vm.flipTo(99)
        XCTAssertEqual(vm.flip, 2, "越界钳制回末张")
        vm.flipTo(-3)
        XCTAssertEqual(vm.flip, 0, "负值钳制回顶")
        vm.flipTo(1)
        XCTAssertEqual(vm.flip, 1)
    }

    // MARK: 置顶(R4s:只翻 last_copied_ms 纯换序)

    func testMakeNewestSuccessFlipsToTopAndReloads() async {
        let box = ScriptBox()
        seedStandard(box)
        box.newestOk = [true]
        let vm = makeVM(box)
        await vm.reload()
        vm.flipTo(2)

        let ok = await vm.makeNewest("a")
        XCTAssertTrue(ok)
        XCTAssertEqual(vm.flip, 0, "置顶成功回顶")
        // 重拉后 a 的脚本页仍 ms=100(脚本不翻 ms),卡组次序不变——VM 侧
        // 钉的是「回顶 + 整单重拉」编排;投影换序语义由 ClipProjectTests 钉
        XCTAssertEqual(vm.cards.map(\.id), ["b", "c", "a"])
        let listCalls = box.frames.filter {
            ($0["method"] == .string("clipboard.list"))
        }.count
        XCTAssertEqual(listCalls, 2, "置顶成功整单重拉")
        let newestCalls = box.frames.filter {
            ($0["method"] == .string("clipboard.make_newest"))
        }.count
        XCTAssertEqual(newestCalls, 1)
    }

    func testMakeNewestFailureKeepsOrder() async {
        let box = ScriptBox()
        seedStandard(box)
        box.newestErrors = ["置顶失败"] // daemon 业务错帧 → RpcError → false
        let vm = makeVM(box)
        await vm.reload()
        vm.flipTo(1)

        let ok = await vm.makeNewest("a")
        XCTAssertFalse(ok, "失败保序不动")
        XCTAssertEqual(vm.flip, 1, "游标不回顶")
        let listCalls = box.frames.filter {
            ($0["method"] == .string("clipboard.list"))
        }.count
        XCTAssertEqual(listCalls, 1, "失败不重拉")
    }

    // MARK: 卡片动作(T5:文件落收件箱 IPC 臂)

    /// 文件条目(混合成员:一真实路径 + 一合成面 path null——R4n「不可得」
    /// 摘除口径的断言面)。
    private nonisolated static func filesEntry(totalSize: Int64) -> ClipEntry {
        ClipEntry(
            id: "f-entry", kind: .files(count: 2), text: nil, textTruncated: false,
            files: [
                ClipFile(name: "契约文档.pdf", size: 1_200, path: "/远端/契约文档.pdf", isDir: false),
                ClipFile(name: "合成面.bin", size: 34, path: nil, isDir: false),
            ],
            totalSize: totalSize, truncatedTotal: nil,
            originDevice: "dev-a", lastDevice: "dev-a", lastCopiedMs: 100, thumbsN: 0)
    }

    /// 已收 transfer.start 帧 params(帧过滤;无帧 = 空 dict)。
    private nonisolated static func transferStartParams(_ frames: [JSONValue])
        -> [String: JSONValue] {
        for f in frames {
            guard f["method"] == .string("transfer.start"),
                case .object(let p)? = f["params"] else { continue }
            return p
        }
        return [:]
    }

    /// 文件「保存」发起:transfer.start download(受理即回,进度归传输
    /// 列表——spec §2.1)帧逐字段 + R6f 总量提示。
    func testSaveFilesToInboxStartsDownloadWithHint() async throws {
        let box = ScriptBox()
        seedStandard(box)
        let vm = makeVM(box)
        await vm.reload()

        let ok = await vm.saveFilesToInbox(Self.filesEntry(totalSize: 1_234))
        XCTAssertTrue(ok, "受理成功即回")
        let calls = box.frames.filter { $0["method"] == .string("transfer.start") }
        XCTAssertEqual(calls.count, 1, "单发不重试")
        let params = Self.transferStartParams(box.frames)
        XCTAssertEqual(params["kind"], .string("download"), "download 形态")
        XCTAssertEqual(params["device"], .string("dev-a"), "device = origin_device(路径坐标系)")
        XCTAssertEqual(params["dir"], .string("inbox"), "dir = 收件箱哨兵(移动端家族放行)")
        XCTAssertEqual(params["cut"], .bool(false), "cut 恒 false")
        XCTAssertEqual(params["skip"], .array([]), "skip 双空(键恒在)")
        XCTAssertEqual(params["overwrite"], .array([]), "overwrite 双空(键恒在)")
        let paths = try XCTUnwrap(params["paths"], "paths 键缺失")
            .asArray().map { try $0.asString() }
        XCTAssertEqual(paths, ["/远端/契约文档.pdf"], "真实路径成员,合成面 path null 摘除")
        XCTAssertEqual(params["bytes_total_hint"], .int(1_234), "R6f 总量提示(条目已知精确总量)")
    }

    /// 总量未知(total_size 0)→ bytes_total_hint 不携键(daemon 缺省面,
    /// golden 无提示键形态同形)。
    func testSaveFilesToInboxOmitsHintWhenSizeUnknown() async throws {
        let box = ScriptBox()
        seedStandard(box)
        let vm = makeVM(box)
        await vm.reload()

        let ok = await vm.saveFilesToInbox(Self.filesEntry(totalSize: 0))
        XCTAssertTrue(ok)
        let params = Self.transferStartParams(box.frames)
        XCTAssertNil(params["bytes_total_hint"], "总量未知不携提示键")
    }

    /// 全合成面成员(path 全 null,远端 meta 合成形态)→ 无从拉取按失败
    /// 收口,零 transfer.start 帧(android saveFilesToInbox 同裁)。
    func testSaveFilesToInboxAllSyntheticFailsWithoutRpc() async {
        let box = ScriptBox()
        seedStandard(box)
        let vm = makeVM(box)
        await vm.reload()

        let entry = ClipEntry(
            id: "f-synth", kind: .files(count: 1), text: nil, textTruncated: false,
            files: [ClipFile(name: "合成面.bin", size: 34, path: nil, isDir: false)],
            totalSize: 34, truncatedTotal: nil,
            originDevice: "dev-a", lastDevice: "dev-a", lastCopiedMs: 100, thumbsN: 0)
        let ok = await vm.saveFilesToInbox(entry)
        XCTAssertFalse(ok, "全合成面 = 无从拉取按失败收口")
        let calls = box.frames.filter { $0["method"] == .string("transfer.start") }
        XCTAssertEqual(calls.count, 0, "零外发")
    }

    /// 受理失败(daemon 错误帧)→ false(调用方 toast「下载发起失败」)。
    func testSaveFilesToInboxFailureReturnsFalse() async {
        let box = ScriptBox()
        seedStandard(box)
        box.transferErrors = ["下载受理失败"]
        let vm = makeVM(box)
        await vm.reload()

        let ok = await vm.saveFilesToInbox(Self.filesEntry(totalSize: 1_234))
        XCTAssertFalse(ok, "错误帧 → RpcError → false")
    }

    // MARK: 请求帧形状(clipboard.list 首页帧)

    func testReloadRequestFrameShape() async {
        let box = ScriptBox()
        seedStandard(box)
        let vm = makeVM(box)
        await vm.reload()

        let listFrames = box.frames.filter { $0["method"] == .string("clipboard.list") }
        XCTAssertEqual(listFrames.count, 1)
        guard case .object(let params)? = listFrames.first?["params"] else {
            return XCTFail("list params 缺失")
        }
        XCTAssertEqual(params["tab"], .string("current"), "tab=current 字面")
        XCTAssertEqual(params["filter"], .string("all"), "filter 不过(current 投影不作用)")
        XCTAssertEqual(params["q"], .string(""), "q 空 = 不过滤")
        XCTAssertEqual(params["offset"], .int(0), "首页偏移")
        XCTAssertEqual(params["limit"], .int(60), "页长 60(daemon 缺省)")
    }

    // MARK: 历史页(T4;样本统一「3 天前正午」锚 = 任意时刻运行的稳定日历日)

    /// 历史标准脚本:三 kind 条目(text/files/image)同日,单组;各用例
    /// 按需覆写续载页队列。返回正午锚样本(断言同源同值,免午夜跨零漂移)。
    @discardableResult
    private func seedHist(_ box: ScriptBox, pages: [([JSONValue], Int64)]? = nil) -> Int64 {
        let ms = Self.noon(-3, hour: 12)
        let base: [JSONValue] = [
            Self.histEntryJSON(id: "h-t1", ms: ms - 3_600_000, kind: "text", chars: 5),
            Self.histEntryJSON(id: "h-f1", ms: ms - 3_600_000 * 2, kind: "files", files: 2),
            Self.histEntryJSON(id: "h-i1", ms: ms - 3_600_000 * 3, kind: "image", thumbs: 1),
        ]
        box.histPages = pages ?? [(base, 3)]
        return ms
    }

    /// 历史首拉:惰性装载闸(ensure 二连发只首拉一次)、投影分组(单组降序)、
    /// 请求面(filter=all verbatim、q 空、offset 0、limit 50)。
    func testHistLoadProjectsGroupsAndRequestShape() async throws {
        let box = ScriptBox()
        let anchorMs = seedHist(box)
        let vm = makeVM(box)
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 3 }
        XCTAssertFalse(vm.histLoadFailed)
        XCTAssertFalse(vm.histLoading)
        XCTAssertEqual(vm.histTotal, 3)
        // 三条同天(定点正午)→ 单组,组内 lastCopiedMs 降序
        XCTAssertEqual(vm.histGroups.count, 1)
        XCTAssertEqual(vm.histGroups[0].label, Self.dateLabel(anchorMs))
        XCTAssertEqual(vm.histGroups[0].entries.map(\.id), ["h-t1", "h-f1", "h-i1"])
        // 请求面:filter=all(daemon 收的字面 verbatim)、q 空、offset 0、limit 50
        let histFrames = Self.histListParams(box.frames)
        XCTAssertEqual(histFrames.count, 1)
        guard case .object(let params)? = histFrames.first else {
            return XCTFail("hist params 缺失")
        }
        XCTAssertEqual(params["tab"], .string("history"))
        XCTAssertEqual(params["filter"], .string("all"), "kind 片客户端过滤,服务端恒 all")
        XCTAssertEqual(params["q"], .string(""))
        XCTAssertEqual(params["offset"], .int(0))
        XCTAssertEqual(params["limit"], .int(50), "历史页长 50(控制器裁定)")
        // 惰性装载闸:ensure 二连发只首拉一次(重试走 histReload)
        await vm.histEnsureLoaded()
        XCTAssertEqual(Self.histListParams(box.frames).count, 1, "惰性装载闸:只首拉一次")
    }

    /// 历史过滤四臂:客户端即时重投影,零 RPC(历史 list 请求恒 1 次)。
    func testHistFilterFourArmsNoRpc() async throws {
        let box = ScriptBox()
        seedHist(box)
        let vm = makeVM(box)
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 3 }
        func visibleIds() -> [String] {
            vm.histGroups.flatMap { $0.entries.map(\.id) }
        }

        vm.histSetFilter(.text)
        XCTAssertEqual(visibleIds(), ["h-t1"])
        vm.histSetFilter(.files)
        XCTAssertEqual(visibleIds(), ["h-f1"])
        vm.histSetFilter(.image)
        XCTAssertEqual(visibleIds(), ["h-i1"])
        vm.histSetFilter(.all)
        XCTAssertEqual(visibleIds(), ["h-t1", "h-f1", "h-i1"])
        // 客户端即时不发请求:历史 list 请求恒 1 次
        XCTAssertEqual(Self.histListParams(box.frames).count, 1, "切片零 RPC")
    }

    /// 历史搜索去抖:输入即时上面(输入面不动);尾沿 300ms 静默后落
    /// effective q → 整单重拉(q 随请求)。
    func testHistSearchDebounce300ms() async throws {
        let box = ScriptBox()
        seedHist(box, pages: [
            (
                [
                    Self.histEntryJSON(id: "h-t1", ms: Self.noon(-3), kind: "text", chars: 5),
                    Self.histEntryJSON(id: "h-f1", ms: Self.noon(-3, hour: 9), kind: "files", files: 2),
                    Self.histEntryJSON(id: "h-i1", ms: Self.noon(-3, hour: 8), kind: "image", thumbs: 1),
                ],
                3,
            ),
            ([Self.histEntryJSON(id: "h-t1", ms: Self.noon(-3), kind: "text", chars: 5)], 1),
        ])
        let vm = makeVM(box)
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 3 }
        // 输入立即上面(去抖不动输入面)
        vm.histSetQInput("样")
        XCTAssertEqual(vm.histQInput, "样")
        XCTAssertEqual(vm.histQ, "")
        // 尾沿 300ms 静默后落 effective q → 整单重拉
        try await awaitUntil { vm.histQ == "样" }
        try await awaitUntil { vm.histEntries.count == 1 }
        XCTAssertEqual(vm.histTotal, 1)
        // q 随请求下发(首拉 q 空,去抖后 q=样)
        let qSeen = Self.histListParams(box.frames).compactMap { p -> String? in
            guard case .object(let o) = p, case .string(let q)? = o["q"] else { return nil }
            return q
        }
        XCTAssertEqual(qSeen, ["", "样"])
    }

    /// 历史续载:offset = 位置游标(原始页长推进 = 2,非去重后条数 3);
    /// 拼接去重(窗内重影吞掉,新条接尾);游标越过 total 闸住不发。
    func testHistLoadMorePositionCursorAndDedup() async throws {
        let box = ScriptBox()
        let ms = Self.noon(-3)
        seedHist(box, pages: [
            (
                [
                    Self.histEntryJSON(id: "h-t1", ms: ms, kind: "text", chars: 5),
                    Self.histEntryJSON(id: "h-f1", ms: ms - 1, kind: "files", files: 2),
                ],
                4,
            ),
            (
                [
                    Self.histEntryJSON(id: "h-i1", ms: ms - 2, kind: "image", thumbs: 1),
                    Self.histEntryJSON(id: "h-t1", ms: ms, kind: "text", chars: 5), // 重影
                ],
                4,
            ),
        ])
        let vm = makeVM(box)
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 2 }
        XCTAssertEqual(vm.histEntries.map(\.id), ["h-t1", "h-f1"])
        await vm.histLoadMore()
        try await awaitUntil { vm.histEntries.count == 3 }
        // 拼接去重:窗内重影 h-t1 吞掉,新条 h-i1 接尾;total = 过滤后计数
        XCTAssertEqual(vm.histEntries.map(\.id), ["h-t1", "h-f1", "h-i1"])
        XCTAssertEqual(vm.histTotal, 4)
        XCTAssertFalse(vm.histEndReached)
        // offset = 位置游标(原始页长推进 = 2,非去重后 3;PC R1-3)
        XCTAssertEqual(Self.histOffsets(box.frames), [0, 2])
        // 游标已越过列表尾(4 ≥ total 4):闸住不发
        await vm.histLoadMore()
        XCTAssertEqual(Self.histOffsets(box.frames), [0, 2])
        XCTAssertEqual(vm.histEntries.count, 3)
    }

    /// 续载窗全重影(fresh=0)且游标越过 total → 落耗尽闸;再滚闸住防死循环。
    func testHistLoadMoreDuplicatedWindowEndReached() async throws {
        let box = ScriptBox()
        let ms = Self.noon(-3)
        seedHist(box, pages: [
            (
                [
                    Self.histEntryJSON(id: "h-t1", ms: ms, kind: "text", chars: 5),
                    Self.histEntryJSON(id: "h-f1", ms: ms - 1, kind: "files", files: 2),
                ],
                4,
            ),
            (
                [ // 第二页整窗重影(头部插入移位所致)
                    Self.histEntryJSON(id: "h-t1", ms: ms, kind: "text", chars: 5),
                    Self.histEntryJSON(id: "h-f1", ms: ms - 1, kind: "files", files: 2),
                ],
                4,
            ),
        ])
        let vm = makeVM(box)
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 2 }
        await vm.histLoadMore()
        try await awaitUntil { vm.histEndReached }
        XCTAssertEqual(vm.histEntries.count, 2)
        XCTAssertEqual(Self.histOffsets(box.frames), [0, 2])
        // 耗尽后再滚:闸住不发(offset 序列不再增长,防死循环)
        await vm.histLoadMore()
        XCTAssertEqual(Self.histOffsets(box.frames), [0, 2])
    }

    /// 续载失败:静默保旧(不落错误面),但装载面复位(否则 histLoading 恒
    /// 真把续载/自动续载双闸永久堵死,「再滚到底可重试」落空);复位后同
    /// 游标重发,页面拼上。
    func testHistLoadMoreFailureResetsLoadingGate() async throws {
        let box = ScriptBox()
        let ms = Self.noon(-3)
        seedHist(box, pages: [
            (
                [
                    Self.histEntryJSON(id: "h-t1", ms: ms, kind: "text", chars: 5),
                    Self.histEntryJSON(id: "h-f1", ms: ms - 1, kind: "files", files: 2),
                ],
                4,
            ),
            ([Self.histEntryJSON(id: "h-i1", ms: ms - 2, kind: "image", thumbs: 1)], 4),
        ])
        box.histFailAt = [2] // 第一次续载(历史请求序 2)失败注入
        let vm = makeVM(box)
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 2 }

        await vm.histLoadMore()
        try await awaitUntil { !vm.histLoading }
        XCTAssertEqual(vm.histEntries.count, 2, "静默保旧(已载面不动)")
        XCTAssertFalse(vm.histLoadFailed)
        XCTAssertFalse(vm.histEndReached)

        // 复位后重试:同游标(2)重发,页面拼上
        await vm.histLoadMore()
        try await awaitUntil { vm.histEntries.count == 3 }
        XCTAssertEqual(vm.histEntries.map(\.id), ["h-t1", "h-f1", "h-i1"])
        XCTAssertEqual(vm.histTotal, 4)
        XCTAssertEqual(Self.histOffsets(box.frames), [0, 2, 2])
    }

    /// 历史删除:成功 = 本地摘行 + total-1(零整拉);失败 = 保行(attempted
    /// true,回执错误走 toast 面);在途单槽被闸 = 未尝试 (false, false)。
    func testHistDeleteRemoveKeepAndSingleSlot() async throws {
        let box = ScriptBox()
        seedHist(box)
        box.deleteOk = [true, false]
        let vm = makeVM(box)
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 3 }

        // 成功:摘行 + total 减(零整拉,滚动位不跳)
        let first = await vm.deleteHist("h-f1")
        XCTAssertTrue(first.ok)
        XCTAssertTrue(first.attempted)
        XCTAssertEqual(vm.histEntries.map(\.id), ["h-t1", "h-i1"])
        XCTAssertEqual(vm.histTotal, 2)
        let listBefore = Self.histListParams(box.frames).count

        // 失败:保行不摘(PC 同;回执错误走 toast 面)
        let second = await vm.deleteHist("h-t1")
        XCTAssertFalse(second.ok)
        XCTAssertTrue(second.attempted)
        XCTAssertEqual(vm.histEntries.map(\.id), ["h-t1", "h-i1"], "失败保行")
        XCTAssertEqual(vm.histTotal, 2)

        // 在途单槽:并发两路恰一路真发 RPC(第二路被闸 = 未尝试 (false,false),
        // UI 免「删除失败」误导 toast;MainActor 串行化裁决确定)
        box.deleteOk = [true]
        async let a = vm.deleteHist("h-i1")
        async let b = vm.deleteHist("h-t1")
        let (ra, rb) = await (a, b)
        XCTAssertEqual([ra.attempted, rb.attempted].filter { $0 }.count, 1, "单槽:恰一路真发")
        XCTAssertEqual(
            [ra.ok, rb.ok].filter { $0 }.count, 1, "被闸路未尝试,成功路摘行")
        XCTAssertEqual(
            Self.histListParams(box.frames).count, listBefore, "删除零整拉(无新 list)")
        XCTAssertEqual(vm.histEntries.count, 1)
    }

    /// 置顶与历史页编排:历史未启动不打扰惰性装载闸(零 history 请求);
    /// 历史已启动随置顶两页整拉(行序已变)。
    func testMakeNewestReloadsStartedHistoryOnly() async throws {
        let box = ScriptBox()
        seedStandard(box)
        seedHist(box)
        let vm = makeVM(box)
        await vm.reload()
        func currentCount() -> Int {
            box.frames.filter {
                $0["method"] == .string("clipboard.list")
                    && $0["params"].flatMap { p -> Bool in
                        guard case .object(let o) = p,
                            case .string(let t)? = o["tab"] else { return false }
                        return t == "current"
                    } ?? false
            }.count
        }
        // 历史未启动:置顶只重拉当前页
        box.newestOk = [true]
        let ok = await vm.makeNewest("a")
        XCTAssertTrue(ok)
        XCTAssertEqual(Self.histListParams(box.frames).count, 0, "历史未启动:零 history 请求")
        // 启动历史后:置顶两页整拉
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 3 }
        let currentBefore = currentCount()
        box.newestOk = [true]
        let ok2 = await vm.makeNewest("a")
        XCTAssertTrue(ok2)
        XCTAssertEqual(currentCount(), currentBefore + 1, "当前页整单重拉")
        XCTAssertEqual(Self.histListParams(box.frames).count, 2, "历史已启动随置顶整拉")
    }

    // MARK: 实时刷新(R1 #2 现场修;clipboard_changed → 去抖 → 两页整拉)

    /// 单事件去抖后当前页整单重拉(远端新设备卡落到顶,``cards`` 可观察
    /// 翻新——R1 #2「当前页不实时更新」钉面);历史未启动事件不打扰惰性
    /// 装载闸;突发三连尾沿合并只补一刷(android 同名用例镜像)。
    func testLiveRefreshUpdatesCardsHistUnstartedMergesBursts() async throws {
        let box = ScriptBox()
        seedStandard(box) // a(100)/b(300)/c(200) → 卡组 [b, c, a]
        let (vm, fake) = makeLiveVM(box)
        await vm.reload()
        XCTAssertEqual(vm.cards.map(\.id), ["b", "c", "a"])
        XCTAssertEqual(Self.currentCount(box.frames), 1, "初拉 = 1(current)")

        // 单事件:去抖短窗后整单重拉 → dev-d 新卡(ms 900 最新)落顶
        box.listPages = [(
            [
                Self.entryJSON(id: "d", origin: "dev-d", ms: 900),
                Self.entryJSON(id: "b", origin: "dev-b", ms: 300),
                Self.entryJSON(id: "c", origin: "dev-c", ms: 200),
                Self.entryJSON(id: "a", origin: "dev-a", ms: 100),
            ],
            4,
        )]
        Self.pushClipChanged(fake, ids: ["d"])
        try await awaitUntil { vm.cards.map(\.id) == ["d", "b", "c", "a"] }
        XCTAssertEqual(Self.currentCount(box.frames), 2, "单事件去抖后恰好一刷")
        XCTAssertEqual(
            Self.histListParams(box.frames).count, 0, "历史未启动:事件不打扰惰性装载闸")

        // 突发三连:尾沿合并 → 只补一刷(current 3 后不涨)
        Self.pushClipChanged(fake, ids: ["x-0"])
        Self.pushClipChanged(fake, ids: ["x-1"])
        Self.pushClipChanged(fake, ids: ["x-2"])
        try await awaitUntil { Self.currentCount(box.frames) == 3 }
        try await Task.sleep(nanoseconds: 150_000_000) // > 7×短窗:未合并则余事件早已各补一刷
        XCTAssertEqual(Self.currentCount(box.frames), 3, "突发合并:去抖 latest-wins 只补一刷")
    }

    /// 历史已启动随事件两页整拉(历史整拉 offset 0,行序随 daemon 降序
    /// 重立;android 同名用例镜像)。
    func testLiveRefreshStartedHistFollowsBothPages() async throws {
        let box = ScriptBox()
        seedStandard(box) // current 队列照答(事件路径当前页恒重拉)
        seedHist(box, pages: [
            (
                [
                    Self.histEntryJSON(id: "h-t1", ms: Self.noon(-3), kind: "text", chars: 5),
                    Self.histEntryJSON(id: "h-f1", ms: Self.noon(-3, hour: 9), kind: "files", files: 2),
                    Self.histEntryJSON(id: "h-i1", ms: Self.noon(-3, hour: 8), kind: "image", thumbs: 1),
                ],
                3,
            ),
            (
                [
                    Self.histEntryJSON(id: "h-t1", ms: Self.noon(-3), kind: "text", chars: 5),
                    Self.histEntryJSON(id: "h-f1", ms: Self.noon(-3, hour: 9), kind: "files", files: 2),
                ],
                2,
            ),
        ])
        let (vm, fake) = makeLiveVM(box)
        await vm.histEnsureLoaded()
        try await awaitUntil { vm.histEntries.count == 3 }

        Self.pushClipChanged(fake, ids: ["h-f1"])
        try await awaitUntil { vm.histEntries.count == 2 }
        XCTAssertEqual(vm.histEntries.map(\.id), ["h-t1", "h-f1"], "历史随事件整拉重立")
        XCTAssertEqual(
            Self.histOffsets(box.frames), [0, 0], "历史整拉 offset 0(非续载游标推进)")
        XCTAssertEqual(Self.currentCount(box.frames), 1, "当前页随事件整拉(未被打开,初拉即事件刷)")
    }
}
