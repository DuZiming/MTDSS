package com.mtdss.android.ipc

/**
 * IPC 契约面:op 常量 + 类型化请求构造 + 应答/事件解析模型。
 * 字段与 crates/ipc/contract 目录下 *.json 对齐(单一真源,ContractGoldenTest
 * 全量锁定;daemon 侧对照 crates/daemon/src/api.rs)。
 *
 * 请求参数构造**不关心键序**——IpcClient 序列化时统一按字母序规范写出
 * (serde_json 字节口径);应答解析同样与键序无关。
 */
@JvmInline
value class Op(val method: String)

/** RPC 方法名与事件方法名常量(线协议字符串)。 */
object Ops {
    const val HELLO = "hello"
    const val STATUS = "status"
    const val DEVICES = "devices"
    const val LOGIN_REQUEST_CODE = "login.request_code"
    const val LOGIN_VERIFY = "login.verify"
    const val LOGIN_SUBMIT_CODE = "login.submit_code"
    const val LOGIN_STATUS = "login.status"
    const val LOGIN_EVICT = "login.evict"
    const val LOGIN_CANCEL = "login.cancel"
    const val LOGIN_QR_BEGIN = "login.qr_begin"
    const val LOGIN_QR_STATUS = "login.qr_status"
    const val LOGIN_LOGOUT = "login.logout"
    const val APPROVAL_RESPOND = "approval.respond"
    const val QR_CLAIM = "qr.claim"
    const val QR_APPROVE = "qr.approve"
    const val KV_GET = "kv.get"
    const val KV_PUT = "kv.put"
    const val LIST = "list"
    const val STAT = "stat"
    const val DELETE = "delete"
    const val TRANSFER_START = "transfer.start"
    const val TRANSFER_LIST = "transfer.list"
    const val TRANSFER_PAUSE = "transfer.pause"
    const val TRANSFER_RESUME = "transfer.resume"
    const val TRANSFER_CANCEL = "transfer.cancel"
    const val TRANSFER_WAIT = "transfer.wait"
    const val TRANSFER_REINITIATE = "transfer.reinitiate"
    const val TRANSFER_CLEAR = "transfer.clear"
    /** r58:宿主网络变化通知(纯通知面:引擎 kick 信令重连 + ctrl 池全量
     * 驱逐 + 5s best-effort 等在线;无参幂等)。 */
    const val NETWORK_CHANGED = "network.changed"

    /** 预览回环句柄开启(V4-1 T4 契约,T22 平铺缩略图消费):{device_id?,
     * path, mtime?, size?} → {handle, port, token}——文件标识换短时回环
     * 句柄(同键再开 = 引用计数同一 handle),port/token = daemon 惰性起的
     * 127.0.0.1 预览口凭据(仅本机进程可达;远端 handle 须携 size 快照,
     * daemon 侧拒绝无尺寸的 Range 数学)。 */
    const val PREVIEW_OPEN = "preview_open"

    /** 预览回环句柄关闭 {handle} → {}(幂等;T22 离场收口面:未知/已过期
     * handle 同样成功,App 侧不探测差异)。 */
    const val PREVIEW_CLOSE = "preview_close"

    const val EVENT_LOGIN = "event.login"
    const val EVENT_DEVICES = "event.devices"
    const val EVENT_ONLINE = "event.online"
    const val EVENT_TRANSFER = "event.transfer"
    const val EVENT_NOTIFY = "event.notify"
    const val EVENT_APPROVAL = "event.approval"
    const val EVENT_DEVICE_EVICTED = "event.device_evicted"
    const val EVENT_DEVICES_CHANGED = "event.devices_changed"
    /** 账号数据变更通告(V3-3 spec §7;params {key} = 变更 KV 键,
     * 客户端凭 key 重拉全量,favorites 消费面)。 */
    const val EVENT_DATA_CHANGED = "event.data_changed"
    /** 超级剪切板历史变更通告(V4-2 spec §5;params {ids} = 变更条目 id
     * 集。移动端本波无剪切板 UI,但内嵌 daemon 已被动接收/合并历史
     * (spec §1#15),事件解析为契约面;UI 消费随移动端波实装)。 */
    const val EVENT_CLIPBOARD_CHANGED = "event.clipboard_changed"

    /** 服务桥列表请求帧(daemon → App;V3-4 §4.1 安卓服务桥,root =
     * roots.set 注册的 bridge 根 vpath、sub = 根下子路径(""=根自身),
     * ServeResponder 经 fdpass 0x08 应答;消费面 T14)。 */
    const val EVENT_SERVE_LIST = "fs.serve_list"
    /** 服务桥导出请求帧(daemon → App;V3-4 §4.1,App 导出原始字节到
     * `{home}/serve-tmp/` 后经 fdpass 0x09 回路径;消费面 T14)。 */
    const val EVENT_SERVE_EXPORT = "fs.serve_export"
    /** 服务桥删除请求帧(daemon → App;V3-4 §4.1,App 侧 SAF 递归整树删
     * (一次调用)后经 fdpass 0x0A 回 `{deleted, ok}`;消费面 T14)。 */
    const val EVENT_SERVE_DELETE = "fs.serve_delete"

