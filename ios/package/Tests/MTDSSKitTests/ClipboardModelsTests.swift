import XCTest
import MTDSSKit

/// 剪切板契约面解析矩阵(V4-2m iOS Task 1;镜像 android ClipboardModelsTest):
/// golden JSON 样本(文字/文件携 path+is_dir/位图/预览截断)→ 类型化解析
/// 逐字段断言;畸形缺键容错口径与 Contract 同风格(可选键缺席 = 默认,必填
/// 键缺席 = 契约违规);参数构造 canonical 字节面与 crates/ipc/contract 的
/// serde_json 键字母序同炉;clip* 方法走伪 daemon——请求帧与 golden req
/// 逐字节锚、应答吃 golden resp(ContractGoldenTests forms 之外的补偿锚,
/// golden 登记面不动)。
final class ClipboardModelsTests: XCTestCase {

    /// 样本 id(与 crates/ipc/contract golden 同源,逐字对齐)。
    private let idTextA = "80edc817b06c836c89e3536d8dc8b8d7608135c6d4d89b61166862ebab1be5e4"
    private let idTextB = "048669702a7b91043fb42f296808277374cfcb31956d346785949052fd54a2df"
    private let idFiles = "3d3c4f6cc539b93c9f9cef4786378d0c21b64a7f57c89b9057f77773bfd13474"
    private let idLong = "ef3d85d4b6f60ee687edc6245a2ea6c48e90b41e93b3ae26f62ac85f7612c9f4"

    // ── 解析矩阵 ────────────────────────────────────────────────────────────

    /// 文字条目解析——全字段逐一对齐 daemon 投影。
    func testTextEntryParseFullFields() throws {
        let e = try ClipEntry(try JSONParser.parse(
            #"{"chars":6,"files":[],"id":"\#(idTextA)","kind":"text","last_copied_ms":1760000000000,"last_device":"dev-甲机","origin_device":"dev-甲机","text":"契约文本·甲","thumbs_n":0,"total_size":0}"#
        ))
        XCTAssertEqual(e.id, idTextA)
        XCTAssertEqual(e.kind, .text(chars: 6))
        XCTAssertEqual(e.kind.label, "文字")
        XCTAssertEqual(e.text, "契约文本·甲")
        XCTAssertFalse(e.textTruncated)
        XCTAssertTrue(e.files.isEmpty)
        XCTAssertEqual(e.totalSize, 0)
        XCTAssertNil(e.truncatedTotal, "未截断整键缺省 → nil")
        XCTAssertEqual(e.originDevice, "dev-甲机")
        XCTAssertEqual(e.lastDevice, "dev-甲机")
        XCTAssertEqual(e.lastCopiedMs, 1_760_000_000_000)
        XCTAssertEqual(e.thumbsN, 0)
    }

    /// 文件条目解析——files 携 path 加 is_dir(文件 + 目录尾分隔符双样本),
    /// text 缺席落 nil,truncated_total 披露。
    func testFilesEntryParseWithPathAndDirSamples() throws {
        let e = try ClipEntry(try JSONParser.parse(
            #"{"chars":0,"files":[{"is_dir":false,"name":"样本.png","path":"C:\\契约\\样本.png","size":4096},"#
                + #"{"is_dir":true,"name":"契约 目录","path":"/远端/契约 目录/","size":0}],"#
                + #""id":"\#(idFiles)","kind":"files","last_copied_ms":1760000100000,"#
                + #""last_device":"dev-乙机","origin_device":"dev-乙机","thumbs_n":1,"#
                + #""total_size":4096,"truncated_total":7}"#
        ))
        XCTAssertEqual(e.kind, .files(count: 2))
        XCTAssertEqual(e.kind.label, "文件")
        XCTAssertNil(e.text, "文件条目 text 整键缺省 → nil")
        XCTAssertFalse(e.textTruncated)
        XCTAssertEqual(e.truncatedTotal, 7)
        XCTAssertEqual(e.totalSize, 4096)
        XCTAssertEqual(e.thumbsN, 1)
        XCTAssertEqual(e.files.count, 2)
        XCTAssertEqual(e.files[0], ClipFile(name: "样本.png", size: 4096, path: "C:\\契约\\样本.png", isDir: false))
        XCTAssertEqual(e.files[1], ClipFile(name: "契约 目录", size: 0, path: "/远端/契约 目录/", isDir: true))
    }

