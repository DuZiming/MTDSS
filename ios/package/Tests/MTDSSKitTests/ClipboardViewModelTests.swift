import XCTest
import MTDSSKit

/// 剪切板视图模型单测(V4-2m iOS T3 当前页面;android ClipboardViewModelTest
/// 当前面镜像,伪 daemon 直驱):装载投影(currentCards 管道/devices 快照
/// 失败不拖累)、翻面游标(wrap/钳制/≤1 卡不响应)、卡组缩水游标归位、
/// 首拉失败错误面(复拉成功收口/复拉失败保旧)、置顶(成功回顶重拉/失败
/// 保序)、请求帧形状(clipboard.list tab=current 首页帧)。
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

    /// 三方法脚本盒(clip.list/devices/make_newest 各自队列;队列耗尽 =
    /// 静默吞,调用挂起由限时闸收口)。list 队列元素 = entries+total 或
    /// 错误;devices 队列元素 = 设备表或错误;newest = ok 或错误。
    private final class ScriptBox: @unchecked Sendable {
        private let lock = NSLock()
        var listPages: [([JSONValue], Int64)] = []
        var listErrors: [String] = []
        var deviceSets: [[DirectoryDevice]] = []
        var deviceErrors: [String] = []
        var newestOk: [Bool] = []
        var newestErrors: [String] = []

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
                if !listErrors.isEmpty {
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
            default:
                break
            }
        }
        private var listAt = 0
        private var deviceAt = 0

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
}