    /** 照片桥列表请求帧(daemon → App;R7/V3-4 §4.3,path = 虚拟子路径
     * ("" = 根 = 相册列表,相册名 = 相册内照片),App 经 fdpass 0x06 应答;
     * 消费面 T14 PhotoResponder)。 */
    const val EVENT_PHOTO_LIST = "fs.photo_list"
    /** 照片桥导出请求帧(daemon → App;R7/V3-4 §4.3,App 导出原始字节到
     * `{home}/photo-serve/` 后经 fdpass 0x07 回路径;消费面 T14)。 */
    const val EVENT_PHOTO_EXPORT = "fs.photo_export"

    /** 可 seek fd 源请求帧(daemon → App;V4-1 T8 预览波,path = 完整
     * vpath——`/照片图库` 前缀 = MediaStore 臂、其余 = SAF 服务桥根),
     * App 开可 seek 只读 fd 后经 fdpass 0x0D 回(无 fd = 拒开 → daemon
     * 落「导出再读」回退);消费面 SeekResponder。 */
    const val EVENT_REQUEST_SEEK = "fs.request_seek"

    /** 缩略图请求帧(daemon → App;V4-1 T9 预览波,path = 完整 vpath(分
     * 流同 [EVENT_REQUEST_SEEK])、w = 请求宽(daemon 已钳制),App 生成
     * JPEG 降采样到 w 落 `{home}/thumb-serve/` 后经 fdpass 0x0B 回路径
     * (拒答 → daemon 落既有回退);消费面 ThumbResponder。 */
    const val EVENT_REQUEST_THUMB = "fs.request_thumb"

    /** 转码会话开启请求帧(daemon → App;V4-1 T13 预览波,path = 完整
     * vpath(分流同 [EVENT_REQUEST_SEEK])、start_at = 起点毫秒(0 = 从头;
     * seek = 「起点段」重开会话的原料,App 侧就近关键帧落地),App 起检
     * 管线后经 fdpass 0x0C 回回执 `{ok, request_id}` 并逐段回告
     * `{index, ok, path, request_id}`(拒答 = `{error, ok:false}` → daemon
     * 落 unsupported 回退原流);消费面 RenditionResponder。 */
    const val EVENT_RENDITION_OPEN = "fs.rendition_open"

    /** 转码会话取消请求帧(daemon → App;V4-1 T13,request_id = 本次请求
     * 键、session = 开启时的 request_id(App 侧会话键),App 停管线 + 清
     * 段目录后经 fdpass 0x0C 回 `{ok, request_id}`(未知 session 幂等照
     * 成);消费面 RenditionResponder。 */
    const val EVENT_RENDITION_CANCEL = "fs.rendition_cancel"

    /** 授权根热注册(daemon api.rs roots_set;V3-4 §4.1——整单替换授权根
     * 集并即时生效,空数组 = 恢复直通;消费面 T14 RootsSync)。 */
    const val ROOTS_SET = "roots.set"

    // ── 超级剪切板客户端面(V4-2m 移动端波;daemon api.rs clipboard.* 八臂)──
    // 条目模型/参数构造/解析面在 com.mtdss.android.clipboard.ClipboardModels
    // (模型不膨胀 Contract.kt);事件面 event.clipboard_changed 已在册,
    // golden 目录 crates/ipc/contract/clipboard.* 同源。

    /** 历史列表 {tab, filter, q, offset, limit} → {entries:[…], total}(tab
     * = current|history;filter = all|text|files;limit 缺省 60 帽 200)。
     * 条目 = list 页投影:text 有 4 KiB 预览帽,展开全文走 [CLIP_GET]。 */
    const val CLIP_LIST = "clipboard.list"

    /** 条目全文 {id} → 条目 JSON(text 完整无预览帽;文件条目整键缺省)。 */
    const val CLIP_GET = "clipboard.get"

    /** 缩略图 {id, index} → {jpeg_b64}(下标须 < thumbs_n;blob 缺席/越界
     * /未知 id = 业务错,UI 回退类型图标)。 */
    const val CLIP_THUMB = "clipboard.thumb"

    /** 删除 {id} → {ok:true}(墓碑 + 广播;条目不在场也录墓碑,幂等恒 ok)。 */
    const val CLIP_DELETE = "clipboard.delete"

    /** 置顶 {id} → {ok:true}(「设为最新」:只翻 last_copied_ms,不翻
     * last_device——R4s 卡面归属不动;不写系统剪切板,R1 拆分)。 */
    const val CLIP_MAKE_NEWEST = "clipboard.make_newest"

    /** 自动同步开关读 {} → {enabled}(settings 权威,默认关;newest 变更
     * 边沿触发自动写系统剪切板)。 */
    const val CLIP_SYNC_GET = "clipboard.sync_get"

    /** 自动同步开关写 {enabled} → {ok:true}(落 settings 持久化)。 */
    const val CLIP_SYNC_SET = "clipboard.sync_set"

    /** 前台文字捕获入库 {text} → {ok:true}(v4p2m 移动端捕获面:id =
     * sha256(text) 同文折叠;空串 -32602,超帽业务错拒收不截断)。 */
    const val CLIP_CAPTURE_TEXT = "clipboard.capture_text"
    const val CLIP_CAPTURE_GET = "clipboard.capture_get"
    const val CLIP_CAPTURE_SET = "clipboard.capture_set"
}

