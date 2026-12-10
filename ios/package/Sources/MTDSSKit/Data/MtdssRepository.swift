/// MtdssRepository — 登录/设备/浏览/传输/任务查询的 async 门面(UI 各屏的
/// 数据源;镜像 android IpcClient 类型化面)。方法名 = 契约 RPC 方法名
/// (Ruling A:hello/status/devices/login.*/list/stat/delete/transfer.*)。实现薄:
/// 每方法一调用一类型化解析。

import Foundation

public struct MtdssRepository: Sendable {
    private let client: IpcClient

    public init(client: IpcClient) {
        self.client = client
    }

    public init(endpoint: any SocketEndpoint) {
        self.client = IpcClient(endpoint: endpoint)
    }

    /// 底层客户端(事件订阅/原始调用/生命周期管理)。
    public var ipc: IpcClient { client }

    /// 服务端推送事件(单消费;多方订阅经 EventHub)。
    public var events: AsyncStream<IpcEvent> { client.events }

    // MARK: 基础

    public func hello() async throws -> HelloResult {
        try HelloResult(await client.send(Ops.hello))
    }

    public func status() async throws -> StatusResult {
        try StatusResult(await client.send(Ops.status))
    }

    /// r50 #1:宿主网络变化通知(NWPathMonitor 桥)——引擎 kick 信令重连
    /// + ctrl 池全量驱逐 + 5s best-effort 等在线;纯通知幂等,结果体
    /// 不消费(错误静默:桥面尽力而为)。
    public func networkChanged() async throws {
        _ = try await client.send(Ops.networkChanged)
    }

    public func devices() async throws -> DevicesResult {
        try DevicesResult(await client.send(Ops.devices))
    }

    // MARK: 登录

    public func loginRequestCode(server: String, email: String, ca: String? = nil) async throws -> LoginRequestCodeResult {
        try LoginRequestCodeResult(await client.send(
            Ops.loginRequestCode,
            params: Contract.loginRequestCodeParams(server: server, email: email, ca: ca),
        ))
    }

    /// login.verify:步进面(ok/approval/limit/…;V3-1 状态机在 LoginModel)。
    public func loginVerify(code: String, email: String, name: String) async throws -> LoginStep {
        try LoginStep(await client.send(
            Ops.loginVerify,
            params: Contract.loginVerifyParams(code: code, email: email, name: name),
        ))
    }

    /// login.submit_code(等待审批面的 6 位审批码直输):步进面。
    public func loginSubmitCode(sessionId: String, code: String) async throws -> LoginStep {
        try LoginStep(await client.send(
            Ops.loginSubmitCode,
            params: Contract.loginSubmitCodeParams(sessionId: sessionId, code: code),
        ))
    }

    /// login.status(审批轮询):步进面。
    public func loginStatus(sessionId: String) async throws -> LoginStep {
        try LoginStep(await client.send(
            Ops.loginStatus,
            params: Contract.loginStatusParams(sessionId: sessionId),
        ))
    }

    /// login.evict(踢选屏动作):步进面(移出腾位后本机即 ok)。
    public func loginEvict(enrollToken: String, deviceId: String) async throws -> LoginStep {
        try LoginStep(await client.send(
            Ops.loginEvict,
            params: Contract.loginEvictParams(enrollToken: enrollToken, deviceId: deviceId),
        ))
    }

    /// login.cancel(作废 daemon 续接槽;幂等空应答)。
    public func loginCancel() async throws {
        _ = try await client.send(Ops.loginCancel, params: Contract.loginCancelParams()).asObject()
    }

    /// login.qr_begin(PC 侧生成扫码登录会话;契约面,V3-4 消费)。
    public func loginQrBegin(server: String, name: String?, ca: String? = nil) async throws -> QrBeginResult {
        try QrBeginResult(await client.send(
            Ops.loginQrBegin,
            params: Contract.loginQrBeginParams(server: server, name: name, ca: ca),
        ))
    }

    /// login.qr_status(PC 侧轮询扫码会话;步进面,契约面,V3-4 消费)。
    public func loginQrStatus(token: String) async throws -> LoginStep {
        try LoginStep(await client.send(
            Ops.loginQrStatus,
            params: Contract.loginQrStatusParams(token: token),
        ))
    }

    /// approval.respond(受信终端审批弹窗应答;幂等空应答)。
    public func approvalRespond(sessionId: String, allow: Bool) async throws {
        _ = try await client.send(
            Ops.approvalRespond,
            params: Contract.approvalRespondParams(sessionId: sessionId, allow: allow),
        ).asObject()
    }

    /// qr.claim(手机侧扫码认领;daemon 持会话 Bearer 代打;死码 typed
    /// not_found/他端认领 contested)。
    public func qrClaim(token: String) async throws -> QrClaimResult {
        try QrClaimResult(await client.send(
            Ops.qrClaim,
            params: Contract.qrClaimParams(token: token),
        ))
    }

    /// qr.approve(手机侧裁决;status 集合 ok|denied|expired|limit)。
    public func qrApprove(token: String, allow: Bool) async throws -> QrApproveResult {
        try QrApproveResult(await client.send(
            Ops.qrApprove,
            params: Contract.qrApproveParams(token: token, allow: allow),
        ))
    }

    /// kv.get(账号键值;未命中 = typed not_found 错误,非空 result)。
    public func kvGet(key: String) async throws -> String {
        let v = try await client.send(Ops.kvGet, params: Contract.kvGetParams(key: key))
        return try v.req("value").asString()
    }

