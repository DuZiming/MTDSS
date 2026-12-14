/// IPC 契约面:op 常量 + 类型化请求构造 + 应答/事件解析模型。
/// 字段与 crates/ipc/contract 目录下 *.json 对齐(单一真源,ContractGoldenTests
/// 全量锁定;daemon 侧对照 crates/daemon/src/api.rs)。类型面镜像
/// android/.../ipc/Contract.kt。
///
/// 请求参数构造**不关心键序**——IpcClient 序列化时统一按 UTF-8 字节序规范
/// 写出(serde_json 字节口径);应答解析同样与键序无关。

import Foundation

/// RPC 方法名与事件方法名常量(线协议字符串)。
public enum Ops {
    public static let hello = "hello"
    public static let status = "status"
    public static let devices = "devices"
    public static let loginRequestCode = "login.request_code"
    public static let loginVerify = "login.verify"
    public static let loginSubmitCode = "login.submit_code"
    public static let loginStatus = "login.status"
    public static let loginEvict = "login.evict"
    public static let loginCancel = "login.cancel"
    public static let loginQrBegin = "login.qr_begin"
    public static let loginQrStatus = "login.qr_status"
    public static let qrClaim = "qr.claim"
    public static let qrApprove = "qr.approve"
    public static let approvalRespond = "approval.respond"
    public static let kvGet = "kv.get"
    public static let kvPut = "kv.put"
    public static let loginLogout = "login.logout"
    public static let list = "list"
    public static let stat = "stat"
    public static let delete = "delete"
    public static let transferStart = "transfer.start"
    public static let transferList = "transfer.list"
    public static let transferPause = "transfer.pause"
    public static let transferResume = "transfer.resume"
    public static let transferCancel = "transfer.cancel"
    public static let transferWait = "transfer.wait"
    public static let transferReinitiate = "transfer.reinitiate"
    public static let transferClear = "transfer.clear"
    public static let previewOpen = "preview_open"
    public static let previewClose = "preview_close"
    /// 超级剪切板 RPC(V4-2m iOS 波;daemon crates/daemon/src/api.rs
    /// clipboard_* 臂,golden crates/ipc/contract/clipboard.* 同源锁定;
    /// 类型化调用面 = IpcClient clip* 扩展)。get/delete/make_newest 共用
    /// {id};thumb {id, index};sync_set {enabled};capture_text {text}。
    public static let clipList = "clipboard.list"
    public static let clipGet = "clipboard.get"
    public static let clipThumb = "clipboard.thumb"
    public static let clipDelete = "clipboard.delete"
    public static let clipMakeNewest = "clipboard.make_newest"
    public static let clipSyncGet = "clipboard.sync_get"
    public static let clipSyncSet = "clipboard.sync_set"
    public static let clipCaptureGet = "clipboard.capture_get"
    public static let clipCaptureSet = "clipboard.capture_set"
    public static let clipCaptureText = "clipboard.capture_text"
    /// r50 #1:宿主网络变化通知(纯通知面:引擎 kick 信令重连 + ctrl 池
    /// 全量驱逐 + 5s best-effort 等在线;无参幂等)。
    public static let networkChanged = "network.changed"

    public static let eventLogin = "event.login"
    public static let eventDevices = "event.devices"
    public static let eventDevicesChanged = "event.devices_changed"
    /// 账号数据变更通告(V3-3 spec §7;params {key} = 变更 KV 键,
    /// 客户端凭 key 重拉全量,favorites 消费面)。
    public static let eventDataChanged = "event.data_changed"
    /// 超级剪切板历史变更(V4-2 spec §5;params {ids} = 变更条目 id 集。
    /// 移动端本波无剪切板 UI,但内嵌 daemon 已被动接收/合并历史
    /// (spec §1#15),事件解析为契约面;UI 消费随移动端波实装)。 */
    public static let eventClipboardChanged = "event.clipboard_changed"
    public static let eventApproval = "event.approval"
    public static let eventDeviceEvicted = "event.device_evicted"
    public static let eventOnline = "event.online"
    public static let eventTransfer = "event.transfer"
    public static let eventNotify = "event.notify"

    /// 收件目的地在场查询帧(daemon → App;P4a §6.5,经 fdpass 0x04 应答)。
    public static let eventQueryDest = "fs.query_dest"
    /// 收件发布请求帧(daemon → App;P4a §3.2,App move 暂存件进收件箱后
    /// 经 fdpass 0x05 应答)。
    public static let eventPublish = "fs.publish"
    /// 收件目录行建目录请求帧(daemon → App;V3-3 返工波 4 X6 修复轮,
    /// rel 尾 '/' = 目录行:App 于公开收件箱逐级 createDirectory 后经
    /// fdpass 0x05 应答——应答与发布共用同帧形状)。
    public static let eventEnsureDir = "fs.ensure_dir"
    /// 照片列表请求帧(daemon → App;R7 照片图库虚拟根,path = 虚拟子路径
    /// ""=根/相册名,App 经 fdpass 0x06 应答)。
    public static let eventPhotoList = "fs.photo_list"
    /// 照片导出请求帧(daemon → App;R7,photo_id = 资产标识,App 导出原始
    /// 字节落自有临时目录后经 fdpass 0x07 回路径)。
    public static let eventPhotoExport = "fs.photo_export"
    /// 服务桥列表请求帧(daemon → App;V3-4 §4.1 安卓服务桥,root = roots.set
    /// 注册的 bridge 根 vpath、sub = 根下子路径(""=根自身),App 经 fdpass
    /// 0x08 应答;iOS 无 SAF 面,仅契约对齐三端同源)。
    public static let eventServeList = "fs.serve_list"
    /// 服务桥导出请求帧(daemon → App;V3-4 §4.1,App 导出原始字节到
    /// `{home}/serve-tmp/` 后经 fdpass 0x09 回路径)。
    public static let eventServeExport = "fs.serve_export"
    /// 服务桥删除请求帧(daemon → App;V3-4 §4.1,App 侧 SAF 递归整树删
    /// (一次调用)后经 fdpass 0x0A 回 `{deleted, ok}`)。
    public static let eventServeDelete = "fs.serve_delete"
    /// 可 seek fd 源请求帧(daemon → App;V4-1 T10 预览波,path = 完整
    /// vpath——`/照片图库` 前缀 = 照片臂、其余 = 授权根面,App 开可 seek
    /// 只读 fd 经 fdpass 0x0D 应答;无 fd = 拒开,引擎落既有导出回退)。
    public static let eventRequestSeek = "fs.request_seek"
    /// 缩略图请求帧(daemon → App;V4-1 T11 预览波,path = 完整 vpath,
    /// w = 请求宽,App 生成 ≤w 宽 JPEG 落 `{home}/thumb-serve/` 后经 fdpass
    /// 0x0B 回路径;拒答 = `{error, ok:false}`,引擎落既有回退——缩略图
    /// 缺位只是降级,不回错误帧)。
    public static let eventRequestThumb = "fs.request_thumb"
    /// 转码会话开启帧(daemon → App;V4-1 T13/T14 预览波,path = 完整
    /// vpath,start_at = 起点毫秒(0 = 从头),App 解析源开管线产 fMP4 段
    /// 落 `{home}/rendition-serve/{request_id}/` 后经 fdpass 0x0C 逐段回告
    /// (回执先行);拒答 = `{error, ok:false}`,引擎落 unsupported 回退
    /// 原流。Android/iOS 同线形)。
    public static let eventRenditionOpen = "fs.rendition_open"
    /// 转码会话取消帧(daemon → App;V4-1 T13/T14,request_id = 本次取消
    /// 事件路由键,session = 开启时的 request_id(即 App 侧会话键),App
    /// 停管线+清段目录后经 fdpass 0x0C 回 `{ok, request_id}`;未知会话幂等)。
    public static let eventRenditionCancel = "fs.rendition_cancel"
}