// ── 数据模型(字段名与 golden 契约一一对应)────────────────────────────────

/** 本机设备摘要(hello/status 的 device 投影;未登录 → device 整体为 null)。 */
data class DeviceSummary(val deviceId: String, val name: String?)

/**
 * 设备目录条目(devices / event.devices;name/platform 可空;created_at
 * 旧 daemon 缺省 null——三端可选容忍,V3-3 返工 R1)。
 *
 * @property createdAt Unix 秒,服务端目录既有列;终端加入顺序 = 64 色色板
 * 取色序的排序键(spec §13.4;旧 daemon 缺省 null)。
 */
data class DirectoryDevice(
    val deviceId: String,
    val name: String?,
    val platform: String?,
    val online: Boolean,
    val createdAt: Long? = null,
)

data class HelloResult(val version: String, val loggedIn: Boolean, val device: DeviceSummary?)

data class StatusResult(
    val loggedIn: Boolean,
    val online: Boolean,
    val server: String?,
    val recvDir: String?,
    val device: DeviceSummary?,
)

data class DevicesResult(val devices: List<DirectoryDevice>, val stale: Boolean)

data class LoginRequestCodeResult(val code: String)

/**
 * 登录步进(daemon step_json 的 status 判别面;login.verify / login.submit_code /
 * login.status / login.evict / login.qr_status 五 op 共用,字段名与 golden
 * 一字对齐)。ok = 收口(会话已落盘;name 为终端名,续接 op 用槽内候选名,
 * 缺席为 null)。
 */
sealed interface LoginStep {
    data class Ok(val deviceId: String, val name: String?) : LoginStep

    /** 扫码轮询面(等待扫码确认;V3-4 消费,本任务仅契约绑定)。 */
    data class Pending(val expiresAt: Long?) : LoginStep

    /** 审批挂起(受信终端弹窗或 6 位码直输;expiresAt = 到期秒)。 */
    data class Approval(val sessionId: String, val expiresAt: Long?) : LoginStep

    /** 配额超额(踢选屏:消费单次 enroll_token 移出所选设备)。 */
    data class Limit(val enrollToken: String, val devices: List<DirectoryDevice>) : LoginStep

    /** 轮询终态:被拒 / 超时(服务端 TTL 收口)。 */
    data object Denied : LoginStep
    data object Expired : LoginStep
}

/** login.qr_begin 投影(daemon 拼 https://www.mtdss.top/qr?t=<token>,120s TTL;
 * 扫码器 UI 随 V3-4 落,本任务仅契约绑定)。 */
data class QrBeginResult(val qrUrl: String, val token: String, val expiresAt: Long)

/** kv.get 投影(未命中为 typed not_found 错误面,非空 result)。 */
data class KvGetResult(val value: String)

/** kv.put 投影(UPSERT 成功回执)。 */
data class KvPutResult(val ok: Boolean)

/** qr.claim 投影(候选面拍平,确认弹层数据源;daemon 持会话 Bearer 代打)。 */
data class QrClaimResult(
    val candidateName: String,
    val candidatePlatform: String,
    val expiresAt: Long,
)

/** qr.approve 投影(status 集合 ok|denied|expired|limit;limit 为防御面——
 * 配额超额收口在 PC 侧 qr_status 轮询,本 op 恒不投影 limit)。 */
data class QrApproveResult(val status: String)

/** 远端目录条目(list / stat)。children = 目录直接子项数(v2-P5 T5b 增量
 * 可选面:仅目录项携带,文件项/未知缺省 null——proto3 optional 线上语义;
 * 全量计数含 dotfiles,显示过滤归 UI 侧)。durationSecs = 媒体时长秒
 * (V4-1 T21 增量可选面:未知(≤0)**整键缺省** → null,UI 时长角标有则
 * 显无则不显,桌面 FsEntry.duration_secs 同语义)。 */
data class DirEntry(
    val name: String,
    val path: String,
    val size: Long,
    val mtimeMs: Long,
    val isDir: Boolean,
    val children: Long? = null,
    val durationSecs: Double? = null,
    /** r62 #6:信息面板三时间(引擎 list 已发;iOS r24 #5 同源,缺省 0 = 不显)。 */
    val ctimeMs: Long = 0,
    val atimeMs: Long = 0,
    /** V4-1b T10:媒体像素宽/高(增量可选面:>0 双键在册才非 null,信息
     *  面板分辨率行;桌面扫描/旧对端恒 null = 不显)。 */
    val width: Int? = null,
    val height: Int? = null,
)

data class ListResult(val entries: List<DirEntry>, val truncated: Boolean)

data class StatResult(val entry: DirEntry)

/**
 * preview_open 投影(V4-1 T22 消费):handle = 短时回环句柄(引用计数,
 * preview_close 归零即停);port/token = daemon 惰性起的 127.0.0.1 预览口
 * 凭据——缩略图 GET `http://127.0.0.1:{port}/f/{handle}/thumb?w=…&t={token}`
 * (查询令牌与 Bearer 双缝等价,T20 面;仅本机进程可达)。
 */
