/// IpcClient 超级剪切板类型化调用面(V4-2m iOS 波;镜像 android IpcClient
/// clip* 十方法)。薄封装:每方法一调用一类型化解析(信封由 IpcClient 剥,
/// 错误帧转 RpcError)。线格式与 crates/daemon/src/api.rs clipboard_* 臂
/// 对齐,golden crates/ipc/contract/clipboard.* 同源锁定。

import Foundation

extension IpcClient {

    /// clipboard.list {tab, filter, q, offset, limit} → ``ClipPage``。tab =
    /// current|history(缺省 history)、filter = all|text|files(history 页
    /// 生效)、q = 不区分大小写子串(空串 = 不过滤)。条目 = list 页投影:
    /// text 有 4 KiB 预览帽(textTruncated=true),展开全文走 ``clipGet(id:)``;
    /// 分页 total = 过滤后计数(分页不减,offset 越界 = 空窗)。
    public func clipList(
        tab: String, filter: String, q: String, offset: Int64, limit: Int64,
    ) async throws -> ClipPage {
        try ClipPage(await send(
            Ops.clipList,
            params: ClipboardModels.clipListParams(
                tab: tab, filter: filter, q: q, offset: offset, limit: limit,
            ),
        ))
    }

    /// 条目全文(get 臂 text 无预览帽;文件条目整键缺省 = 契约违规,UI 只
    /// 对文字/位图条目启用本臂)。
    public func clipGet(id: String) async throws -> String {
        try await send(Ops.clipGet, params: ClipboardModels.clipIdParams(id: id))
            .req("text").asString()
    }

    /// 条目整取(R3#2;get 臂同帧形 = list 投影超集:text 即全文、
    /// textTruncated 恒 false,文件条目同 list 形):同步写回「按事件 ids
    /// 决策」的取条面——事件载荷 ids 首个直取,免经 current 首条(拉取窗
    /// 内新条目顶位会吞掉目标条目的动作)。未知 id = 业务错 → RpcError
    /// (调用方退回 current 首条兜底);android clipGetEntry 同构。
    public func clipGetEntry(id: String) async throws -> ClipEntry {
        try ClipEntry(await send(Ops.clipGet, params: ClipboardModels.clipIdParams(id: id)))
    }

    /// 条目缩略图(index 落在 thumbs_n 内):成功 = JPEG 原样字节;result 无
    /// jpeg_b64 键或空串 → nil(调用方回退类型图标)。blob 缺席(退役/
    /// 悬空引用)、下标越界、未知 id = daemon 业务错 → RpcError。
    public func clipThumb(id: String, index: Int) async throws -> Data? {
        let v = try await send(Ops.clipThumb, params: ClipboardModels.clipThumbParams(id: id, index: index))
        guard let b64 = try v.optString("jpeg_b64"), !b64.isEmpty else { return nil }
        guard let bytes = Data(base64Encoded: b64) else {
            throw ContractViolationError("jpeg_b64 非法 base64")
        }
        return bytes
    }

    /// 删除条目(墓碑 + 广播 + 清粘贴缓存;幂等,条目不在场恒 ok)。
    public func clipDelete(id: String) async throws {
        _ = try ClipboardModels.parseClipOk(await send(Ops.clipDelete, params: ClipboardModels.clipIdParams(id: id)))
    }

    /// 置顶(「设为最新」:只翻 last_copied_ms 纯换序,不翻卡面归属;不写
    /// 系统剪切板,写入面 = clipboard.copy / 自动同步引擎)。
    public func clipMakeNewest(id: String) async throws {
        _ = try ClipboardModels.parseClipOk(await send(Ops.clipMakeNewest, params: ClipboardModels.clipIdParams(id: id)))
    }

    /// 自动同步开关读(settings 权威,默认关)。
    public func clipSyncGet() async throws -> Bool {
        try ClipboardModels.parseClipSyncEnabled(await send(Ops.clipSyncGet))
    }

    /// 自动同步开关写(落 settings 持久化;引擎逐变更读权威值)。
    public func clipSyncSet(enabled: Bool) async throws {
        _ = try ClipboardModels.parseClipOk(
            await send(Ops.clipSyncSet, params: ClipboardModels.clipSyncSetParams(enabled: enabled)),
        )
    }

    /// 前台自动捕获开关读(settings 权威,**默认开**;R6h 前台捕获第三闸
    /// 的权威源——App 侧缓存经设置面回填,android clipCaptureGet 同构)。
    public func clipCaptureGet() async throws -> Bool {
        try ClipboardModels.parseClipSyncEnabled(await send(Ops.clipCaptureGet))
    }

    /// 前台自动捕获开关写(落 settings 持久化;请求形 = sync_set 同款
    /// {enabled},android clipCaptureSet 复用 builder 同口径)。
    public func clipCaptureSet(enabled: Bool) async throws {
        _ = try ClipboardModels.parseClipOk(
            await send(Ops.clipCaptureSet, params: ClipboardModels.clipSyncSetParams(enabled: enabled)),
        )
    }

    /// 前台文字捕获入库(id = sha256(text) 同文折叠,见 ``textEntryId(_:)``;
    /// 空串 = 参数错,超帽 = 业务错拒收不截断——调用方先行钳制)。
    public func clipCaptureText(text: String) async throws {
        _ = try ClipboardModels.parseClipOk(
            await send(Ops.clipCaptureText, params: ClipboardModels.clipCaptureTextParams(text: text)),
        )
    }
}
