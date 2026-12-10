/// 超级剪切板类型化契约面(V4-2m iOS 波):条目模型 + 请求参数构造 + 应答
/// 解析。线格式与 crates/daemon/src/api.rs 的 clipboard_* 臂逐字段对齐
/// (crates/ipc/contract/clipboard.* golden 目录同源锁定;Swift 侧
/// ClipboardModelsTests 解析矩阵,请求帧经伪 daemon 与 golden req 逐字节锚)。
///
/// 纯 Foundation(零 UIKit 依赖):macOS 宿主单测与实机同一份实现;解析
/// 风格与 Contract 同炉——必填键 req(缺即契约违规)、可选键 opt(缺席 =
/// 默认),与键序无关。op 常量仍在 ``Ops``(模型不膨胀 Contract),类型化
/// 调用面 = ``IpcClient`` clip* 扩展(ClipboardIpc.swift)。

import CryptoKit
import Foundation

/// 条目类型(``label`` = 无障碍朗读中文短词)。
public enum ClipKind: Equatable, Sendable {
    /// 文字条目(``chars`` = UTF-16 码元数,daemon capture 同口径)。
    case text(chars: Int)
    /// 文件条目(``count`` = 清单条数(≤64 帽);截断披露见
    /// ``ClipEntry/truncatedTotal``)。
    case files(count: Int)
    /// 位图条目(缩略图逐张经 clipboard.thumb 取,张数见
    /// ``ClipEntry/thumbsN``)。
    case image

    /// 无障碍朗读中文短词。
    public var label: String {
        switch self {
        case .text: return "文字"
        case .files: return "文件"
        case .image: return "图片"
        }
    }
}

/// 条目内单文件(daemon R4n 投影四键):``path`` 可空(远端 meta 合成面
/// 「不可得」口径,size 恒 0);``isDir`` 由 daemon 侧尾分隔符推得。
public struct ClipFile: Equatable, Sendable {
    public let name: String
    public let size: Int64
    public let path: String?
    public let isDir: Bool

    public init(name: String, size: Int64, path: String?, isDir: Bool) {
        self.name = name
        self.size = size
        self.path = path
        self.isDir = isDir
    }

    /// 条目内单文件解析(path 键恒在可 null,缺席同容 null)。
    public init(_ json: JSONValue) throws {
        self.name = try json.req("name").asString()
        self.size = try json.req("size").asInt64()
        self.path = try json.optString("path")
        self.isDir = try json.req("is_dir").asBool()
    }
}

/// 历史条目(daemon clipboard_entry_list_json 投影;list 页 text 有 4 KiB
/// 预览帽,展开全文经 clipboard.get 取)。
///
/// - ``text``:文字/位图条目的文本(文件条目整键缺省 → nil);list 页超帽
///   被截(见 ``textTruncated``),get 臂完整无帽。
/// - ``textTruncated``:list 页预览帽截断标记(仅截断时在册,缺席 = false)。
/// - ``truncatedTotal``:文件清单截断披露(仅截断时在册,缺席 = nil;值恒 ≥ 帽+1)。
/// - ``originDevice``:来源设备 id(路径坐标系,不可变,spec §1#10)。
/// - ``lastDevice``:最近持有设备 id(current 页叠堆分组键:每 last_device
///   取最新一张 = 一卡;置顶 make_newest 不翻本键,R4s)。
/// - ``lastCopiedMs``:最近复制时刻(Unix 毫秒;列表排序键,降序)。
/// - ``thumbsN``:缩略图张数(位图/文件条目可 > 0)。
public struct ClipEntry: Equatable, Sendable {
    public let id: String
    public let kind: ClipKind
    public let text: String?
    public let textTruncated: Bool
    public let files: [ClipFile]
    public let totalSize: Int64
    public let truncatedTotal: Int?
    public let originDevice: String
    public let lastDevice: String
    public let lastCopiedMs: Int64
    public let thumbsN: Int

    public init(
        id: String, kind: ClipKind, text: String?, textTruncated: Bool,
        files: [ClipFile], totalSize: Int64, truncatedTotal: Int?,
        originDevice: String, lastDevice: String, lastCopiedMs: Int64, thumbsN: Int,
    ) {
        self.id = id
        self.kind = kind
        self.text = text
        self.textTruncated = textTruncated
        self.files = files
        self.totalSize = totalSize
        self.truncatedTotal = truncatedTotal
        self.originDevice = originDevice
        self.lastDevice = lastDevice
        self.lastCopiedMs = lastCopiedMs
        self.thumbsN = thumbsN
    }