// MARK: - 数据模型(字段名与 golden 契约一一对应)

/// 本机设备摘要(hello/status 的 device 投影;未登录 → device 整体为 null)。
public struct DeviceSummary: Equatable, Sendable {
    public let deviceId: String
    public let name: String?

    public init(deviceId: String, name: String?) {
        self.deviceId = deviceId
        self.name = name
    }

    public init(_ json: JSONValue) throws {
        self.deviceId = try json.req("device_id").asString()
        self.name = try json.optString("name")
    }

    /// hello/status 的 device 投影:键缺失/JSON null → nil(未登录面)。
    static func parse(_ json: JSONValue?) throws -> DeviceSummary? {
        guard let json, !json.isNull else { return nil }
        return try DeviceSummary(json)
    }
}

/// 设备目录条目(devices / event.devices;name/platform 可空;created_at
/// 旧 daemon 缺省 nil——三端可选容忍,V3-3 返工 R1)。
public struct DirectoryDevice: Equatable, Sendable {
    public let deviceId: String
    public let name: String?
    public let platform: String?
    public let online: Bool
    /// Unix 秒,服务端目录既有列;终端加入顺序 = 64 色色板取色序的排序键
    /// (spec §13.4;旧 daemon 缺省 nil)。
    public let createdAt: Int64?

    public init(deviceId: String, name: String?, platform: String?, online: Bool,
                createdAt: Int64? = nil) {
        self.deviceId = deviceId
        self.name = name
        self.platform = platform
        self.online = online
        self.createdAt = createdAt
    }

    public init(_ json: JSONValue) throws {
        self.deviceId = try json.req("device_id").asString()
        self.name = try json.optString("name")
        self.platform = try json.optString("platform")
        self.online = try json.req("online").asBool()
        self.createdAt = try json.optInt64("created_at")
    }
}

public struct HelloResult: Equatable, Sendable {
    public let version: String
    public let loggedIn: Bool
    public let device: DeviceSummary?

    public init(version: String, loggedIn: Bool, device: DeviceSummary?) {
        self.version = version
        self.loggedIn = loggedIn
        self.device = device
    }

    public init(_ json: JSONValue) throws {
        self.version = try json.req("version").asString()
        self.loggedIn = try json.req("logged_in").asBool()
        self.device = try DeviceSummary.parse(json["device"])
    }
}

public struct StatusResult: Equatable, Sendable {
    public let loggedIn: Bool
    public let online: Bool
    public let server: String?
    public let recvDir: String?
    public let device: DeviceSummary?

    public init(loggedIn: Bool, online: Bool, server: String?, recvDir: String?, device: DeviceSummary?) {
        self.loggedIn = loggedIn
        self.online = online
        self.server = server
        self.recvDir = recvDir
        self.device = device
    }

    public init(_ json: JSONValue) throws {
        self.loggedIn = try json.req("logged_in").asBool()
        self.online = try json.req("online").asBool()
        self.server = try json.optString("server")
        self.recvDir = try json.optString("recv_dir")
        self.device = try DeviceSummary.parse(json["device"])
    }
}

public struct DevicesResult: Equatable, Sendable {
    public let devices: [DirectoryDevice]
    public let stale: Bool

    public init(devices: [DirectoryDevice], stale: Bool) {
        self.devices = devices
        self.stale = stale
    }

    public init(_ json: JSONValue) throws {
        self.devices = try (try json.req("devices").asArray()).map { try DirectoryDevice($0) }
        self.stale = try json.req("stale").asBool()
    }
}

public struct LoginRequestCodeResult: Equatable, Sendable {
    /// 回显验证码(dev 回显门开);产线邮件直投响应为 `{}`,解析容缺省为
    /// 空串(final review C1),空 = 不自动预填(spec §3.6「有则填」)。
    public let code: String

    public init(code: String) { self.code = code }

    public init(_ json: JSONValue) throws {
        self.code = try json.optString("code") ?? ""
    }
}

/// 登录 ok 收口投影(device_id + 终端名;LoginModel ``succeeded`` 一次性
/// 屏内信号与 SessionModel ``applyLogin`` 的载荷;name 缺席 = daemon 槽内
/// 无候选名,终端名以账本/平台缺省回退)。
public struct LoginVerifyResult: Equatable, Sendable {
    public let deviceId: String
    public let name: String?