    /// 位图条目解析——image 判别与缩略图张数。
    func testImageEntryParse() throws {
        let e = try ClipEntry(try JSONParser.parse(
            #"{"chars":0,"files":[],"id":"img-fixed-0001","kind":"image","last_copied_ms":1760000200000,"last_device":"dev-甲机","origin_device":"dev-甲机","text":"","thumbs_n":2,"total_size":40960}"#
        ))
        XCTAssertEqual(e.kind, .image)
        XCTAssertEqual(e.kind.label, "图片")
        XCTAssertEqual(e.text, "")
        XCTAssertEqual(e.thumbsN, 2)
        XCTAssertEqual(e.totalSize, 40960)
    }

    /// list 页预览截断——text_truncated 在册即 true。
    func testListPreviewTruncatedFlag() throws {
        let e = try ClipEntry(try JSONParser.parse(
            #"{"chars":5005,"files":[],"id":"\#(idLong)","kind":"text","last_copied_ms":1759999999000,"last_device":"dev-甲机","origin_device":"dev-甲机","text":"契约长文:xxxx","text_truncated":true,"thumbs_n":0,"total_size":5013}"#
        ))
        XCTAssertTrue(e.textTruncated)
        XCTAssertEqual(e.text, "契约长文:xxxx")
    }

    /// 缺键容错——可选键缺席落默认(与既有 parse 同口径)。
    func testOptionalKeysAbsentFallToDefaults() throws {
        let e = try ClipEntry(try JSONParser.parse(
            #"{"chars":1,"files":[],"id":"x1","kind":"text","last_copied_ms":0,"last_device":"dev-甲机","origin_device":"dev-甲机","text":"a","thumbs_n":0,"total_size":1}"#
        ))
        XCTAssertFalse(e.textTruncated)
        XCTAssertNil(e.truncatedTotal)
    }

    /// 畸形必填缺键与未知 kind——契约违规不猜。
    func testMissingRequiredKeyAndUnknownKindViolate() throws {
        // 必填键缺席(origin_device)→ ContractViolationError。
        XCTAssertThrowsError(try ClipEntry(try JSONParser.parse(
            #"{"chars":1,"files":[],"id":"x2","kind":"text","last_copied_ms":0,"text":"a","thumbs_n":0,"total_size":1}"#
        ))) { error in
            guard let e = error as? ContractViolationError else { return XCTFail("非契约违规: \(error)") }
            XCTAssertTrue(e.message.contains("origin_device"), e.message)
        }
        // 未知 kind 字面 → 契约违规(kind 集合 text|files|image,daemon 投影恒在集内)。
        XCTAssertThrowsError(try ClipEntry(try JSONParser.parse(
            #"{"chars":1,"files":[],"id":"x3","kind":"video","last_copied_ms":0,"origin_device":"d","text":"a","thumbs_n":0,"total_size":1}"#
        ))) { error in
            guard let e = error as? ContractViolationError else { return XCTFail("非契约违规: \(error)") }
            XCTAssertTrue(e.message.contains("video"), e.message)
        }
    }

    /// last_device 解析——在册必收且与 origin 独立,缺席契约违规(R4s/R4r
    /// 置顶不翻归属的分组键)。
    func testLastDeviceRequiredAndIndependent() throws {
        let e = try ClipEntry(try JSONParser.parse(
            #"{"chars":1,"files":[],"id":"x9","kind":"text","last_copied_ms":5,"last_device":"dev-乙机","origin_device":"dev-甲机","text":"a","thumbs_n":0,"total_size":1}"#
        ))
        XCTAssertEqual(e.lastDevice, "dev-乙机")
        XCTAssertEqual(e.originDevice, "dev-甲机")
        // 缺席:必填键缺席 = 契约违规(daemon 投影恒发,缺席即协议漂移不猜)。
        XCTAssertThrowsError(try ClipEntry(try JSONParser.parse(
            #"{"chars":1,"files":[],"id":"x10","kind":"text","last_copied_ms":5,"origin_device":"dev-甲机","text":"a","thumbs_n":0,"total_size":1}"#
        ))) { error in
            guard let e = error as? ContractViolationError else { return XCTFail("非契约违规: \(error)") }
            XCTAssertTrue(e.message.contains("last_device"), e.message)
        }
    }

