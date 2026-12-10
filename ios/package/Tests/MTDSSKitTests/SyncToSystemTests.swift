import XCTest
@testable import MTDSSKit

/// 同步写回决策矩阵 + 写回空转闸(V4-2m iOS Task 7;android
/// SyncToSystemTest/WriteBackGateTest 同构):``SyncAction`` 纯决策面
/// ——非前台恒 none(spec §4 前提,inactive 窗不写宁缺勿错)、文字透传
/// (nil/空白防御不写空板)、位图按能力位(真 = 写/假 = 降级 toast)、
/// 文件恒 toast 指路;两枚 toast 词面常量 android 同字单测钉死(执行端
/// 透传不重拼)。``WriteBackGate`` 空转闸——同 id 重复「写」事件静默跳过
/// (无写/toast/echo 重挂),ToastOnly/none 不受闸,记忆只落成功写入,
/// reset 清会话记忆。``SyncWriteBack`` 执行端经**效果缝注入**(写板/收口
/// 面)宿主可测:取消收口两用例(评审 Important #1)以伪 daemon 慢回铸
/// 「RPC 已回/在飞、Task 已取消」的败者窗,断言零副作用(不写板/不记档/
/// 不挂 echo/不弹伪降级 toast)+ 赢家重跑正常入板。事件流面(run)仍不属
/// 宿主面,决策已被矩阵钉死。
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
            .toastOnly(toast: SyncAction.toastImageDegraded))
    }

    /// 前台文件恒 toast 指路(手机无文件剪贴板,spec §4;不写不降级)。
    func testForegroundFilesAlwaysToastOnly() {
        XCTAssertEqual(
            SyncAction.apply(entry: makeEntry(id: "f", kind: .files(count: 2)), foreground: true, canCopyImage: true),
            .toastOnly(toast: SyncAction.toastFiles))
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
        XCTAssertFalse(SyncAction.toastOnly(toast: "t").isWrite)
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
        XCTAssertFalse(gate.shouldSkip(id: "f1", action: .toastOnly(toast: SyncAction.toastFiles)))
        XCTAssertFalse(gate.shouldSkip(id: "f1", action: .none))
    }

    /// 记忆只落成功写入(小轮 A F5 真实失败路径:伪 daemon 位图条目 +
    /// writeImage 效果恒 false = 解码失败口径)→ 降级 toast + gate 不记档
    /// + 不挂 echo(F4 图像臂无 echo)→ 下一轮同 id 不被空转闸误跳,自然
    /// 重试(伪失败路径原用例只复述门语义,删)。
    @MainActor
    func testWriteFailureDoesNotPoisonGateAndRetries() async throws {
        let entryId = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
        let fake = FakeDaemon()
        fake.onLine = { conn, line in
            guard let req = try? JSONParser.parse(String(decoding: line, as: UTF8.self)),
                  case .object(let obj) = req,
                  case .number(let raw)? = obj["id"], let id = UInt64(raw),
                  case .string(let method)? = obj["method"] else { return }

            func reply(_ payload: JSONValue) {
                let frame = JSONValue.object(["id": .uint(id), "result": payload])
                conn.sendLine(Data((frame.canonical + "\n").utf8))
            }
            if method == "clipboard.list" {
                reply(.object([
                    "entries": .array([.object([
                        "chars": .int(0),
                        "files": .array([]),
                        "id": .string(entryId),
                        "kind": .string("image"),
                        "last_copied_ms": .int(3),
                        "last_device": .string("d"),
                        "origin_device": .string("d"),
                        "text": .string(""),
                        "thumbs_n": .int(1),
                        "total_size": .int(4),
                    ])]),
                    "total": .int(1),
                ]))
            } else {
                reply(.object(["jpeg_b64": .string("AQI=")])) // clipboard.thumb 即回
            }
        }
        let client = IpcClient(endpoint: fake)
        try await client.connect()
        var attempts = 0
        let back = SyncWriteBack(
            ipc: { client },
            loggedIn: { true },
            foreground: { true },
            writeImage: { _ in
                attempts += 1
                return false // 写板失败(解码失败口径)
            },
        )
        back.onSyncSetApplied(enabled: true)

        await back.pullAndWrite()
        XCTAssertEqual(attempts, 1)
        XCTAssertEqual(back.toast, SyncAction.toastImageDegraded, "失败落降级 toast")
        XCTAssertFalse(CaptureGate.echoIds().contains(entryId), "图像臂不挂 echo(且失败不挂)")
        // 失败不记档:下一轮同 id 不被空转闸误跳,自然重试
        back.toast = nil
        await back.pullAndWrite()
        XCTAssertEqual(attempts, 2, "失败不记档 → 下一轮重试不误跳")
        XCTAssertEqual(back.toast, SyncAction.toastImageDegraded)
        await client.close()
    }

    /// reset 清会话记忆(登出/开关翻关两落点):清后同 id 重写不被误跳。
    func testResetClearsSessionMemory() {
        let gate = WriteBackGate()
        gate.noteWritten(id: "t1")
        XCTAssertTrue(gate.shouldSkip(id: "t1", action: .writeText(text: "x")))
        gate.reset()
        XCTAssertFalse(gate.shouldSkip(id: "t1", action: .writeText(text: "x")))
    }

    // ── 取消收口(T7 评审 Important #1;效果缝注入,伪 daemon 慢回铸取消窗)──

    /// 文本臂取消收口:latest-wins 败者(clipGet 在飞时被取消)不写板/不
    /// 记档/不挂 echo——防「clipGet 取消 → try? nil 续走 → **截断预览**写板
    /// + gate 记档毒化(胜者同 id 被 shouldSkip 误跳,板恒留 4KiB 预览)+
    /// echo 环持全文 id 而板持预览 → 前台读板垃圾重卡」。未取消的赢家随后
    /// 跑同条目仍全文入板(修复不误伤正常路径;gate 记档行为面由空转闸
    /// 用例覆盖)。
    @MainActor
    func testCancelledLoserTextArmWritesNothingThenWinnerWritesFullText() async throws {
        let entryId = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        let fake = FakeDaemon()
        fake.onLine = { conn, line in
            guard let req = try? JSONParser.parse(String(decoding: line, as: UTF8.self)),
                  case .object(let obj) = req,
                  case .number(let raw)? = obj["id"], let id = UInt64(raw),
                  case .string(let method)? = obj["method"] else { return }

            func reply(_ payload: JSONValue) {
                let frame = JSONValue.object(["id": .uint(id), "result": payload])
                conn.sendLine(Data((frame.canonical + "\n").utf8))
            }
            switch method {
            case "clipboard.list":
                // 唯一条目 = 截断文字(评审场景原型:list 页 4KiB 预览帽)
                reply(.object([
                    "entries": .array([.object([
                        "chars": .int(5005),
                        "files": .array([]),
                        "id": .string(entryId),
                        "kind": .string("text"),
                        "last_copied_ms": .int(1),
                        "last_device": .string("d"),
                        "origin_device": .string("d"),
                        "text": .string("预览帽内样本"),
                        "text_truncated": .bool(true),
                        "thumbs_n": .int(0),
                        "total_size": .int(5013),
                    ])]),
                    "total": .int(1),
                ]))
            case "clipboard.get":
                // 全文慢回 300ms:败者的取消落在在飞窗口(100ms 处取消)
                Thread.sleep(forTimeInterval: 0.3)
                reply(.object(["text": .string("全文完整内容")]))
            default:
                reply(.object([:]))
            }
        }
        let client = IpcClient(endpoint: fake)
        try await client.connect()
        var written: [String] = []
        let back = SyncWriteBack(
            ipc: { client },
            loggedIn: { true },
            foreground: { true },
            writeText: { written.append($0) },
            writeImage: { _ in true },
        )
        back.onSyncSetApplied(enabled: true) // 开关缓存就位(免 clipSyncGet await,直奔管线)

        // 败者:clipList 已回、clipGet 在飞时取消(100ms < 慢回 300ms)
        let loser = Task { await back.pullAndWrite() }
        try? await Task.sleep(nanoseconds: 100_000_000)
        loser.cancel()
        await loser.value
        XCTAssertTrue(written.isEmpty, "败者不写板(不落截断预览)")
        XCTAssertNil(back.toast)
        XCTAssertFalse(CaptureGate.echoIds().contains(entryId), "败者不挂 echo")

        // 赢家(未取消)同条目:全文入板 + echo 挂上
        await back.pullAndWrite()
        XCTAssertEqual(written, ["全文完整内容"], "复制必须全量:全文入板非预览")
        XCTAssertTrue(CaptureGate.echoIds().contains(entryId))
        await client.close()
    }

    /// 图像臂取消收口:败者(clipThumb 在飞时被取消)不写板/不记档/**不弹
    /// 伪降级 toast**(评审:jpeg nil 续走 = 伪「图片已同步,可保存到相册」);
    /// 赢家正常入板。
    @MainActor
    func testCancelledLoserImageArmNoSpuriousDegradedToast() async throws {
        let entryId = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
        let fake = FakeDaemon()
        fake.onLine = { conn, line in
            guard let req = try? JSONParser.parse(String(decoding: line, as: UTF8.self)),
                  case .object(let obj) = req,
                  case .number(let raw)? = obj["id"], let id = UInt64(raw),
                  case .string(let method)? = obj["method"] else { return }

            func reply(_ payload: JSONValue) {
                let frame = JSONValue.object(["id": .uint(id), "result": payload])
                conn.sendLine(Data((frame.canonical + "\n").utf8))
            }
            switch method {
            case "clipboard.list":
                reply(.object([
                    "entries": .array([.object([
                        "chars": .int(0),
                        "files": .array([]),
                        "id": .string(entryId),
                        "kind": .string("image"),
                        "last_copied_ms": .int(2),
                        "last_device": .string("d"),
                        "origin_device": .string("d"),
                        "text": .string(""),
                        "thumbs_n": .int(1),
                        "total_size": .int(4),
                    ])]),
                    "total": .int(1),
                ]))
            case "clipboard.thumb":
                Thread.sleep(forTimeInterval: 0.3) // 取消窗同文本臂
                reply(.object(["jpeg_b64": .string("AQI=")]))
            default:
                reply(.object([:]))
            }
        }
        let client = IpcClient(endpoint: fake)
        try await client.connect()
        var images: [Data] = []
        let back = SyncWriteBack(
            ipc: { client },
            loggedIn: { true },
            foreground: { true },
            writeImage: { images.append($0); return true },
        )
        back.onSyncSetApplied(enabled: true)

        let loser = Task { await back.pullAndWrite() }
        try? await Task.sleep(nanoseconds: 100_000_000)
        loser.cancel()
        await loser.value
        XCTAssertTrue(images.isEmpty, "败者不写板")
        XCTAssertNil(back.toast, "败者不弹伪降级 toast")
        XCTAssertFalse(CaptureGate.echoIds().contains(entryId))

        await back.pullAndWrite()
        XCTAssertEqual(images, [Data([0x01, 0x02])], "赢家 jpeg 原样入板")
        // 小轮 A F4:图像臂成功**不挂 echo**(echo 域 sha256(text) 文字专属,
        // 图像 id 死键占 32 帽环;前台捕获仅文字,图像写回永不被再捕获)
        XCTAssertFalse(CaptureGate.echoIds().contains(entryId), "图像臂不挂 echo")
        await client.close()
    }
}