    public init(deviceId: String, name: String?) {
        self.deviceId = deviceId
        self.name = name
    }
}

/// 登录步进(daemon step_json 的 status 判别面;login.verify / login.submit_code /
/// login.status / login.evict / login.qr_status 五 op 共用,字段名与 golden
/// 一字对齐;镜像 android LoginStep)。ok = 收口(会话已落盘;续接 op 用
/// 槽内候选名,缺席 nil)。
public enum LoginStep: Equatable, Sendable {
    /// 收口(会话已落盘)。
    case ok(LoginVerifyResult)
    /// 扫码轮询面(等待扫码确认;V3-4 消费,本任务仅契约绑定)。
    case pending(expiresAt: Int64?)
    /// 审批挂起(受信终端弹窗或 6 位码直输;expiresAt = 到期秒)。
    case approval(sessionId: String, expiresAt: Int64?)
    /// 配额超额(踢选屏:消费单次 enroll_token 移出所选设备)。
    case limit(enrollToken: String, devices: [DirectoryDevice])
    /// 轮询终态:被拒。
    case denied
    /// 轮询终态:超时(服务端 TTL 收口)。
    case expired

    /// status 键路由解析(未知值/字段缺失即契约违规,不猜)。
    public init(_ json: JSONValue) throws {
        let status = try json.req("status").asString()
        switch status {
        case "ok":
            self = .ok(LoginVerifyResult(
                deviceId: try json.req("device_id").asString(),
                name: try json.optString("name"),
            ))
        case "pending":
            self = .pending(expiresAt: try json.optInt64("expires_at"))
        case "approval":
            self = .approval(
                sessionId: try json.req("session_id").asString(),
                expiresAt: try json.optInt64("expires_at"),
            )
        case "limit":
            self = .limit(
                enrollToken: try json.req("enroll_token").asString(),
                devices: try (try json.req("devices").asArray()).map { try DirectoryDevice($0) },
            )
        case "denied":
            self = .denied
        case "expired":
            self = .expired
        default:
            throw RpcError(code: -32602, message: "未知登录步进 status: \(status)")
        }
    }
}

/// login.qr_begin 投影(daemon 拼 https://www.mtdss.top/qr?t=<token>,120s TTL;
/// 扫码器 UI 随 V3-4 落,本任务仅契约绑定)。
public struct QrBeginResult: Equatable, Sendable {
    public let qrUrl: String
    public let token: String
    public let expiresAt: Int64

    public init(qrUrl: String, token: String, expiresAt: Int64) {
        self.qrUrl = qrUrl
        self.token = token
        self.expiresAt = expiresAt
    }

    public init(_ json: JSONValue) throws {
        self.qrUrl = try json.req("qr_url").asString()
        self.token = try json.req("token").asString()
        self.expiresAt = try json.req("expires_at").asInt64()
    }
}

/// qr.claim 投影(候选面拍平,确认弹层数据源;daemon 持会话 Bearer 代打)。
public struct QrClaimResult: Equatable, Sendable {
    public let candidateName: String
    public let candidatePlatform: String
    public let expiresAt: Int64

    public init(candidateName: String, candidatePlatform: String, expiresAt: Int64) {
        self.candidateName = candidateName
        self.candidatePlatform = candidatePlatform
        self.expiresAt = expiresAt
    }

    public init(_ json: JSONValue) throws {
        self.candidateName = try json.req("candidate_name").asString()
        self.candidatePlatform = try json.req("candidate_platform").asString()
        self.expiresAt = try json.req("expires_at").asInt64()
    }
}

/// qr.approve 投影(status 集合 ok|denied|expired|limit;limit 为防御面——
/// 配额超额收口在 PC 侧 qr_status 轮询,本 op 恒不投影 limit)。
public struct QrApproveResult: Equatable, Sendable {
    public let status: String

    public init(status: String) {
        self.status = status
    }

    public init(_ json: JSONValue) throws {
        self.status = try json.req("status").asString()
    }
}

/// 远端目录条目(list / stat)。children = 目录直接子项数(v2-P5 T5b 增量
/// 可选面:仅目录项携带,文件项/未知缺省 nil——proto3 optional 线上语义;
/// 全量计数含 dotfiles,「N 项」显示过滤归 UI 侧)。durationSecs = 媒体时长秒
/// (V4-1 T21 增量可选面:未知(≤0)**整键缺省** → nil,UI 时长角标有则
/// 显无则不显,桌面 FsEntry.duration_secs 同语义)。
public struct DirEntry: Equatable, Sendable {
    public let name: String
    public let path: String
    public let size: Int64
    public let mtimeMs: Int64
    public let isDir: Bool
    public let children: Int64?
    public let durationSecs: Double?
    /// field r24 #5
    public let atimeMs: Int64?
    public let ctimeMs: Int64?

    public init(
        name: String, path: String, size: Int64, mtimeMs: Int64, isDir: Bool,
        children: Int64? = nil,
        durationSecs: Double? = nil,
        atimeMs: Int64? = nil,
        ctimeMs: Int64? = nil,
    ) {
        self.name = name
        self.path = path
        self.size = size
        self.mtimeMs = mtimeMs
        self.isDir = isDir
        self.children = children
        self.durationSecs = durationSecs
        self.atimeMs = atimeMs
        self.ctimeMs = ctimeMs
    }

    public init(_ json: JSONValue) throws {
        self.name = try json.req("name").asString()
        self.path = try json.req("path").asString()
        self.size = try json.req("size").asInt64()
        self.mtimeMs = try json.req("mtime_ms").asInt64()
        self.isDir = try json.req("is_dir").asBool()
        self.children = try json.optInt64("children")
        self.durationSecs = try json.optDouble("duration_secs")
        self.atimeMs = try json.optInt64("atime_ms")
        self.ctimeMs = try json.optInt64("ctime_ms")
    }
}

