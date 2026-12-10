import XCTest
import MTDSSKit

/// 同步写回决策矩阵 + 写回空转闸(V4-2m iOS Task 7;android
/// SyncToSystemTest/WriteBackGateTest 同构):``SyncAction`` 纯决策面
/// ——非前台恒 none(spec §4 前提,inactive 窗不写宁缺勿错)、文字透传
/// (nil/空白防御不写空板)、位图按能力位(真 = 写/假 = 降级 toast)、
/// 文件恒 toast 指路;两枚 toast 词面常量 android 同字单测钉死(执行端
/// 透传不重拼)。``WriteBackGate`` 空转闸——同 id 重复「写」事件静默跳过
/// (无写/toast/echo 重挂),ToastOnly/none 不受闸,记忆只落成功写入,
/// reset 清会话记忆。SyncWriteBack 平台面(UIPasteboard/事件流)不属
/// macOS 宿主可测面,决策已被矩阵钉死(android SyncWriteBack 类同口径)。
final class SyncToSystemTests: XCTestCase {

    /// 条目样本构造(决策面只消费 id/kind/text/textTruncated,余字段占位)。
    private func makeEntry(
        id: String, kind: ClipKind, text: String? = nil, textTruncated: Bool = false,
    ) -> ClipEntry {
        ClipEntry(
            id: id, kind: kind, text: text, textTruncated: textTruncated,
            files: [], totalSize: 0, truncatedTotal: nil,
            originDevice: "dev-甲机", lastDevice: "dev-甲机", lastCopiedMs: 0, thumbsN: 0,
        )
    }

    // ── SyncAction 决策矩阵 ────────────────────────────────────────────────