data class PreviewOpenResult(
    val handle: String,
    val port: Long,
    val token: String,
)

/** `delete` 批内单条失败(字段与 daemon 序列化逐字对齐;code 为 FsError 稳定
 * 错误码串,如 NOT_FOUND / PERMISSION_DENIED / INTERNAL;iOS Contract 同构)。 */
data class DeleteFailure(val path: String, val code: String, val message: String)

/**
 * `delete` 响应:成功数 / 是否走了回收 / 逐条失败表(批不半途弃废)。引擎
 * 恒永久删(android/ios 无回收设施,core fs 收口 force=true,recycled 恒
 * false;桌面才有回收语义;iOS Contract 同构)。
 */
data class DeleteResult(val deleted: Long, val recycled: Boolean, val failed: List<DeleteFailure>)

/** fd 桥上传条目元数据(transfer.start 的 upload-bridge 形态,T4 协议:
 * ref = App 侧 SourceResolver 引用;rel = 目标相对路径;size/mtime = 预扫元数据)。 */
data class BridgeItem(val ref: String, val rel: String, val size: Long, val mtime: Long)

/**
 * roots.set 单根注册描述(V3-4 §4.1;daemon api.rs need_root_specs 逐字段
 * 对齐):name = 对端列表显示名;path = 根(bridge = 合成 vpath);source =
 * "fs"(真实本机路径)| "bridge"(App 应答式合成 vpath);visible = 对端
 * 根列表可见性(false = 隐藏根:路由照常,列表不出现)。安卓侧恒 bridge +
 * visible=true(收件箱 + 授权根,见 serve/rootsSpecs)。
 */
data class RootSpec(val name: String, val path: String, val source: String, val visible: Boolean)

data class TransferStartResult(val jobId: String)

/** 传输作业快照(transfer.list 条目;实时进度事件见 [TransferProgress])。 */
data class TransferJob(
    val id: String,
    val kind: String,
    val name: String,
    val state: String,
    val filesDone: Long,
    val filesTotal: Long,
    val bytesDone: Long,
    val bytesTotal: Long,
    val speedBps: Long,
    val skipped: Long,
    val relay: Boolean,
    /**
     * 传输相位(R3#1;daemon jobs.rs emit_locked/api.rs job_json 携带):
     * false = 源端准备窗(排队/打洞/扫描/哈希,首字节未达)——running 态
     * 副题显「准备中」;true = 字节在途。缺字段 = true(旧 daemon 帧向后
     * 兼容,维持现行为)。
     */
    val transferring: Boolean = true,
    val src: String?,
    val dst: String?,
    val error: String?,
)

data class TransferListResult(val jobs: List<TransferJob>)

data class TransferWaitResult(
    val state: String,
    val error: String?,
    val filesDone: Long,
    val filesTotal: Long,
    val bytesTotal: Long,
    val skipped: Long,
)

/** event.transfer 的进度参数面(与 TransferJob 同字段族,无 name/src/dst)。 */
data class TransferProgress(
    val id: String,
    val kind: String,
    val state: String,
    val filesDone: Long,
    val filesTotal: Long,
    val bytesDone: Long,
    val bytesTotal: Long,
    val speedBps: Long,
    val skipped: Long,
    val relay: Boolean,
    /** 传输相位(R3#1;见 [TransferJob.transferring],缺字段 = true 兼容)。 */
    val transferring: Boolean = true,
    val error: String?,
)

/** 类型化事件(event.* 九枚;未知方法 → null,消费方跳过保持前向兼容)。 */
sealed interface MtdssEvent {
    data class Login(val loggedIn: Boolean) : MtdssEvent
    data class Online(val online: Boolean) : MtdssEvent
    data class Devices(val devices: List<DirectoryDevice>) : MtdssEvent
    data class Transfer(val progress: TransferProgress) : MtdssEvent
    data class Notify(val title: String, val body: String) : MtdssEvent

    /** 登录审批请求(受信终端弹窗:候选设备名/平台 + 6 位审批码)。 */
    data class Approval(
        val sessionId: String,
        val candidateName: String,
        val candidatePlatform: String?,
        val code: String,
        val expiresAt: Long?,
    ) : MtdssEvent

    /** 本设备已被移除(params 恒空对象;清会话回登录态)。 */
    data object DeviceEvicted : MtdssEvent

    /** 设备表增删通告(daemon 随后自刷快照广播 event.devices)。 */
    data object DevicesChanged : MtdssEvent

    /** 账号 KV 变更通告(key = 变更键,客户端凭 key 重拉全量;V3-3)。 */
    data class DataChanged(val key: String) : MtdssEvent

    /** 超级剪切板历史变更(ids = 变更条目 id 集;V4-2 移动端波 UI 前的
     * 契约解析面,daemon 被动接收照发)。 */
    data class ClipboardChanged(val ids: List<String>) : MtdssEvent