    /// kv.put(账号键值 UPSERT;回执 ok)。
    public func kvPut(key: String, value: String) async throws -> Bool {
        let v = try await client.send(
            Ops.kvPut,
            params: Contract.kvPutParams(key: key, value: value),
        )
        return try v.req("ok").asBool()
    }

    public func loginLogout() async throws {
        _ = try await client.send(Ops.loginLogout).asObject()
    }

    // MARK: 浏览

    public func list(device: String, path: String) async throws -> ListResult {
        try ListResult(await client.send(
            Ops.list,
            params: Contract.listParams(device: device, path: path),
        ))
    }

    public func stat(device: String, path: String) async throws -> StatResult {
        try StatResult(await client.send(
            Ops.stat,
            params: Contract.statParams(device: device, path: path),
        ))
    }

    // MARK: 传输

    public func transferStartUpload(
        files: [String], to: String, dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
    ) async throws -> TransferStartResult {
        try TransferStartResult(await client.send(
            Ops.transferStart,
            params: Contract.transferStartUploadParams(
                files: files, to: to, dir: dir, skip: skip, overwrite: overwrite, cut: cut,
            ),
        ))
    }

    public func transferStartUploadBridge(
        items: [BridgeItem], to: String, dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
    ) async throws -> TransferStartResult {
        try TransferStartResult(await client.send(
            Ops.transferStart,
            params: Contract.transferStartUploadBridgeParams(
                items: items, to: to, dir: dir, skip: skip, overwrite: overwrite, cut: cut,
            ),
        ))
    }

    public func transferStartDownload(
        device: String, paths: [String], dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
        bytesTotalHint: Int64? = nil,
    ) async throws -> TransferStartResult {
        try TransferStartResult(await client.send(
            Ops.transferStart,
            params: Contract.transferStartDownloadParams(
                device: device, paths: paths, dir: dir, skip: skip, overwrite: overwrite,
                cut: cut, bytesTotalHint: bytesTotalHint,
            ),
        ))
    }

    /// 本机复制作业(M4b 形态;V3-3 返工波 4 §14.2 对齐:快捷混合视图
    /// 下载的本机源组经此落收件箱,不再静默跳过)。dir 须为绝对路径
    /// (引擎 flow::absolute_form 预检;哨兵 "inbox" 不合法)。
    public func transferStartLocalCopy(
        paths: [String], dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
    ) async throws -> TransferStartResult {
        try TransferStartResult(await client.send(
            Ops.transferStart,
            params: Contract.transferStartLocalCopyParams(
                paths: paths, dir: dir, skip: skip, overwrite: overwrite, cut: cut,
            ),
        ))
    }

    /// 远端调度 A→B(T6 转发语义;数据不经操作端,daemon 编排两端)。
    public func transferStartRemoteCopy(
        from: String, paths: [String], to: String, dir: String,
        skip: [String] = [], overwrite: [String] = [], cut: Bool = false,
    ) async throws -> TransferStartResult {
        try TransferStartResult(await client.send(
            Ops.transferStart,
            params: Contract.transferStartRemoteCopyParams(
                from: from, paths: paths, to: to, dir: dir, skip: skip, overwrite: overwrite, cut: cut,
            ),
        ))
    }

    /// 同机删除(ctrl 面 self 短路 core fs;iOS 引擎恒永久删,recycled 恒
    /// false)。批不半途弃废:逐条失败随 failed 表回。
    public func delete(device: String, paths: [String], force: Bool) async throws -> DeleteResult {
        try DeleteResult(await client.send(
            Ops.delete,
            params: Contract.deleteParams(device: device, paths: paths, force: force),
        ))
    }

    // MARK: 预览回环(V4-1 T24 平铺缩略图消费)

    /// preview_open:回环句柄开启。device_id 缺省 = 本机源(引擎本机臂);
    /// 远端须携 size(浏览条目快照)。成功 = ``PreviewOpenResult``
    /// (handle/port/token);失败(源打开失败/文件已变更 Stale 等)= 业务
    /// 错误,调用方降级类型图标。
    public func previewOpen(
        deviceId: String?, path: String, mtimeMs: Int64?, size: Int64?,
    ) async throws -> PreviewOpenResult {
        try PreviewOpenResult(await client.send(
            Ops.previewOpen,
            params: Contract.previewOpenParams(deviceId: deviceId, path: path, mtimeMs: mtimeMs, size: size),
        ))
    }

    /// preview_close(幂等;未知/已过期 handle 同样成功)。
    public func previewClose(handle: String) async throws {
        _ = try await client.send(Ops.previewClose, params: Contract.previewCloseParams(handle: handle)).asObject()
    }

    public func transferList() async throws -> TransferListResult {
        try TransferListResult(await client.send(Ops.transferList))
    }

    public func transferPause(id: String) async throws {
        _ = try await client.send(Ops.transferPause, params: Contract.transferIdParams(id: id)).asObject()
    }

    public func transferResume(id: String) async throws {
        _ = try await client.send(Ops.transferResume, params: Contract.transferIdParams(id: id)).asObject()
    }

    public func transferCancel(id: String) async throws {
        _ = try await client.send(Ops.transferCancel, params: Contract.transferIdParams(id: id)).asObject()
    }

    public func transferWait(id: String) async throws -> TransferWaitResult {
        try TransferWaitResult(await client.send(Ops.transferWait, params: Contract.transferIdParams(id: id)))
    }

    public func transferReinitiate(id: String) async throws {
        _ = try await client.send(Ops.transferReinitiate, params: Contract.transferIdParams(id: id)).asObject()
    }

    public func transferClear(id: String) async throws {
        _ = try await client.send(Ops.transferClear, params: Contract.transferIdParams(id: id)).asObject()
    }
}