/// preview_open 投影(V4-1 T24 平铺缩略图消费;android PreviewOpenResult 同构):
/// handle = 短时回环句柄(引用计数,preview_close 归零即停);port/token =
/// daemon 惰性起的 127.0.0.1 预览口凭据——缩略图 GET
/// `http://127.0.0.1:{port}/f/{handle}/thumb?w=…&t={token}`(查询令牌与
/// Bearer 双缝等价,T20 面;仅本机进程可达)。
public struct PreviewOpenResult: Equatable, Sendable {
    public let handle: String
    public let port: Int64
    public let token: String

    public init(handle: String, port: Int64, token: String) {
        self.handle = handle
        self.port = port
        self.token = token
    }

    public init(_ json: JSONValue) throws {
        self.handle = try json.req("handle").asString()
        self.port = try json.req("port").asInt64()
        self.token = try json.req("token").asString()
    }
}


public struct ListResult: Equatable, Sendable {
    public let entries: [DirEntry]
    public let truncated: Bool

    public init(entries: [DirEntry], truncated: Bool) {
        self.entries = entries
        self.truncated = truncated
    }

    public init(_ json: JSONValue) throws {
        self.entries = try (try json.req("entries").asArray()).map { try DirEntry($0) }
        self.truncated = try json.req("truncated").asBool()
    }
}

public struct StatResult: Equatable, Sendable {
    public let entry: DirEntry

    public init(entry: DirEntry) { self.entry = entry }

    public init(_ json: JSONValue) throws {
        self.entry = try DirEntry(json.req("entry"))
    }
}

/// fd 桥上传条目元数据(transfer.start 的 upload-bridge 形态;ref = App 侧
/// SourceResolver 引用;rel = 目标相对路径;size/mtime = 预扫元数据)。
public struct BridgeItem: Equatable, Sendable {
    public let ref: String
    public let rel: String
    public let size: Int64
    public let mtime: Int64

    public init(ref: String, rel: String, size: Int64, mtime: Int64) {
        self.ref = ref
        self.rel = rel
        self.size = size
        self.mtime = mtime
    }
}

public struct TransferStartResult: Equatable, Sendable {
    public let jobId: String

    public init(jobId: String) { self.jobId = jobId }

    public init(_ json: JSONValue) throws {
        self.jobId = try json.req("job_id").asString()
    }
}

/// `delete` 批内单条失败(字段与 daemon 序列化逐字对齐;code 为 FsError
/// 稳定错误码串,如 NOT_FOUND / PERMISSION_DENIED / INTERNAL)。
public struct DeleteFailure: Equatable, Sendable {
    public let path: String
    public let code: String
    public let message: String

    public init(path: String, code: String, message: String) {
        self.path = path
        self.code = code
        self.message = message
    }

    public init(_ json: JSONValue) throws {
        self.path = try json.req("path").asString()
        self.code = try json.req("code").asString()
        self.message = try json.req("message").asString()
    }
}

/// `delete` 响应:成功数 / 是否走了回收 / 逐条失败表(批不半途弃废)。
/// iOS 引擎恒永久删(android/ios 无回收设施,core fs 收口 force=true,
/// recycled 恒 false;桌面才有回收语义)。
public struct DeleteResult: Equatable, Sendable {
    public let deleted: Int64
    public let recycled: Bool
    public let failed: [DeleteFailure]

    public init(deleted: Int64, recycled: Bool, failed: [DeleteFailure]) {
        self.deleted = deleted
        self.recycled = recycled
        self.failed = failed
    }

    public init(_ json: JSONValue) throws {
        self.deleted = try json.req("deleted").asInt64()
        self.recycled = try json.req("recycled").asBool()
        self.failed = try (try json.req("failed").asArray()).map { try DeleteFailure($0) }
    }
}

/// 传输作业快照(transfer.list 条目;实时进度事件见 TransferProgress)。
public struct TransferJob: Equatable, Sendable {
    public let id: String
    public let kind: String
    public let name: String
    public let state: String
    public let filesDone: Int64
    public let filesTotal: Int64
    public let bytesDone: Int64
    public let bytesTotal: Int64
    public let speedBps: Int64
    public let skipped: Int64
    public let relay: Bool
    /// 传输相位(R3#1;daemon jobs.rs emit_locked / api.rs job_json 携带):
    /// false = 源端准备窗(排队/打洞/扫描/哈希,首字节未达)——running 态
    /// 副题显「准备中」;true = 字节在途。缺字段 = true(旧 daemon 帧向后
    /// 兼容,维持现行为;android TransferJob.transferring 同构)。
    public let transferring: Bool
    public let src: String?
    public let dst: String?
    public let error: String?

    public init(
        id: String, kind: String, name: String, state: String,
        filesDone: Int64, filesTotal: Int64, bytesDone: Int64, bytesTotal: Int64,
        speedBps: Int64, skipped: Int64, relay: Bool,
        transferring: Bool = true,
        src: String?, dst: String?, error: String?,
    ) {
        self.id = id
        self.kind = kind
        self.name = name
        self.state = state
        self.filesDone = filesDone
        self.filesTotal = filesTotal
        self.bytesDone = bytesDone
        self.bytesTotal = bytesTotal
        self.speedBps = speedBps
        self.skipped = skipped
        self.relay = relay
        self.transferring = transferring
        self.src = src
        self.dst = dst
        self.error = error
    }

    public init(_ json: JSONValue) throws {
        self.id = try json.req("id").asString()
        self.kind = try json.req("kind").asString()
        self.name = try json.req("name").asString()
        self.state = try json.req("state").asString()
        self.filesDone = try json.req("files_done").asInt64()
        self.filesTotal = try json.req("files_total").asInt64()
        self.bytesDone = try json.req("bytes_done").asInt64()
        self.bytesTotal = try json.req("bytes_total").asInt64()
        self.speedBps = try json.req("speed_bps").asInt64()
        self.skipped = try json.req("skipped").asInt64()
        self.relay = try json.req("relay").asBool()
        // R3#1:旧 daemon 帧无此键(缺 = true 维持现行为;持久历史行 false 兜底)
        self.transferring = try json.optBool("transferring") ?? true
        self.src = try json.optString("src")
        self.dst = try json.optString("dst")
        self.error = try json.optString("error")
    }
}