    companion object {
        fun parse(frame: EventFrame): MtdssEvent? = when (frame.method) {
            Ops.EVENT_LOGIN -> Login(frame.params.req("logged_in").asBoolean())
            Ops.EVENT_ONLINE -> Online(frame.params.req("online").asBoolean())
            Ops.EVENT_DEVICES -> Devices(frame.params.req("devices").asArray().map { Contract.parseDirectoryDevice(it) })
            Ops.EVENT_TRANSFER -> Transfer(Contract.parseTransferProgress(frame.params))
            Ops.EVENT_NOTIFY -> Notify(
                title = frame.params.req("title").asString(),
                body = frame.params.req("body").asString(),
            )
            Ops.EVENT_APPROVAL -> Approval(
                sessionId = frame.params.req("session_id").asString(),
                candidateName = frame.params.req("candidate_name").asString(),
                candidatePlatform = frame.params.opt("candidate_platform").asStringOrNull(),
                code = frame.params.req("code").asString(),
                expiresAt = frame.params.opt("expires_at").asLongOrNull(),
            )
            Ops.EVENT_DEVICE_EVICTED -> DeviceEvicted
            Ops.EVENT_DEVICES_CHANGED -> DevicesChanged
            Ops.EVENT_DATA_CHANGED -> DataChanged(frame.params.req("key").asString())
            Ops.EVENT_CLIPBOARD_CHANGED -> ClipboardChanged(
                frame.params.req("ids").asArray().map { it.asString() },
            )
            else -> null
        }
    }
}

/**
 * 类型化请求参数构造 + 应答解析(纯函数,无 IO)。
 * 每个请求形态一个 builder,应答按 result 值解析(信封由 IpcClient 剥)。
 */
object Contract {

    fun emptyParams(): JVal.Obj = JVal.Obj()

    /** login.request_code {server, email, ca?}(ca = 自签 CA 证书路径,空则键省略)。 */
    fun loginRequestCodeParams(server: String, email: String, ca: String? = null): JVal.Obj {
        val entries = linkedMapOf<String, JVal>(
            "server" to JVal.str(server),
            "email" to JVal.str(email),
        )
        if (ca != null) entries["ca"] = JVal.str(ca)
        return JVal.Obj(entries)
    }

    /** login.verify {code, email, name}。 */
    fun loginVerifyParams(code: String, email: String, name: String): JVal.Obj = JVal.Obj(
        "code" to JVal.str(code),
        "email" to JVal.str(email),
        "name" to JVal.str(name),
    )

    /** login.submit_code {session_id, code}(等待审批面的 6 位码直输)。 */
    fun loginSubmitCodeParams(sessionId: String, code: String): JVal.Obj = JVal.Obj(
        "session_id" to JVal.str(sessionId),
        "code" to JVal.str(code),
    )

    /** login.status {session_id}(审批轮询)。 */
    fun loginStatusParams(sessionId: String): JVal.Obj = JVal.Obj(
        "session_id" to JVal.str(sessionId),
    )

    /** login.evict {enroll_token, device_id}(踢选屏动作)。 */
    fun loginEvictParams(enrollToken: String, deviceId: String): JVal.Obj = JVal.Obj(
        "enroll_token" to JVal.str(enrollToken),
        "device_id" to JVal.str(deviceId),
    )

    /** login.qr_begin {server, name?, ca?}(可省键缺省即省略;扫码器随 V3-4)。 */
    fun loginQrBeginParams(server: String, name: String?, ca: String? = null): JVal.Obj {
        val entries = linkedMapOf<String, JVal>("server" to JVal.str(server))
        if (name != null) entries["name"] = JVal.str(name)
        if (ca != null) entries["ca"] = JVal.str(ca)
        return JVal.Obj(entries)
    }

    /** login.qr_status {token}。 */
    fun loginQrStatusParams(token: String): JVal.Obj = JVal.Obj(
        "token" to JVal.str(token),
    )

    /** approval.respond {session_id, allow}(受信终端弹窗应答)。 */
    fun approvalRespondParams(sessionId: String, allow: Boolean): JVal.Obj = JVal.Obj(
        "session_id" to JVal.str(sessionId),
        "allow" to JVal.bool(allow),
    )

    /** kv.get {key}。 */
    fun kvGetParams(key: String): JVal.Obj = JVal.Obj(
        "key" to JVal.str(key),
    )

    /** kv.put {key, value}。 */
    fun kvPutParams(key: String, value: String): JVal.Obj = JVal.Obj(
        "key" to JVal.str(key),
        "value" to JVal.str(value),
    )

    /** qr.claim {token}(手机侧扫码认领;daemon 持会话 Bearer 代打)。 */
    fun qrClaimParams(token: String): JVal.Obj = JVal.Obj(
        "token" to JVal.str(token),
    )

    /** qr.approve {token, allow}(认领者裁决)。 */
    fun qrApproveParams(token: String, allow: Boolean): JVal.Obj = JVal.Obj(
        "token" to JVal.str(token),
        "allow" to JVal.bool(allow),
    )

    /** list {device, path}(path 空串 = 根卷)。 */
    fun listParams(device: String, path: String): JVal.Obj = JVal.Obj(
        "device" to JVal.str(device),
        "path" to JVal.str(path),
    )

    /** stat {device, path}。 */
    fun statParams(device: String, path: String): JVal.Obj = JVal.Obj(
        "device" to JVal.str(device),
        "path" to JVal.str(path),
    )