    /// 条目投影解析(kind 判别:未知字面即契约违规不猜;text_truncated 仅
    /// 截断时在册恒 true、truncated_total 仅文件清单截断时在册、text 仅非
    /// 文件条目在册——缺席即默认,与 Contract 容错口径同炉)。
    public init(_ json: JSONValue) throws {
        let files = try (try json.req("files").asArray()).map { try ClipFile($0) }
        let kindRaw = try json.req("kind").asString()
        let kind: ClipKind
        switch kindRaw {
        case "text":
            kind = .text(chars: Int(try json.req("chars").asInt64()))
        case "files":
            kind = .files(count: files.count)
        case "image":
            kind = .image
        default:
            throw ContractViolationError("未知剪切板条目 kind: \(kindRaw)")
        }
        self.id = try json.req("id").asString()
        self.kind = kind
        self.text = try json.optString("text")
        // 截断标记仅截断时在册;在册非布尔 = 静默默认 false(缺省容错同炉)。
        if case .bool(let truncated)? = json["text_truncated"] {
            self.textTruncated = truncated
        } else {
            self.textTruncated = false
        }
        self.files = files
        self.totalSize = try json.req("total_size").asInt64()
        self.truncatedTotal = try json.optInt64("truncated_total").map { Int($0) }
        self.originDevice = try json.req("origin_device").asString()
        self.lastDevice = try json.req("last_device").asString()
        self.lastCopiedMs = try json.req("last_copied_ms").asInt64()
        self.thumbsN = Int(try json.req("thumbs_n").asInt64())
    }
}

/// clipboard.list 分页(``total`` = 过滤后全量计数,分页不减;越界 = 空窗)。
public struct ClipPage: Equatable, Sendable {
    public let entries: [ClipEntry]
    public let total: Int64

    public init(entries: [ClipEntry], total: Int64) {
        self.entries = entries
        self.total = total
    }

    public init(_ json: JSONValue) throws {
        self.entries = try (try json.req("entries").asArray()).map { try ClipEntry($0) }
        self.total = try json.req("total").asInt64()
    }
}

/// 剪切板参数构造 + 回执解析(纯函数,无 IO;职责镜像 Contract,剪切板面
/// 独立成目录)。
public enum ClipboardModels {

    // ── 请求参数构造(键序无关,IpcClient 序列化统一按 UTF-8 字节序规范写出)──

    /**
     * clipboard.list {tab, filter, q, offset, limit}:tab = current|history
     * (缺省 history)、filter = all|text|files(缺省 all,history 页生效)、
     * q = 不区分大小写子串(空串 = 不过滤)、limit = 页长(daemon 缺省 60
     * 帽 200,超出钳到帽)。
     */
    public static func clipListParams(
        tab: String, filter: String, q: String, offset: Int64, limit: Int64,
    ) -> JSONValue {
        .object([
            "tab": .string(tab),
            "filter": .string(filter),
            "q": .string(q),
            "offset": .int(offset),
            "limit": .int(limit),
        ])
    }

    /// clipboard.get / delete / make_newest 共用的 {id} 参数。
    public static func clipIdParams(id: String) -> JSONValue {
        .object(["id": .string(id)])
    }

    /// clipboard.thumb {id, index}(``index`` = 缩略图下标,0 起,须 < thumbs_n)。
    public static func clipThumbParams(id: String, index: Int) -> JSONValue {
        .object([
            "id": .string(id),
            "index": .int(Int64(index)),
        ])
    }

    /// clipboard.sync_set {enabled}(自动同步 = newest 变更自动写系统剪切板)。
    public static func clipSyncSetParams(enabled: Bool) -> JSONValue {
        .object(["enabled": .bool(enabled)])
    }

    /// clipboard.capture_text {text}(空串 = daemon -32602,调用方先行拦截)。
    public static func clipCaptureTextParams(text: String) -> JSONValue {
        .object(["text": .string(text)])
    }

    // ── 回执解析(输入 = 信封剥壳后的 result 值;与键序无关)────────────────

    /// {ok:true} 回执(delete / make_newest / sync_set / capture_text 四臂同形)。
    @discardableResult
    public static func parseClipOk(_ json: JSONValue) throws -> Bool {
        try json.req("ok").asBool()
    }

    /// clipboard.sync_get {enabled}(settings 权威,默认关)。
    public static func parseClipSyncEnabled(_ json: JSONValue) throws -> Bool {
        try json.req("enabled").asBool()
    }
}

/// 文字条目 id:sha256(文本 UTF-8 字节)hex 小写(64 字符)——与 daemon
/// crates/daemon/src/clipboard/model.rs `text_entry_id` 同域(同文同 id,
/// 异文异 id)。捕获去重闸(lastId/echoIds 键)与线上条目 id 同键域:客户端
/// 先算 id 再发 `clipboard.capture_text`,daemon 侧 upsert 同 id 折叠。
/// 幂等廉价(每次前台激活至多一次)。
public func textEntryId(_ text: String) -> String {
    SHA256.hash(data: Data(text.utf8))
        .map { String(format: "%02x", $0) }
        .joined()
}