public struct TransferListResult: Equatable, Sendable {
    public let jobs: [TransferJob]

    public init(jobs: [TransferJob]) { self.jobs = jobs }

    public init(_ json: JSONValue) throws {
        self.jobs = try (try json.req("jobs").asArray()).map { try TransferJob($0) }
    }
}

public struct TransferWaitResult: Equatable, Sendable {
    public let state: String
    public let error: String?
    public let filesDone: Int64
    public let filesTotal: Int64
    public let bytesTotal: Int64
    public let skipped: Int64

    public init(state: String, error: String?, filesDone: Int64, filesTotal: Int64, bytesTotal: Int64, skipped: Int64) {
        self.state = state
        self.error = error
        self.filesDone = filesDone
        self.filesTotal = filesTotal
        self.bytesTotal = bytesTotal
        self.skipped = skipped
    }

    public init(_ json: JSONValue) throws {
        self.state = try json.req("state").asString()
        self.error = try json.optString("error")
        self.filesDone = try json.req("files_done").asInt64()
        self.filesTotal = try json.req("files_total").asInt64()
        self.bytesTotal = try json.req("bytes_total").asInt64()
        self.skipped = try json.req("skipped").asInt64()
    }
}

/// event.transfer 的进度参数面(与 TransferJob 同字段族,无 name/src/dst)。
public struct TransferProgress: Equatable, Sendable {
    public let id: String
    public let kind: String
    public let state: String
    public let filesDone: Int64
    public let filesTotal: Int64
    public let bytesDone: Int64
    public let bytesTotal: Int64
    public let speedBps: Int64
    public let skipped: Int64
    public let relay: Bool
    /// 传输相位(R3#1;见 TransferJob.transferring,缺字段 = true 兼容)。
    public let transferring: Bool
    public let error: String?

    public init(
        id: String, kind: String, state: String,
        filesDone: Int64, filesTotal: Int64, bytesDone: Int64, bytesTotal: Int64,
        speedBps: Int64, skipped: Int64, relay: Bool,
        transferring: Bool = true,
        error: String?,
    ) {
        self.id = id
        self.kind = kind
        self.state = state
        self.filesDone = filesDone
        self.filesTotal = filesTotal
        self.bytesDone = bytesDone
        self.bytesTotal = bytesTotal
        self.speedBps = speedBps
        self.skipped = skipped
        self.relay = relay
        self.transferring = transferring
        self.error = error
    }

    public init(_ json: JSONValue) throws {
        self.id = try json.req("id").asString()
        self.kind = try json.req("kind").asString()
        self.state = try json.req("state").asString()
        self.filesDone = try json.req("files_done").asInt64()
        self.filesTotal = try json.req("files_total").asInt64()
        self.bytesDone = try json.req("bytes_done").asInt64()
        self.bytesTotal = try json.req("bytes_total").asInt64()
        self.speedBps = try json.req("speed_bps").asInt64()
        self.skipped = try json.req("skipped").asInt64()
        self.relay = try json.req("relay").asBool()
        // R3#1:同 TransferJob JSON init(缺 = true 兼容)
        self.transferring = try json.optBool("transferring") ?? true
        self.error = try json.optString("error")
    }
}