    /// list 分页解析——entries 加 total 双字段与空仓形态。
    func testClipPageParseEmptyAndMixed() throws {
        let empty = try ClipPage(try JSONParser.parse(#"{"entries":[],"total":0}"#))
        XCTAssertTrue(empty.entries.isEmpty)
        XCTAssertEqual(empty.total, 0)
        let page = try ClipPage(try JSONParser.parse(
            #"{"entries":[{"chars":6,"files":[],"id":"\#(idTextA)","kind":"text","last_copied_ms":1760000000000,"last_device":"dev-甲机","origin_device":"dev-甲机","text":"契约文本·甲","thumbs_n":0,"total_size":0}],"total":4}"#
        ))
        XCTAssertEqual(page.entries.count, 1)
        XCTAssertEqual(page.total, 4)
        XCTAssertEqual(page.entries[0].id, idTextA)
    }

    /// 开关与回执解析——sync_get enabled 与 ok 回执。
    func testReceiptAndSyncEnabledParse() throws {
        XCTAssertTrue(try ClipboardModels.parseClipSyncEnabled(try JSONParser.parse(#"{"enabled":true}"#)))
        XCTAssertFalse(try ClipboardModels.parseClipSyncEnabled(try JSONParser.parse(#"{"enabled":false}"#)))
        XCTAssertTrue(try ClipboardModels.parseClipOk(try JSONParser.parse(#"{"ok":true}"#)))
        XCTAssertThrowsError(try ClipboardModels.parseClipOk(try JSONParser.parse(#"{}"#))) { error in
            guard let e = error as? ContractViolationError else { return XCTFail("非契约违规: \(error)") }
            XCTAssertTrue(e.message.contains("ok"), e.message)
        }
    }

    // ── 参数构造 canonical 字节面 ───────────────────────────────────────────

    /// 参数构造——canonical 键字母序字节面与 golden 同炉。
    func testParamsBuildersCanonicalBytes() {
        XCTAssertEqual(
            ClipboardModels.clipListParams(tab: "history", filter: "text", q: "契约", offset: 0, limit: 60).canonical,
            #"{"filter":"text","limit":60,"offset":0,"q":"契约","tab":"history"}"#,
        )
        XCTAssertEqual(
            ClipboardModels.clipIdParams(id: idFiles).canonical,
            #"{"id":"\#(idFiles)"}"#,
        )
        XCTAssertEqual(
            ClipboardModels.clipThumbParams(id: idFiles, index: 0).canonical,
            #"{"id":"\#(idFiles)","index":0}"#,
        )
        XCTAssertEqual(
            ClipboardModels.clipSyncSetParams(enabled: true).canonical,
            #"{"enabled":true}"#,
        )
        XCTAssertEqual(
            ClipboardModels.clipCaptureTextParams(text: "契约样本").canonical,
            #"{"text":"契约样本"}"#,
        )
    }

    /// textEntryId——sha256(UTF-8) hex 小写,与 daemon text_entry_id 同域:
    /// 「契约文本·甲」的 id 即 golden 契约条目 id(crates/ipc/contract
    /// clipboard.list.history / event.clipboard_changed 同源锚)。
    func testTextEntryIdSha256HexMatchesDaemonGoldenId() {
        XCTAssertEqual(textEntryId("契约文本·甲"), idTextA)
        XCTAssertEqual(textEntryId(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        XCTAssertEqual(textEntryId("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        XCTAssertEqual(textEntryId("abc").count, 64)
        XCTAssertFalse(textEntryId("契约文本·甲").contains(where: { $0.isUppercase }), "hex 须小写")
    }

    // ── clip* 方法(伪 daemon,golden 逐字节锚)────────────────────────────

    /// clipboard.list 全链:请求帧与 golden req 逐字节一致,应答吃 golden resp。
    func testClipListRoundTripGoldenBytes() async throws {
        let (fake, client) = try await makeGoldenClient(respName: "clipboard.list.resp.json")
        let page = try await client.clipList(tab: "history", filter: "all", q: "", offset: 0, limit: 60)
        XCTAssertEqual(page.entries.count, 0)
        XCTAssertEqual(page.total, 0)
        XCTAssertEqual(fake.connections.first?.received.count, 1)
        XCTAssertEqual(fake.connections.first?.received.first, Goldens.read("clipboard.list.req.json"), "clipboard.list 请求帧漂移")
        await client.close()
    }

    /// 其余九方法全链:各自 golden req 逐字节锚 + golden resp 类型化吃下
    /// (V4-2m T7 增 capture_get/capture_set 双件,android 同款两开关臂)。
    func testRemainingClipMethodsRoundTripGoldenBytes() async throws {
        let cases: [(name: String, req: String, resp: String, run: (IpcClient) async throws -> Void)] = [
            (
                name: "clipboard.get",
                req: "clipboard.get.req.json",
                resp: "clipboard.get.resp.json",
                run: { c in
                    let text = try await c.clipGet(id: self.idLong)
                    let golden = try self.goldenResult("clipboard.get.resp.json")
                    XCTAssertEqual(text, try golden.req("text").asString(), "get 臂全文往返漂移")
                },
            ),
            (
                name: "clipboard.thumb",
                req: "clipboard.thumb.req.json",
                resp: "clipboard.thumb.resp.json",
                run: { c in
                    let jpeg = try await c.clipThumb(id: self.idFiles, index: 0)
                    XCTAssertEqual(jpeg?.prefix(2), Data([0xFF, 0xD8]), "golden jpeg_b64 解码应落 JPEG 魔数")
                },
            ),
            (
                name: "clipboard.delete",
                req: "clipboard.delete.req.json",
                resp: "clipboard.delete.resp.json",
                run: { c in try await c.clipDelete(id: self.idTextB) },
            ),
            (
                name: "clipboard.make_newest",
                req: "clipboard.make_newest.req.json",
                resp: "clipboard.make_newest.resp.json",
                run: { c in try await c.clipMakeNewest(id: self.idTextA) },
            ),
            (
                name: "clipboard.sync_get",
                req: "clipboard.sync_get.req.json",
                resp: "clipboard.sync_get.resp.json",
                run: { c in
                    let enabled = try await c.clipSyncGet()
                    let golden = try self.goldenResult("clipboard.sync_get.resp.json")
                    XCTAssertEqual(enabled, try golden.req("enabled").asBool())
                },
            ),
            (
                name: "clipboard.sync_set",
                req: "clipboard.sync_set.req.json",
                resp: "clipboard.sync_set.resp.json",
                run: { c in try await c.clipSyncSet(enabled: true) },
            ),
            (
                name: "clipboard.capture_get",
                req: "clipboard.capture_get.req.json",
                resp: "clipboard.capture_get.resp.json",
                run: { c in
                    let enabled = try await c.clipCaptureGet()
                    let golden = try self.goldenResult("clipboard.capture_get.resp.json")
                    XCTAssertEqual(enabled, try golden.req("enabled").asBool(), "capture_get 臂往返漂移")
                },
            ),
            (
                name: "clipboard.capture_set",
                req: "clipboard.capture_set.req.json",
                resp: "clipboard.capture_set.resp.json",
                run: { c in try await c.clipCaptureSet(enabled: true) },
            ),
            (
                name: "clipboard.capture_text",
                req: "clipboard.capture_text.req.json",
                resp: "clipboard.capture_text.resp.json",
                run: { c in try await c.clipCaptureText(text: "契约样本") },
            ),
        ]
        for (name, req, resp, run) in cases {
            let (fake, client) = try await makeGoldenClient(respName: resp)
            do {
                try await run(client)
                let conn = fake.connections.first
                XCTAssertEqual(conn?.received.count, 1, "\(name) 恰好一个请求")
                XCTAssertEqual(conn?.received.first, Goldens.read(req), "\(name) 请求帧漂移")
            } catch {
                XCTFail("\(name) 失败: \(error)")
            }
            await client.close()
        }
    }

    /// clipThumb 四态——字节原样、空串/缺键 nil、业务错 RpcError(daemon
    /// 「blob 缺席」真形态 = 业务错误帧,见 api.rs clipboard_thumb)。
    func testClipThumbStatesViaFakeDaemon() async throws {
        let fake = FakeDaemon()
        fake.onLine = { conn, line in
            guard let req = try? JSONParser.parse(String(decoding: line, as: UTF8.self)),
                  case .object(let obj) = req,
                  case .number(let raw)? = obj["id"], let id = UInt64(raw),
                  case .object(let params)? = obj["params"],
                  case .string(let target)? = params["id"] else { return }

            func reply(_ payload: JSONValue) {
                let frame = JSONValue.object(["id": .uint(id), "result": payload])
                conn.sendLine(Data((frame.canonical + "\n").utf8))
            }
            func replyError(_ code: Int64, _ message: String) {
                let frame = JSONValue.object([
                    "id": .uint(id),
                    "error": .object(["code": .int(code), "message": .string(message)]),
                ])
                conn.sendLine(Data((frame.canonical + "\n").utf8))
            }
            switch target {
            case "bytes": reply(.object(["jpeg_b64": .string("AQI=")]))
            case "empty": reply(.object(["jpeg_b64": .string("")]))
            case "nokey": reply(.object([:]))
            default: replyError(1, "缩略图缺席")
            }
        }
        let client = IpcClient(endpoint: fake)
        try await client.connect()
        // 在场:base64 标准 alphabet 解码 = 原样字节(0x01 0x02)。
        let bytes = try await client.clipThumb(id: "bytes", index: 0)
        XCTAssertEqual(bytes, Data([0x01, 0x02]))
        // 缺席(空串/键缺省):nil,调用方回退类型图标。
        let empty = try await client.clipThumb(id: "empty", index: 0)
        XCTAssertNil(empty, "空串 = 缺席 → nil")
        let nokey = try await client.clipThumb(id: "nokey", index: 0)
        XCTAssertNil(nokey, "键缺省 = 缺席 → nil")
        // blob 悬空引用:daemon 业务错「缩略图缺席」→ RpcError。
        do {
            _ = try await client.clipThumb(id: "err", index: 0)
            XCTFail("业务错须抛 RpcError")
        } catch let e as RpcError {
            XCTAssertEqual(e.code, 1)
            XCTAssertEqual(e.message, "缩略图缺席")
        }
        await client.close()
    }

    // ── 助手 ────────────────────────────────────────────────────────────────

    /// 伪 server 以指定 golden 应答(id 重写为请求 id)的客户端。
    private func makeGoldenClient(respName: String) async throws -> (FakeDaemon, IpcClient) {
        let fake = FakeDaemon()
        fake.onLine = { conn, line in
            let frame = try? JSONParser.parse(String(decoding: line, as: UTF8.self))
            guard case .number(let raw)? = frame?["id"], let id = UInt64(raw) else { return }
            conn.sendLine(Goldens.withId(Goldens.read(respName), id))
        }
        let client = IpcClient(endpoint: fake)
        try await client.connect()
        return (fake, client)
    }

    /// golden 应答帧剥壳取 result 值。
    private func goldenResult(_ name: String) throws -> JSONValue {
        let frame = try JSONParser.parse(Goldens.text(name))
        guard case .object(let obj) = frame, let result = obj["result"] else {
            throw JSONParseError("golden 应答帧缺 result: \(name)")
        }
        return result
    }
}