    /** 同机删除 {device, paths, force}(本机删除 device = self device id,
     * daemon ctrl 对 self 短路 core fs;force = 跳过回收直接永久删;iOS
     * Contract.deleteParams 同构)。 */
    fun deleteParams(device: String, paths: List<String>, force: Boolean): JVal.Obj = JVal.Obj(
        "device" to JVal.str(device),
        "paths" to JVal.Arr(paths.map { JVal.str(it) }),
        "force" to JVal.bool(force),
    )

    /** transfer.start 路径形态上传 {kind:"upload", files, to, dir, skip, overwrite, cut}。 */
    fun transferStartUploadParams(
        files: List<String>,
        to: String,
        dir: String,
        skip: List<String>,
        overwrite: List<String>,
        cut: Boolean,
    ): JVal.Obj = JVal.Obj(
        "kind" to JVal.str("upload"),
        "files" to JVal.Arr(files.map { JVal.str(it) }),
        "to" to JVal.str(to),
        "dir" to JVal.str(dir),
        "skip" to JVal.Arr(skip.map { JVal.str(it) }),
        "overwrite" to JVal.Arr(overwrite.map { JVal.str(it) }),
        "cut" to JVal.bool(cut),
    )

    /**
     * transfer.start fd 桥形态上传 {kind:"upload", source:"bridge", items, to,
     * dir, skip, overwrite, cut}(T4:App 经 SourceResolver 按需开 fd,懒传递)。
     */
    fun transferStartUploadBridgeParams(
        items: List<BridgeItem>,
        to: String,
        dir: String,
        skip: List<String>,
        overwrite: List<String>,
        cut: Boolean,
    ): JVal.Obj = JVal.Obj(
        "kind" to JVal.str("upload"),
        "source" to JVal.str("bridge"),
        "items" to JVal.Arr(
            items.map { item ->
                JVal.Obj(
                    "ref" to JVal.str(item.ref),
                    "rel" to JVal.str(item.rel),
                    "size" to JVal.num(item.size),
                    "mtime" to JVal.num(item.mtime),
                )
            },
        ),
        "to" to JVal.str(to),
        "dir" to JVal.str(dir),
        "skip" to JVal.Arr(skip.map { JVal.str(it) }),
        "overwrite" to JVal.Arr(overwrite.map { JVal.str(it) }),
        "cut" to JVal.bool(cut),
    )

    /** transfer.start 下载 {kind:"download", device, paths, dir, skip, overwrite, cut}。
     * dir 收件箱哨兵 "inbox"(T6)或绝对路径。 */
    fun transferStartDownloadParams(
        device: String,
        paths: List<String>,
        dir: String,
        skip: List<String>,
        overwrite: List<String>,
        cut: Boolean,
        /** R6f:发起端已知精确总量(移动端剪切板保存按条目大小表)——
         * daemon seed_total_floor 托进度分母(PC R4k 同修的移动端泛化)。 */
        bytesTotalHint: Long? = null,
    ): JVal.Obj = JVal.Obj(
        "kind" to JVal.str("download"),
        "device" to JVal.str(device),
        "paths" to JVal.Arr(paths.map { JVal.str(it) }),
        "dir" to JVal.str(dir),
        "skip" to JVal.Arr(skip.map { JVal.str(it) }),
        "overwrite" to JVal.Arr(overwrite.map { JVal.str(it) }),
        "cut" to JVal.bool(cut),
        // 缺席不携键(golden 帧零漂移——旧调用方字节不变;hint 命名键只对
        // 新调用方在场)
    ).let { obj ->
        if (bytesTotalHint != null && bytesTotalHint > 0) {
            JVal.Obj(LinkedHashMap<String, JVal>(obj.entries).apply {
                put("bytes_total_hint", JVal.num(bytesTotalHint))
            })
        } else obj
    }

    /** transfer.start 调度直传 {kind:"remote_copy", from, paths, to, dir,
     * skip, overwrite, cut}(转发 = 远端 A → 远端 B,数据不经操作端;dir =
     * B 端落点,iOS SendService.forward 同口径 = 收件箱哨兵)。 */
    fun transferStartRemoteCopyParams(
        from: String,
        paths: List<String>,
        to: String,
        dir: String,
        skip: List<String> = emptyList(),
        overwrite: List<String> = emptyList(),
        cut: Boolean = false,
    ): JVal.Obj = JVal.Obj(
        "kind" to JVal.str("remote_copy"),
        "from" to JVal.str(from),
        "paths" to JVal.Arr(paths.map { JVal.str(it) }),
        "to" to JVal.str(to),
        "dir" to JVal.str(dir),
        "skip" to JVal.Arr(skip.map { JVal.str(it) }),
        "overwrite" to JVal.Arr(overwrite.map { JVal.str(it) }),
        "cut" to JVal.bool(cut),
    )

    /** roots.set {roots:[{name,path,source,visible}]}(V3-4 §4.1 热注册;
     * 空数组 = 清回默认直通,daemon api.rs need_root_specs 同形)。 */
    fun rootsSetParams(specs: List<RootSpec>): JVal.Obj = JVal.Obj(
        "roots" to JVal.Arr(
            specs.map { s ->
                JVal.Obj(
                    "name" to JVal.str(s.name),
                    "path" to JVal.str(s.path),
                    "source" to JVal.str(s.source),
                    "visible" to JVal.bool(s.visible),
                )
            },
        ),
    )