/// 类型化事件(event.* UI 事件 + fs.* daemon→App 请求帧——收件应答/照片
/// 桥/服务桥;T8 起 V3-1/V3-3/V3-4 增量)。
/// 未知方法不产生事件(消费方无感,保持前向兼容);已知事件的畸形参数同帧
/// 丢弃(形状由 ContractGoldenTests 锁定)。
public enum IpcEvent: Equatable, Sendable {
    case login(loggedIn: Bool)
    case online(online: Bool)
    case devices([DirectoryDevice])
    case transfer(TransferProgress)
    case notify(title: String, body: String)
    /// fs.query_dest {request_id, rel, size}:收件箱 rel 在场查询(对账
    /// Skip 锚的第二层;InboxPublisher 按 App 收件箱真实行经 fdpass 0x04
    /// 应答,3s 窗)。
    case destQuery(requestId: UInt64, rel: String, size: UInt64)
    /// fs.publish {request_id, rel, staging_path, size}:发布请求(rel =
    /// final_rel,暂存区唯一名;InboxPublisher move 暂存件进收件箱本名后
    /// 经 fdpass 0x05 应答,30s 基值 + size/10MB 窗)。
    case publish(requestId: UInt64, rel: String, stagingPath: String, size: UInt64)
    /// fs.ensure_dir {request_id, rel}:目录行公开区建目录请求(V3-3 返工
    /// 波 4 X6 修复轮;rel 尾 '/' = 目录行;InboxPublisher 于公开收件箱
    /// create_dir_all 后经 fdpass 0x05 应答,与发布同帧形状)。
    case ensureDir(requestId: UInt64, rel: String)
    /// fs.photo_list {request_id, path}:照片列表请求(R7;path = 虚拟子
    /// 路径,"" = 根 = 相册列表,相册名 = 相册内照片;PhotoResponder 经
    /// fdpass 0x06 应答,权限门在应答方)。
    case photoList(requestId: UInt64, path: String)
    /// fs.photo_export {request_id, photo_id}:照片导出请求(R7;导出原始
    /// 字节落自有临时目录后经 fdpass 0x07 回绝对路径)。
    case photoExport(requestId: UInt64, photoId: String)
    /// fs.serve_list {request_id, root, sub}:服务桥列表请求(V3-4 §4.1
    /// 安卓服务桥;root = 注册 bridge 根 vpath,sub = 根下子路径;App 经
    /// fdpass 0x08 应答。iOS 无 SAF 面,仅契约对齐)。
    case serveList(requestId: UInt64, root: String, sub: String)
    /// fs.serve_export {request_id, root, sub}:服务桥导出请求(V3-4
    /// §4.1;App 导出原始字节落 `{home}/serve-tmp/` 后经 fdpass 0x09 回
    /// 绝对路径)。
    case serveExport(requestId: UInt64, root: String, sub: String)
    /// fs.serve_delete {request_id, root, sub}:服务桥删除请求(V3-4 §4.1;
    /// App 侧 SAF 递归整树删后经 fdpass 0x0A 回 `{deleted, ok}`)。
    case serveDelete(requestId: UInt64, root: String, sub: String)
    /// fs.request_seek {request_id, path}:可 seek fd 源请求(V4-1 T10;path
    /// = 完整 vpath,SeekResponder 开可 seek 只读 fd 经 fdpass 0x0D 交付;
    /// 无 fd = 拒开——iCloud 未卸载项词面 `icloud_not_local`,引擎落既有
    /// 导出回退)。
    case requestSeek(requestId: UInt64, path: String)
    /// fs.request_thumb {request_id, path, w}:缩略图请求(V4-1 T11;path =
    /// 完整 vpath,w = 请求宽,ThumbResponder 生成 ≤w 宽 JPEG 落
    /// `{home}/thumb-serve/` 后经 fdpass 0x0B 回绝对路径;拒答 = ok:false
    /// 词面透传,引擎落既有回退——缩略图缺位只是降级)。
    case requestThumb(requestId: UInt64, path: String, w: UInt64)
    /// fs.rendition_open {request_id, path, start_at}:转码会话开启(V4-1
    /// T14;path = 完整 vpath,start_at = 起点毫秒,RenditionResponder 解析
    /// 源开转码管线产 fMP4 段落 `{home}/rendition-serve/{request_id}/` 后经
    /// fdpass 0x0C 逐段回告(回执先行);拒答 = ok:false 词面透传,引擎落
    /// unsupported 回退原流。Android/iOS 同线形)。
    case renditionOpen(requestId: UInt64, path: String, startAtMs: UInt64)
    /// fs.rendition_cancel {request_id, session}:转码会话取消(V4-1 T14;
    /// session = 开启时的 request_id(App 侧会话键),RenditionResponder 置
    /// 取消旗+清段目录后回 `{ok, request_id}`;未知会话幂等照成)。
    case renditionCancel(requestId: UInt64, session: UInt64)
    /// event.approval {session_id, candidate_name, candidate_platform, code,
    /// expires_at}:登录审批请求(V3-1;受信终端弹窗,只在前台生效)。
    case approval(
        sessionId: String, candidateName: String, candidatePlatform: String?,
        code: String, expiresAt: Int64,
    )
    /// event.device_evicted {}:本设备已被移除(会话面清账回登录态)。
    case deviceEvicted
    /// event.devices_changed {}:设备目录已变(daemon 随后自刷快照广播
    /// event.devices;客户端显式忽略,桌面同款口径)。
    case devicesChanged
    /// event.data_changed {key}:账号 KV 变更通告(V3-3 spec §7;key =
    /// 变更 KV 键,客户端凭 key 重拉全量,favorites 消费面)。
    case dataChanged(key: String)
    /// event.clipboard_changed {ids}:超级剪切板历史变更通告(V4-2;
    /// ids = 变更条目 id 集。移动端波 UI 前的契约解析面,daemon 被动
    /// 接收照发)。
    case clipboardChanged(ids: [String])

    /// 通知帧参数 → 类型化事件;未知方法 → nil。
    static func parse(method: String, params: JSONValue) -> IpcEvent? {
        switch method {
        case Ops.eventLogin:
            guard let v = try? params.req("logged_in").asBool() else { return nil }
            return .login(loggedIn: v)
        case Ops.eventOnline:
            guard let v = try? params.req("online").asBool() else { return nil }
            return .online(online: v)
        case Ops.eventDevices:
            guard let arr = try? params.req("devices").asArray(),
                  let devices = try? arr.map({ try DirectoryDevice($0) }) else { return nil }
            return .devices(devices)
        case Ops.eventTransfer:
            guard let p = try? TransferProgress(params) else { return nil }
            return .transfer(p)
        case Ops.eventNotify:
            guard let title = try? params.req("title").asString(),
                  let body = try? params.req("body").asString() else { return nil }
            return .notify(title: title, body: body)
        case Ops.eventQueryDest:
            guard let id = try? params.req("request_id").asUInt64(),
                  let rel = try? params.req("rel").asString(),
                  let size = try? params.req("size").asUInt64() else { return nil }
            return .destQuery(requestId: id, rel: rel, size: size)
        case Ops.eventPublish:
            guard let id = try? params.req("request_id").asUInt64(),
                  let rel = try? params.req("rel").asString(),
                  let stagingPath = try? params.req("staging_path").asString(),
                  let size = try? params.req("size").asUInt64() else { return nil }
            return .publish(requestId: id, rel: rel, stagingPath: stagingPath, size: size)
        case Ops.eventEnsureDir:
            guard let id = try? params.req("request_id").asUInt64(),
                  let rel = try? params.req("rel").asString() else { return nil }
            return .ensureDir(requestId: id, rel: rel)
        case Ops.eventPhotoList:
            guard let id = try? params.req("request_id").asUInt64(),
                  let path = try? params.req("path").asString() else { return nil }
            return .photoList(requestId: id, path: path)
        case Ops.eventPhotoExport:
            guard let id = try? params.req("request_id").asUInt64(),
                  let photoId = try? params.req("photo_id").asString() else { return nil }
            return .photoExport(requestId: id, photoId: photoId)
        case Ops.eventServeList:
            guard let id = try? params.req("request_id").asUInt64(),
                  let root = try? params.req("root").asString(),
                  let sub = try? params.req("sub").asString() else { return nil }
            return .serveList(requestId: id, root: root, sub: sub)
        case Ops.eventServeExport:
            guard let id = try? params.req("request_id").asUInt64(),
                  let root = try? params.req("root").asString(),
                  let sub = try? params.req("sub").asString() else { return nil }
            return .serveExport(requestId: id, root: root, sub: sub)
        case Ops.eventServeDelete:
            guard let id = try? params.req("request_id").asUInt64(),
                  let root = try? params.req("root").asString(),
                  let sub = try? params.req("sub").asString() else { return nil }
            return .serveDelete(requestId: id, root: root, sub: sub)
        case Ops.eventRequestSeek:
            guard let id = try? params.req("request_id").asUInt64(),
                  let path = try? params.req("path").asString() else { return nil }
            return .requestSeek(requestId: id, path: path)
        case Ops.eventRequestThumb:
            guard let id = try? params.req("request_id").asUInt64(),
                  let path = try? params.req("path").asString(),
                  let w = try? params.req("w").asUInt64() else { return nil }
            return .requestThumb(requestId: id, path: path, w: w)
        case Ops.eventRenditionOpen:
            guard let id = try? params.req("request_id").asUInt64(),
                  let path = try? params.req("path").asString(),
                  let startAt = try? params.req("start_at").asUInt64() else { return nil }
            return .renditionOpen(requestId: id, path: path, startAtMs: startAt)
        case Ops.eventRenditionCancel:
            guard let id = try? params.req("request_id").asUInt64(),
                  let session = try? params.req("session").asUInt64() else { return nil }
            return .renditionCancel(requestId: id, session: session)
        case Ops.eventApproval:
            guard let sessionId = try? params.req("session_id").asString(),
                  let candidateName = try? params.req("candidate_name").asString(),
                  let code = try? params.req("code").asString(),
                  let expiresAt = try? params.req("expires_at").asInt64() else { return nil }
            return .approval(
                sessionId: sessionId,
                candidateName: candidateName,
                candidatePlatform: try? params.optString("candidate_platform"),
                code: code,
                expiresAt: expiresAt,
            )
        case Ops.eventDeviceEvicted:
            return .deviceEvicted
        case Ops.eventDevicesChanged:
            return .devicesChanged
        case Ops.eventDataChanged:
            guard let key = try? params.req("key").asString() else { return nil }
            return .dataChanged(key: key)
        case Ops.eventClipboardChanged:
            guard let arr = try? params.req("ids").asArray(),
                  let ids = try? arr.map({ try $0.asString() }) else { return nil }
            return .clipboardChanged(ids: ids)
        default:
            return nil
        }
    }
}

