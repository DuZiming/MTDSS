import XCTest
import MTDSSKit

/// 前台捕获门矩阵(V4-2m iOS Task 6;android ForegroundCaptureTest 同构):
/// ``CaptureGate`` 纯决策面 —— 新文本透传、同 id 幂等跳过(上轮已捕获同
/// 文不再发)、echo 表命中跳过(同步写回刚写入的条目不得自捕回环)、空/
/// 空白与超帽(UTF-8 字节 > 1 MiB,镜像 daemon TEXT_CAPTURE_CAP,恰帽必
/// 收)静默跳过;echo 表环形 ≤32 条(最老先退役)。textEntryId 域锚
/// (sha256 UTF-8 hex,golden 向量)已在 ClipboardModelsTests 钉死,此处
/// 不重钉。ForegroundCapture 平台面(UIPasteboard/UIApplication)不属
/// macOS 宿主可测面,决策已被门钉死(android ForegroundCapture 类同口径)。
final class ForegroundCaptureTests: XCTestCase {

    private let idOf: (String) -> String = textEntryId
    private let cap = clipTextCaptureCap

    override func setUp() {
        super.setUp()
        CaptureGate.clearEchoes() // 静态表隔离(用例间互不串)
    }

    /// 新文本透传(不同文、异 lastId)。
    func testNewTextPassesThrough() {
        XCTAssertEqual(
            CaptureGate.shouldCapture(current: "hello", lastId: nil, echoIds: [], idOf: idOf, cap: cap),
            "hello")
        let other = "另一个剪贴板文本"
        XCTAssertEqual(
            CaptureGate.shouldCapture(current: other, lastId: idOf("别的文本"), echoIds: [], idOf: idOf, cap: cap),
            other)
    }

    /// 同 id 幂等跳过——上轮已捕获的同文不再发。
    func testSameIdSkippedAsLocalIdempotentGate() {
        let text = "hello"
        XCTAssertNil(
            CaptureGate.shouldCapture(current: text, lastId: idOf(text), echoIds: [], idOf: idOf, cap: cap))
    }

    /// echo 命中跳过——同步写回刚写入的条目不得自捕(spec §3);表里
    /// 其他 id 不误杀。
    func testEchoHitSkipsAndOtherIdsDoNotMisfire() {
        let text = "同步写回的文字"
        let id = idOf(text)
        XCTAssertNil(
            CaptureGate.shouldCapture(current: text, lastId: nil, echoIds: [id], idOf: idOf, cap: cap))
        XCTAssertEqual(
            CaptureGate.shouldCapture(current: text, lastId: nil, echoIds: ["not-this-id"], idOf: idOf, cap: cap),
            text)
    }

    /// 入册-快照全链:noteEcho 后快照喂门即抑制。
    func testNotedEchoSuppressesCaptureViaSnapshot() {
        let text = "写回即读回"
        CaptureGate.noteEcho(textEntryId(text))
        XCTAssertNil(CaptureGate.shouldCapture(
            current: text, lastId: nil, echoIds: CaptureGate.echoIds(), idOf: idOf, cap: cap))
    }

    /// 空与空白文本静默跳过。
    func testNilBlankAndWhitespaceSkipped() {
        XCTAssertNil(CaptureGate.shouldCapture(current: nil, lastId: nil, echoIds: [], idOf: idOf, cap: cap))
        XCTAssertNil(CaptureGate.shouldCapture(current: "", lastId: nil, echoIds: [], idOf: idOf, cap: cap))
        XCTAssertNil(CaptureGate.shouldCapture(current: "   ", lastId: nil, echoIds: [], idOf: idOf, cap: cap))
        XCTAssertNil(CaptureGate.shouldCapture(current: "\n\t", lastId: nil, echoIds: [], idOf: idOf, cap: cap))
    }

    /// 超帽按 UTF-8 字节拒收、恰帽必收(镜像 daemon 口径)。
    func testUtf8ByteCapExactPassesOverCapRejected() {
        // 恰 1 MiB ASCII 字节 = 恰帽:过(> 才拒)
        let exact = String(repeating: "a", count: cap)
        XCTAssertEqual(
            CaptureGate.shouldCapture(current: exact, lastId: nil, echoIds: [], idOf: idOf, cap: cap),
            exact)
        // 1 MiB + 1 字节:拒
        XCTAssertNil(CaptureGate.shouldCapture(
            current: String(repeating: "a", count: cap + 1), lastId: nil, echoIds: [], idOf: idOf, cap: cap))
        // 多字节字符按字节算:字符数远小于帽、字节数已越帽仍拒
        let wide = String(repeating: "你", count: cap / 3 + 1) // 3 字节/字 ×(帽/3+1)> 帽
        XCTAssertNil(CaptureGate.shouldCapture(current: wide, lastId: nil, echoIds: [], idOf: idOf, cap: cap))
    }

    /// cap 入参面:小帽同口径(恰帽过/超帽拒)。
    func testSmallCapBoundaryHonorsCapParameter() {
        XCTAssertEqual(
            CaptureGate.shouldCapture(current: "hello", lastId: nil, echoIds: [], idOf: idOf, cap: 5),
            "hello")
        XCTAssertNil(
            CaptureGate.shouldCapture(current: "hello!", lastId: nil, echoIds: [], idOf: idOf, cap: 5))
    }

    /// echo 表环形——noteEcho 超帽最老先退役(≤32)。
    func testEchoRingRetiresOldestBeyondCap() {
        for i in 1...40 {
            CaptureGate.noteEcho("id-\(i)")
        }
        let ids = CaptureGate.echoIds()
        XCTAssertEqual(ids.count, 32)
        XCTAssertFalse(ids.contains("id-1"), "最老 8 条应退役")
        XCTAssertFalse(ids.contains("id-8"))
        XCTAssertTrue(ids.contains("id-9"), "最新 32 条在册")
        XCTAssertTrue(ids.contains("id-40"))
    }

    /// 未超帽幂等不动表;同 id 重入册不炸(快照集语义)。
    func testUnderCapEchoTableUnchanged() {
        CaptureGate.noteEcho("solo")
        XCTAssertEqual(CaptureGate.echoIds(), ["solo"])
        CaptureGate.noteEcho("solo")
        XCTAssertEqual(CaptureGate.echoIds(), ["solo"])
    }

    /// 清表(登出/会话切换面)。
    func testClearEchoesEmptiesTable() {
        CaptureGate.noteEcho("a")
        CaptureGate.noteEcho("b")
        CaptureGate.clearEchoes()
        XCTAssertTrue(CaptureGate.echoIds().isEmpty)
    }

    /// R3#2 评审 M1 冷启护栏旗:实例初生 false(冷启首 .active 不算回
    /// 归,scenePhase 常 .inactive 起步、首 .active 即一次 onChange),
    /// 经 onExitForeground 后恒 true。onExitForeground 纯状态翻转,macOS
    /// 宿主可测(onEnter 的读板面不在此测,平台面照旧不测)。
    func testHasLeftForegroundStartsFalseUntilExit() {
        let capture = ForegroundCapture(ipc: { nil }, loggedIn: { false })
        XCTAssertFalse(capture.hasLeftForeground, "冷启首激活不算回归(无护栏=陈旧 toast 窄面回潮)")
        capture.onExitForeground()
        XCTAssertTrue(capture.hasLeftForeground, "曾离前台后再入才算回归")
    }
}