    /**
     * transfer.start 本机复制 {kind:"local_copy", paths, dir, cut}(M4b 形态;
     * V3-4 T10 快捷树本机源组下载,iOS transferStartLocalCopyParams 同构)。
     * dir 须为**绝对路径**(引擎 flow::absolute_form 预检;收件箱哨兵
     * "inbox" 不合法——调用方传收件箱绝对路径);skip/overwrite 空集省键
     * (引擎侧 serde skip_serializing_if 同形,golden 逐字节对齐)。
     */
    fun transferStartLocalCopyParams(
        paths: List<String>,
        dir: String,
        cut: Boolean = false,
    ): JVal.Obj = JVal.Obj(
        "kind" to JVal.str("local_copy"),
        "paths" to JVal.Arr(paths.map { JVal.str(it) }),
        "dir" to JVal.str(dir),
        "cut" to JVal.bool(cut),
    )

    /** pause/resume/cancel/wait/reinitiate/clear 共用的 {id} 参数。 */
    fun transferIdParams(id: String): JVal.Obj = JVal.Obj("id" to JVal.str(id))

    /**
     * preview_open {device_id?, path, mtime?, size?}(V4-1 T22):可选键
     * 缺省即省略(serde skip_serializing_if 逐字节口径,golden 锁退化形
     * = 仅 path)。本机预览(device_id = null/self)走本机源;远端 handle
     * 须携 size(浏览条目快照,daemon 侧拒无尺寸)。mtime 在场 = 时变句柄
     * 键(mtime 缺省 = (path,size) 退化键,daemon handles 同语义);浏览
     * 条目恒带 mtimeMs,原样透传。
     */
    fun previewOpenParams(deviceId: String?, path: String, mtimeMs: Long?, size: Long?): JVal.Obj {
        val entries = linkedMapOf<String, JVal>()
        if (deviceId != null) entries["device_id"] = JVal.str(deviceId)
        entries["path"] = JVal.str(path)
        if (mtimeMs != null) entries["mtime"] = JVal.num(mtimeMs)
        if (size != null) entries["size"] = JVal.num(size)
        return JVal.Obj(entries)
    }

    /** preview_close {handle}(幂等;result = {} 剥壳收 Unit)。 */
    fun previewCloseParams(handle: String): JVal.Obj = JVal.Obj(
        "handle" to JVal.str(handle),
    )

    // ── 应答解析(输入 = 信封剥壳后的 result 值;与键序无关)────────────────

    fun parseHello(v: JVal): HelloResult = HelloResult(
        version = v.req("version").asString(),
        loggedIn = v.req("logged_in").asBoolean(),
        device = parseDeviceSummary(v.opt("device")),
    )

    fun parseStatus(v: JVal): StatusResult = StatusResult(
        loggedIn = v.req("logged_in").asBoolean(),
        online = v.req("online").asBoolean(),
        server = v.opt("server").asStringOrNull(),
        recvDir = v.opt("recv_dir").asStringOrNull(),
        device = parseDeviceSummary(v.opt("device")),
    )

    fun parseDevices(v: JVal): DevicesResult = DevicesResult(
        devices = v.req("devices").asArray().map(::parseDirectoryDevice),
        stale = v.req("stale").asBoolean(),
    )

    /** request_code 应答:`{code}`(dev 回显门开,预填)或 `{}`(产线邮件
     * 直投,无回显;final review C1 容缺省)——code 容缺省为空串,调用方以
     * 空 = 不自动预填(spec §3.6「有则填」)。 */
    fun parseLoginRequestCode(v: JVal): LoginRequestCodeResult =
        LoginRequestCodeResult(code = v.opt("code").asStringOrNull() ?: "")

    /** 登录步进判别(status 键路由;未知值/字段缺失即契约违规,不猜)。 */
    fun parseLoginStep(v: JVal): LoginStep = when (val status = v.req("status").asString()) {
        "ok" -> LoginStep.Ok(
            deviceId = v.req("device_id").asString(),
            name = v.opt("name").asStringOrNull(),
        )
        "pending" -> LoginStep.Pending(expiresAt = v.opt("expires_at").asLongOrNull())
        "approval" -> LoginStep.Approval(
            sessionId = v.req("session_id").asString(),
            expiresAt = v.opt("expires_at").asLongOrNull(),
        )
        "limit" -> LoginStep.Limit(
            enrollToken = v.req("enroll_token").asString(),
            devices = v.req("devices").asArray().map(::parseDirectoryDevice),
        )
        "denied" -> LoginStep.Denied
        "expired" -> LoginStep.Expired
        else -> throw ContractViolationException("未知登录步进 status: $status")
    }

    fun parseLoginQrBegin(v: JVal): QrBeginResult = QrBeginResult(
        qrUrl = v.req("qr_url").asString(),
        token = v.req("token").asString(),
        expiresAt = v.req("expires_at").asLong(),
    )

    fun parseKvGet(v: JVal): KvGetResult = KvGetResult(value = v.req("value").asString())

    fun parseKvPut(v: JVal): KvPutResult = KvPutResult(ok = v.req("ok").asBoolean())