/// 类型化请求参数构造(纯函数,无 IO)。每个请求形态一个 builder,
/// 应答按 result 值经各模型的 `init(_ json:)` 解析(信封由 IpcClient 剥)。
public enum Contract {

    /// 本机保留别名(daemon 侧 list/stat/delete 的 `device` 参数取此值即
    /// 本机短路 core fs,不经网络、不要求会话;crates/daemon SELF_DEVICE_ALIAS
    /// 同字面)。未登录时本机 device_id 不存在,本地收件箱浏览(T13b 修#4)
    /// 以此为 device 参数。
    public static let selfDevice = "self"

    public static func emptyParams() -> JSONValue { .object([:]) }

    /// login.request_code {server, email, ca?}(ca = 自签 CA 证书路径,空则键省略)。
    public static func loginRequestCodeParams(server: String, email: String, ca: String? = nil) -> JSONValue {
        var obj: [String: JSONValue] = [
            "server": .string(server),
            "email": .string(email),
        ]
        if let ca { obj["ca"] = .string(ca) }
        return .object(obj)
    }

    /// login.verify {code, email, name}。
    public static func loginVerifyParams(code: String, email: String, name: String) -> JSONValue {
        .object([
            "code": .string(code),
            "email": .string(email),
            "name": .string(name),
        ])
    }

    /// login.submit_code {session_id, code}(等待审批面的 6 位码直输)。
    public static func loginSubmitCodeParams(sessionId: String, code: String) -> JSONValue {
        .object([
            "session_id": .string(sessionId),
            "code": .string(code),
        ])
    }

    /// login.status {session_id}(审批轮询)。
    public static func loginStatusParams(sessionId: String) -> JSONValue {
        .object(["session_id": .string(sessionId)])
    }

    /// login.evict {enroll_token, device_id}(踢选屏动作)。
    public static func loginEvictParams(enrollToken: String, deviceId: String) -> JSONValue {
        .object([
            "enroll_token": .string(enrollToken),
            "device_id": .string(deviceId),
        ])
    }

    /// login.cancel {}(作废 daemon 续接槽;服务端会话 TTL 自收口)。
    public static func loginCancelParams() -> JSONValue {
        emptyParams()
    }

    /// login.qr_begin {server, name?, ca?}(可省键缺省即省略;扫码器随 V3-4)。
    public static func loginQrBeginParams(server: String, name: String?, ca: String? = nil) -> JSONValue {
        var obj: [String: JSONValue] = ["server": .string(server)]
        if let name { obj["name"] = .string(name) }
        if let ca { obj["ca"] = .string(ca) }
        return .object(obj)
    }

    /// login.qr_status {token}。
    public static func loginQrStatusParams(token: String) -> JSONValue {
        .object(["token": .string(token)])
    }

    /// approval.respond {session_id, allow}(受信终端弹窗应答)。
    public static func approvalRespondParams(sessionId: String, allow: Bool) -> JSONValue {
        .object([
            "session_id": .string(sessionId),
            "allow": .bool(allow),
        ])
    }

    /// qr.claim {token}(手机侧扫码认领;daemon 持会话 Bearer 代打)。
    public static func qrClaimParams(token: String) -> JSONValue {
        .object(["token": .string(token)])
    }

    /// qr.approve {token, allow}(认领者裁决)。
    public static func qrApproveParams(token: String, allow: Bool) -> JSONValue {
        .object([
            "token": .string(token),
            "allow": .bool(allow),
        ])
    }

    /// kv.get {key}。
    public static func kvGetParams(key: String) -> JSONValue {
        .object(["key": .string(key)])
    }

    /// kv.put {key, value}。
    public static func kvPutParams(key: String, value: String) -> JSONValue {
        .object([
            "key": .string(key),
            "value": .string(value),
        ])
    }

    /// list {device, path}(path 空串 = 根卷)。
    public static func listParams(device: String, path: String) -> JSONValue {
        .object([
            "device": .string(device),
            "path": .string(path),
        ])
    }

    /// stat {device, path}。
    public static func statParams(device: String, path: String) -> JSONValue {
        listParams(device: device, path: path)
    }