    /// 非前台恒 none(文字/位图/文件三 kind 同格;spec §4 前提)。
    func testBackgroundAlwaysNone() {
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "t", kind: .text(chars: 2), text: "你好"), foreground: false, canCopyImage: true),
            .none)
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "i", kind: .image, text: ""), foreground: false, canCopyImage: true),
            .none)
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "f", kind: .files(count: 1)), foreground: false, canCopyImage: true),
            .none)
    }

    /// 前台文字:有文透传(决策携带已知文本;截断条目全文补取归执行端,
    /// 决策只看 kind/text 在场性)。
    func testForegroundTextWritesCarryingKnownText() {
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "t", kind: .text(chars: 2), text: "你好"), foreground: true, canCopyImage: true),
            .writeText(text: "你好"))
        let truncated = makeEntry(id: "long", kind: .text(chars: 5005), text: "预览帽内文本", textTruncated: true)
        XCTAssertEqual(
            SyncAction.apply(entry: truncated, foreground: true, canCopyImage: true),
            .writeText(text: "预览帽内文本"))
    }

    /// 前台文字防御:text 缺席/空/空白(空格、换行制表)不写空板 → none。
    func testForegroundTextNilBlankWhitespaceDefensiveNone() {
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "e", kind: .text(chars: 0), text: nil), foreground: true, canCopyImage: true),
            .none,
            "文字条目 text 缺席(defensive)不写空板")
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "e", kind: .text(chars: 0), text: ""), foreground: true, canCopyImage: true),
            .none)
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "e", kind: .text(chars: 3), text: "   "), foreground: true, canCopyImage: true),
            .none)
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "e", kind: .text(chars: 2), text: "\n\t"), foreground: true, canCopyImage: true),
            .none)
    }
    /// 前台位图能力位双格:真 = 写(尽力,失败口径在写入期)/假 = 降级
    /// toast(iOS 调用方恒传真——UIPasteboard 无失败预探针,参数保留为
    /// 纯面可测性,android CAN_COPY_IMAGE 同裁)。
    func testForegroundImageCapabilityBit() {
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "i", kind: .image, text: ""), foreground: true, canCopyImage: true),
            .writeImage)
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "i", kind: .image, text: ""), foreground: true, canCopyImage: false),
            .toastOnly(kindLabel: "图片", toast: SyncAction.toastImageDegraded))
    }

    /// 前台文件恒 toast 指路(手机无文件剪贴板,spec §4;不写不降级)。
    func testForegroundFilesAlwaysToastOnly() {
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "f", kind: .files(count: 2)), foreground: true, canCopyImage: true),
            .toastOnly(kindLabel: "文件", toast: SyncAction.toastFiles))
    }

    /// 词面单源 android 同字(执行端透传不重拼;漂移即三端词面漂移)。
    func testToastWordConstantsMatchAndroidVerbatim() {
        XCTAssertEqual(SyncAction.toastFiles, "文件已入剪切板,点保存拉取")
        XCTAssertEqual(SyncAction.toastImageDegraded, "图片已同步,可保存到相册")
    }

    /// isWrite 受闸面:写类动作真,toastOnly/none 假(空转闸判定域)。
    func testIsWritePartitionsWriteFromNonWrite() {
        XCTAssertTrue(SyncAction.writeText(text: "x").isWrite)
        XCTAssertTrue(SyncAction.writeImage.isWrite)
        XCTAssertFalse(SyncAction.toastOnly(kindLabel: "文件", toast: "t").isWrite)
        XCTAssertFalse(SyncAction.none.isWrite)
    }

    // ── WriteBackGate 空转闸 ───────────────────────────────────────────────

    /// 首见 id 不跳(空记忆);noteWritten 后同 id「写」事件跳过。
    func testSameIdWriteSkippedOnlyAfterNoteWritten() {
        let gate = WriteBackGate()
        let write = SyncAction.writeText(text: "你好")
        XCTAssertFalse(gate.shouldSkip(id: "t1", action: write))
        gate.noteWritten(id: "t1")
        XCTAssertTrue(gate.shouldSkip(id: "t1", action: write))
        XCTAssertFalse(gate.shouldSkip(id: "t2", action: write), "异 id 不受上一轮记忆误杀")
    }

    /// 位图写类同闸(同 id 位图重复事件不重写)。
    func testImageWriteGateSameSemantics() {
        let gate = WriteBackGate()
        gate.noteWritten(id: "i1")
        XCTAssertTrue(gate.shouldSkip(id: "i1", action: .writeImage))
    }

    /// ToastOnly/none 不受闸——文件指路无写板记忆语义,同 id 照常提示。
    func testNonWriteActionsNeverSkipped() {
        let gate = WriteBackGate()
        gate.noteWritten(id: "f1")
        XCTAssertFalse(gate.shouldSkip(id: "f1", action: .toastOnly(kindLabel: "文件", toast: SyncAction.toastFiles)))
        XCTAssertFalse(gate.shouldSkip(id: "f1", action: .none))
    }

    /// 记忆只落成功写入(失败不记 = 下一轮自然重试):未记档的同 id 不跳。
    func testFailureNotNotedRetriesNextRound() {
        let gate = WriteBackGate()
        // 模拟写入失败链:仅 shouldSkip 不 noteWritten → 同 id 下轮仍不跳
        XCTAssertFalse(gate.shouldSkip(id: "t3", action: .writeText(text: "x")))
        XCTAssertFalse(gate.shouldSkip(id: "t3", action: .writeText(text: "x")))
        // 成功链:noteWritten 后才跳
        gate.noteWritten(id: "t3")
        XCTAssertTrue(gate.shouldSkip(id: "t3", action: .writeText(text: "x")))
    }

    /// reset 清会话记忆(登出/开关翻关两落点):清后同 id 重写不被误跳。
    func testResetClearsSessionMemory() {
        let gate = WriteBackGate()
        gate.noteWritten(id: "t1")
        XCTAssertTrue(gate.shouldSkip(id: "t1", action: .writeText(text: "x")))
        gate.reset()
        XCTAssertFalse(gate.shouldSkip(id: "t1", action: .writeText(text: "x")))
    }
}