    fun parseQrClaim(v: JVal): QrClaimResult = QrClaimResult(
        candidateName = v.req("candidate_name").asString(),
        candidatePlatform = v.req("candidate_platform").asString(),
        expiresAt = v.req("expires_at").asLong(),
    )

    fun parseQrApprove(v: JVal): QrApproveResult = QrApproveResult(status = v.req("status").asString())

    fun parseList(v: JVal): ListResult = ListResult(
        entries = v.req("entries").asArray().map(::parseDirEntry),
        truncated = v.req("truncated").asBoolean(),
    )

    fun parseStat(v: JVal): StatResult = StatResult(entry = parseDirEntry(v.req("entry")))

    fun parseDelete(v: JVal): DeleteResult = DeleteResult(
        deleted = v.req("deleted").asLong(),
        recycled = v.req("recycled").asBoolean(),
        failed = v.req("failed").asArray().map { f ->
            DeleteFailure(
                path = f.req("path").asString(),
                code = f.req("code").asString(),
                message = f.req("message").asString(),
            )
        },
    )

    fun parseTransferStart(v: JVal): TransferStartResult =
        TransferStartResult(jobId = v.req("job_id").asString())

    fun parseTransferList(v: JVal): TransferListResult =
        TransferListResult(jobs = v.req("jobs").asArray().map(::parseTransferJob))

    fun parseTransferWait(v: JVal): TransferWaitResult = TransferWaitResult(
        state = v.req("state").asString(),
        error = v.opt("error").asStringOrNull(),
        filesDone = v.req("files_done").asLong(),
        filesTotal = v.req("files_total").asLong(),
        bytesTotal = v.req("bytes_total").asLong(),
        skipped = v.req("skipped").asLong(),
    )

    /** preview_open {handle, port, token}(V4-1 T22)。 */
    fun parsePreviewOpen(v: JVal): PreviewOpenResult = PreviewOpenResult(
        handle = v.req("handle").asString(),
        port = v.req("port").asLong(),
        token = v.req("token").asString(),
    )

    // ── 私有共用投影 ──────────────────────────────────────────────────────

    /** hello/status 的 device 投影:null / Null 字面量 → null(未登录面)。 */
    private fun parseDeviceSummary(v: JVal?): DeviceSummary? {
        if (v == null || v is JVal.Null) return null
        return DeviceSummary(
            deviceId = v.req("device_id").asString(),
            name = v.opt("name").asStringOrNull(),
        )
    }

    internal fun parseDirectoryDevice(v: JVal): DirectoryDevice = DirectoryDevice(
        deviceId = v.req("device_id").asString(),
        name = v.opt("name").asStringOrNull(),
        platform = v.opt("platform").asStringOrNull(),
        online = v.req("online").asBoolean(),
        createdAt = v.opt("created_at").asLongOrNull(),
    )

    private fun parseDirEntry(v: JVal): DirEntry = DirEntry(
        name = v.req("name").asString(),
        path = v.req("path").asString(),
        size = v.req("size").asLong(),
        mtimeMs = v.req("mtime_ms").asLong(),
        isDir = v.req("is_dir").asBoolean(),
        children = v.opt("children").asLongOrNull(),
        durationSecs = v.opt("duration_secs").asDoubleOrNull(),
        ctimeMs = v.opt("ctime_ms").asLongOrNull() ?: 0,
        atimeMs = v.opt("atime_ms").asLongOrNull() ?: 0,
        width = v.opt("width").asLongOrNull()?.toInt(),
        height = v.opt("height").asLongOrNull()?.toInt(),
    )

    internal fun parseTransferJob(v: JVal): TransferJob = TransferJob(
        id = v.req("id").asString(),
        kind = v.req("kind").asString(),
        name = v.req("name").asString(),
        state = v.req("state").asString(),
        filesDone = v.req("files_done").asLong(),
        filesTotal = v.req("files_total").asLong(),
        bytesDone = v.req("bytes_done").asLong(),
        bytesTotal = v.req("bytes_total").asLong(),
        speedBps = v.req("speed_bps").asLong(),
        skipped = v.req("skipped").asLong(),
        relay = v.req("relay").asBoolean(),
        // R3#1:旧 daemon 帧无此键(缺 = true 维持现行为;持久历史行 false 兜底)
        transferring = v.opt("transferring").asBooleanOrNull() ?: true,
        src = v.opt("src").asStringOrNull(),
        dst = v.opt("dst").asStringOrNull(),
        error = v.opt("error").asStringOrNull(),
    )

    internal fun parseTransferProgress(v: JVal): TransferProgress = TransferProgress(
        id = v.req("id").asString(),
        kind = v.req("kind").asString(),
        state = v.req("state").asString(),
        filesDone = v.req("files_done").asLong(),
        filesTotal = v.req("files_total").asLong(),
        bytesDone = v.req("bytes_done").asLong(),
        bytesTotal = v.req("bytes_total").asLong(),
        speedBps = v.req("speed_bps").asLong(),
        skipped = v.req("skipped").asLong(),
        relay = v.req("relay").asBoolean(),
        // R3#1:同 parseTransferJob(缺 = true 兼容)
        transferring = v.opt("transferring").asBooleanOrNull() ?: true,
        error = v.opt("error").asStringOrNull(),
    )
}