    /// transfer.start 路径形态上传 {kind:"upload", files, to, dir, skip, overwrite, cut}。
    public static func transferStartUploadParams(
        files: [String], to: String, dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
    ) -> JSONValue {
        .object([
            "kind": .string("upload"),
            "files": .array(files.map { .string($0) }),
            "to": .string(to),
            "dir": .string(dir),
            "skip": .array(skip.map { .string($0) }),
            "overwrite": .array(overwrite.map { .string($0) }),
            "cut": .bool(cut),
        ])
    }

    /// transfer.start fd 桥形态上传 {kind:"upload", source:"bridge", items, to,
    /// dir, skip, overwrite, cut}(App 经 SourceResolver 按需开 fd,懒传递)。
    public static func transferStartUploadBridgeParams(
        items: [BridgeItem], to: String, dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
    ) -> JSONValue {
        .object([
            "kind": .string("upload"),
            "source": .string("bridge"),
            "items": .array(items.map { item in
                .object([
                    "ref": .string(item.ref),
                    "rel": .string(item.rel),
                    "size": .int(item.size),
                    "mtime": .int(item.mtime),
                ])
            }),
            "to": .string(to),
            "dir": .string(dir),
            "skip": .array(skip.map { .string($0) }),
            "overwrite": .array(overwrite.map { .string($0) }),
            "cut": .bool(cut),
        ])
    }

    /// transfer.start 下载 {kind:"download", device, paths, dir, skip, overwrite, cut}。
    /// dir 收件箱哨兵 "inbox"(安卓平台投影)或绝对路径。bytesTotalHint =
    /// 可选总量提示(daemon R6f:发起端已知精确总量时携,seed_total_floor
    /// 托起传输快照/活动帧分母;nil/≤0 = 不携键,既有 golden 字节面不变)。
    public static func transferStartDownloadParams(
        device: String, paths: [String], dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
        bytesTotalHint: Int64? = nil,
    ) -> JSONValue {
        var params: [String: JSONValue] = [
            "kind": .string("download"),
            "device": .string(device),
            "paths": .array(paths.map { .string($0) }),
            "dir": .string(dir),
            "skip": .array(skip.map { .string($0) }),
            "overwrite": .array(overwrite.map { .string($0) }),
            "cut": .bool(cut),
        ]
        if let hint = bytesTotalHint, hint > 0 {
            params["bytes_total_hint"] = .int(hint)
        }
        return .object(params)
    }

    /// transfer.start 远端调度 {kind:"remote_copy", from, paths, to, dir,
    /// skip, overwrite, cut}(远端 A → 远端 B,数据不经操作端;转发语义,
    /// dir = B 端目标目录,收件箱哨兵 "inbox" 合法——remote_absolute_form
    /// 平台无关预检,v2-P3 T6)。
    public static func transferStartRemoteCopyParams(
        from: String, paths: [String], to: String, dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
    ) -> JSONValue {
        .object([
            "kind": .string("remote_copy"),
            "from": .string(from),
            "paths": .array(paths.map { .string($0) }),
            "to": .string(to),
            "dir": .string(dir),
            "skip": .array(skip.map { .string($0) }),
            "overwrite": .array(overwrite.map { .string($0) }),
            "cut": .bool(cut),
        ])
    }

    /// transfer.start 本机复制 {kind:"local_copy", paths, dir, cut?, skip?,
    /// overwrite?}(M4b 形态;V3-3 返工波 4 §14.2 对齐入 iOS 面:快捷混合
    /// 视图下载的本机源组不再跳过,转本机复制作业)。dir 须为**绝对路径**
    /// (引擎 flow::absolute_form 预检;收件箱哨兵 "inbox" 不合法——iOS
    /// 调用方传 AppModel.recvDir 现值)。skip/overwrite 空集省键(引擎侧
    /// serde skip_serializing_if 同形,golden 逐字节对齐)。
    public static func transferStartLocalCopyParams(
        paths: [String], dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
    ) -> JSONValue {
        var params: [String: JSONValue] = [
            "kind": .string("local_copy"),
            "paths": .array(paths.map { .string($0) }),
            "dir": .string(dir),
            "cut": .bool(cut),
        ]
        if !skip.isEmpty { params["skip"] = .array(skip.map { .string($0) }) }
        if !overwrite.isEmpty { params["overwrite"] = .array(overwrite.map { .string($0) }) }
        return .object(params)
    }

    /// 同机删除 {device, paths, force}(本机删除 device = self device id,
    /// daemon ctrl 对 self 短路 core fs;force = 跳过回收直接永久删)。
    public static func deleteParams(device: String, paths: [String], force: Bool) -> JSONValue {
        .object([
            "device": .string(device),
            "paths": .array(paths.map { .string($0) }),
            "force": .bool(force),
        ])
    }

    /// pause/resume/cancel/wait/reinitiate/clear 共用的 {id} 参数。
    public static func transferIdParams(id: String) -> JSONValue {
        .object(["id": .string(id)])
    }

    /// preview_open {device_id?, path, mtime?, size?}(V4-1 T24):可选键
    /// 缺省即省略(serde skip_serializing_if 逐字节口径,golden 锁退化形
    /// = 仅 path)。本机预览(device_id = nil)走引擎本机臂;远端 handle
    /// 须携 size(浏览条目快照,daemon 侧拒无尺寸)。mtime 在场 = 时变句柄
    /// 键(mtime 缺省 = (path,size) 退化键,daemon handles 同语义);浏览
    /// 条目恒带 mtimeMs,原样透传。
    public static func previewOpenParams(deviceId: String?, path: String, mtimeMs: Int64?, size: Int64?) -> JSONValue {
        var obj: [String: JSONValue] = ["path": .string(path)]
        if let deviceId { obj["device_id"] = .string(deviceId) }
        if let mtimeMs { obj["mtime"] = .int(mtimeMs) }
        if let size { obj["size"] = .int(size) }
        return .object(obj)
    }

    /// preview_close {handle}(幂等;result = {} 剥壳收 Unit)。
    public static func previewCloseParams(handle: String) -> JSONValue {
        .object(["handle": .string(handle)])
    }
}
