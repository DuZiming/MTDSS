package com.mtdss.android.fdpass

import com.mtdss.android.ipc.JVal
import com.mtdss.android.ipc.asBoolean
import com.mtdss.android.ipc.asLong
import com.mtdss.android.ipc.asStringOrNull
import com.mtdss.android.ipc.toCanonicalJson
import com.mtdss.android.ipc.opt
import com.mtdss.android.ipc.req
import java.io.ByteArrayOutputStream

/**
 * fdpass 线格式纯编解码(镜像 crates/ipc/src/fdpass.rs 的线协议注释,
 * 双端实现必须逐字节一致):
 *
 * ```text
 * kind u8 | payload_len u32(大端) | payload(UTF-8 JSON,≤ 64 KiB)
 * ```
 *
 * fd 不进线格式,经 SCM_RIGHTS 控制消息随帧附带(0 或 1 个)——编解码层
 * 只见字节,fd 的收发在 [FdSocketConnection] 传输面。
 *
 * kind 常量(与 fdpass.rs 同表;v2-P3 的 0x02 dest_fd/0x03 dest_commit 已
 * 随收件 fd 桥退役(P4a),值不复用——通道实例纪律改二:源通道 0x01 +
 * 查询通道 0x04/0x05,统一 id 计数器;V3-4 T14 起 +5:照片桥 0x06/0x07
 * (iOS 契约同号)与服务桥 0x08/0x09/0x0A 各立实例,App 侧应答面见
 * serve/ServeResponder、serve/PhotoResponder;V4-1 T8 起 +1:可 seek fd
 * 源桥 0x0D(账本勘误:台账原裁「新通道从 0x0A 起」漏计 V3-4 服务桥
 * 0x08/0x0A 已占,且 0x0B/0x0C 已为缩略图/转码通道预留——seek 源顺延
 * 0x0D),App 侧应答面见 serve/SeekResponder;V4-1 T9 起 +1:缩略图桥
 * 0x0B,App 侧应答面见 serve/ThumbResponder;V4-1 T13 起 +1:转码控制桥
 * 0x0C(预留号落地),App 侧应答面见 serve/RenditionResponder):
 *
 * | 值   | 名             | 方向        | payload                          | fd |
 * |------|----------------|-------------|----------------------------------|----|
 * | 0x01 | source_fd      | App→daemon  | `{request_id}`(拒开:`+ok:false,error?`) | 1/0 |
 * | 0x04 | dest_query     | App→daemon  | `{exists, request_id, size}`(F7) | 0  |
 * | 0x05 | publish_result | App→daemon  | `{error?, ok, request_id}`(P4a)  | 0  |
 * | 0x06 | photo_list     | App→daemon  | `{entries?, error?, ok, request_id, truncated?}`(R7) | 0 |
 * | 0x07 | photo_export   | App→daemon  | `{error?, ok, path?, request_id}`(R7) | 0 |
 * | 0x08 | serve_list     | App→daemon  | `{entries?, error?, ok, request_id, truncated?}`(V3-4 §4.1) | 0 |
 * | 0x09 | serve_export   | App→daemon  | `{error?, ok, path?, request_id}`(V3-4 §4.1) | 0 |
 * | 0x0A | serve_delete   | App→daemon  | `{deleted?, error?, ok, request_id}`(V3-4 §4.1) | 0 |
 * | 0x0B | thumb_data     | App→daemon  | `{error?, ok, path?, request_id}`(V4-1 T9 缩略图应答) | 0 |
 * | 0x0C | rendition_data | App→daemon  | `{error?, index?, ok, path?, request_id}`(V4-1 T13 转码控制应答) | 0 |
 * | 0x0D | seek_fd        | App→daemon  | `{request_id}`(拒开:`{error, ok:false, request_id}`)(V4-1 T8) | 1/0 |
 * | 0x81 | ack            | daemon→App  | `{request_id, ok, error?}`       | 0  |
 *
 * payload 的 JSON 键序:daemon 侧 serde_json 默认 BTreeMap = 字母序,
 * [JVal.toCanonicalJson] 同口径——[encodeFrame] 出的帧与 Rust `json!` 宏
 * 序列化逐字节一致(FdWireTest 钉死样本字节)。
 */
object FdWire {

    /** 0x01 source_fd:App→daemon,上传源 fd(T10 消费;payload `{request_id}` + 1 fd)。 */
    const val KIND_SOURCE_FD: Int = 0x01

    /** 0x04 dest_query:App→daemon,在场查询应答(payload `{exists, request_id, size}`,**无 fd**;设备场 F7——
     * 行在且 size 吻合→ exists,否则 false 让引擎走 FULL)。 */
    const val KIND_DEST_QUERY: Int = 0x04

    /** 0x05 publish_result:App→daemon,发布结果应答(P4a;payload
     *  `{error?, ok, request_id}` 字母序,**无 fd**——App 执行 MediaStore
     *  insert+流拷贝+揭开后回话;ok:false 时 error 携带失败文案)。与 0x04
     *  共用**查询通道**(daemon DestQueries 单 resolver 单计数器,§6.5)。 */
    const val KIND_PUBLISH_RESULT: Int = 0x05

    /** 0x06 photo_list:App→daemon,照片列表应答(R7;请求由 daemon 广播
     *  `fs.photo_list {request_id, path}` 事件触发,App 回 `{entries, ok,
     *  request_id, truncated}`——ok:false + error = 拒答(引擎按根隐藏/
     *  不可用收口)。**照片通道**(0x06/0x07 单实例,daemon PhotoBridge 单
     *  计数器;T14)。 */
    const val KIND_PHOTO_LIST: Int = 0x06

    /** 0x07 photo_export:App→daemon,照片导出应答(R7;App 导出原始字节到
     *  自有临时目录 `{home}/photo-serve/` 后回 `{ok, path, request_id}`;
     *  引擎读发后 unlink,App 侧另有启动清扫;T14)。 */
    const val KIND_PHOTO_EXPORT: Int = 0x07

    /** 0x08 serve_list:App→daemon,服务桥列表应答(V3-4 §4.1;请求由
     *  daemon 广播 `fs.serve_list {request_id, root, sub}` 事件触发,App 回
     *  `{entries, ok, request_id, truncated}`——ok:false + error = 拒答
     *  (该根不可用,桥级不因此判死)。**服务通道**(0x08/0x09/0x0A 单
     *  实例,daemon ServeBridge 单计数器;与照片通道分立,T14)。 */
    const val KIND_SERVE_LIST: Int = 0x08

    /** 0x09 serve_export:App→daemon,服务桥导出应答(V3-4 §4.1;App 导出
     *  原始字节到 `{home}/serve-tmp/` 后回 `{ok, path, request_id}`;引擎
     *  读发后 unlink,App 侧另有启动清扫;T14)。 */
    const val KIND_SERVE_EXPORT: Int = 0x09

    /** 0x0A serve_delete:App→daemon,服务桥删除应答(V3-4 §4.1;App 侧 SAF
     *  **递归整树删除**(deleteDocument,一次调用 = 整树语义)后回
     *  `{deleted, ok, request_id}`——deleted = 目标是否真被删,缺席 = false
     *  (引擎收 NOT_FOUND);T14)。 */
    const val KIND_SERVE_DELETE: Int = 0x0A

    /** 0x0B thumb_data:App→daemon,缩略图应答(V4-1 T9 预览波;请求由
     *  daemon 广播 `fs.request_thumb {request_id, path, w}` 事件触发,path =
     *  完整 vpath,w = 请求宽(引擎已钳制),App 生成 JPEG 字节
     *  (MediaMetadataRetriever 视频抽帧 / BitmapFactory 图片解码含 HEIC,
     *  降采样到 w)落自有临时目录 `{home}/thumb-serve/` 后回
     *  `{ok, path, request_id}`(字母序,**无 fd**——64 KiB payload 装不下
     *  千像素 JPEG,字节走临时件,0x07/0x09 同轨),path = JPEG 落盘绝对
     *  路径,引擎读字节入源端缓存后 unlink(App 侧挂载清扫兜底);拒答 =
     *  无 path 的 refusePayload(引擎按「桥不可用」落既有回退,缩略图缺
     *  位只是降级,不回错误帧)。**thumb 通道单实例**(与 0x01/查询/照片/
     *  服务/seek 通道各立——daemon 侧 ThumbBridge 单 request_id 计数器)。 */
    const val KIND_THUMB_DATA: Int = 0x0B

    /** 0x0C rendition_data:App→daemon,转码控制应答(V4-1 T13 预览波;请求由
     *  daemon 广播 `fs.rendition_open {path, request_id, start_at}` /
     *  `fs.rendition_cancel {request_id, session}` 事件触发,App 经本通道回
     *  三类帧(字母序,**无 fd**——段字节走临时文件,0x0B/0x07/0x09 同轨):
     *  - **open/cancel 回执** [renditionAckPayload] `{ok, request_id}`——管线
     *    受理(cancel 幂等,未知 session 照成);
     *  - **段就绪回告** [renditionSegmentPayload] `{index, ok, path,
     *    request_id}`——request_id = 开启时的 request_id(即 App 侧会话键,
     *    daemon 按 (request_id, index) 记账段文件路径),index 0 = init 段
     *    (T12 段序约定:playlist EXT-X-MAP 面),path = 段文件落盘绝对路径
     *    (`{home}/rendition-serve/{session}/{index}.m4s`,daemon 读面会话
     *    目录前缀校验 fail-closed);引擎按需读已产段(T12「读已产段」语义),
     *    **不删**——重复拉段/重试照读,段文件生命周期 = 会话(cancel 即清,
     *    App 挂载清扫兜底);
     *  - **拒答/管线失败** [refusePayload] `{error, ok:false, request_id}`——
     *    open 待答窗内 = 开启拒绝(daemon 落 unsupported → 查看端回退原流);
     *    此后 = 管线失败标记(已产段照读,新段即 Err 勿烧等待窗)。
     *
     *  **rendition 通道单实例**(与 0x01/查询/照片/服务/seek/thumb 通道各立
     *  ——daemon 侧 RenditionBridge 单 request_id 计数器;通道实例纪律见
     *  FdPassChannel 类注)。 */
    const val KIND_RENDITION_DATA: Int = 0x0C

    /** 0x0D seek_fd:App→daemon,可 seek fd 源应答(V4-1 T8 预览波;请求由
     *  daemon 广播 `fs.request_seek {request_id, path}` 事件触发,path =
     *  完整 vpath——`/照片图库` 前缀 = MediaStore 臂、其余 = SAF 服务桥根),
     *  App 开**可 seek 只读 fd**(MediaStore openFileDescriptor / SAF 只读
     *  句柄)后回 `{request_id}` + 1 fd;**无 fd = 拒开/不可开**(payload
     *  可带 error 词面,daemon 落「导出再读」回退;fd 的 seekable 探测在
     *  daemon 落点)。**seek 通道单实例**(与 0x01/照片/服务通道各立——
     *  daemon 侧 SeekBridge 单 request_id 计数器;账本勘误见类注释表注)。 */
    const val KIND_SEEK_FD: Int = 0x0D

    /** 0x81 ack:daemon→App 应答(payload `{request_id, ok, error?}`)。 */
    const val KIND_ACK: Int = 0x81

    /** 帧头长度:`kind u8 | len u32 BE`。 */
    const val HEADER_LEN: Int = 5

    /** 单帧 payload(JSON)字节上限:8 MiB(镜像 fdpass.rs MAX_PAYLOAD_BYTES)。
     * r70r:华为实机日志实锤——大相册应答 106442B 在 64KiB 旧帽上编帧即抛
     * (「photo 事件处置异常 fs.photo_list: fdpass payload … 超 65536 上限」
     * = 大相册 300s 超时真凶;查询早已成功,回执发不出且异常被 runCatching
     * 吞 = 30s 拒答也不触发)。r65 只抬了引擎侧 8MB 与列表 6MB 预算,本帽
     * 漏改。 */
    const val MAX_PAYLOAD_BYTES: Int = 8 * 1024 * 1024

    /** 整帧编码:帧头(kind + payload 长度大端)+ payload。payload 超 64 KiB 即拒(镜像 write 前置校验)。 */
    fun encodeFrame(kind: Int, payload: JVal): ByteArray {
        val body = payload.toCanonicalJson().toByteArray(Charsets.UTF_8)
        if (body.size > MAX_PAYLOAD_BYTES) {
            throw FdWireException("fdpass payload ${body.size} 字节,超 $MAX_PAYLOAD_BYTES 上限")
        }
        val frame = ByteArray(HEADER_LEN + body.size)
        frame[0] = kind.toByte()
        frame[1] = (body.size ushr 24).toByte()
        frame[2] = (body.size ushr 16).toByte()
        frame[3] = (body.size ushr 8).toByte()
        frame[4] = body.size.toByte()
        body.copyInto(frame, HEADER_LEN)
        return frame
    }

    /** 帧头解析 → (kind, payload 长度);长度超上限抛 [FdWireException](调用方断连)。 */
    fun parseHeader(header: ByteArray): Pair<Int, Int> {
        require(header.size == HEADER_LEN) { "帧头须为 $HEADER_LEN 字节" }
        val kind = header[0].toInt() and 0xFF
        val len = ((header[1].toInt() and 0xFF) shl 24) or
            ((header[2].toInt() and 0xFF) shl 16) or
            ((header[3].toInt() and 0xFF) shl 8) or
            (header[4].toInt() and 0xFF)
        if (len > MAX_PAYLOAD_BYTES) {
            throw FdWireException("fdpass 帧 payload $len 字节,超 $MAX_PAYLOAD_BYTES 上限")
        }
        return kind to len
    }

    /** 0x01 交付形态 payload:`{request_id}`(T10 SourceProvider)。 */
    fun sourceFdPayload(requestId: Long): JVal.Obj = JVal.Obj("request_id" to JVal.num(requestId))

    /** 0x0D 交付形态 payload:`{request_id}`(fd 随帧交付;T8 SeekResponder
     *  ——形同 0x01 交付面,独立 named 助手钉通道)。 */
    fun seekFdPayload(requestId: Long): JVal.Obj = JVal.Obj("request_id" to JVal.num(requestId))

    /** 0x01 拒开形态 payload:`{request_id, ok:false, error}`(daemon 词面收口为「App 拒开源(…)」)。 */
    fun sourceFdRefusePayload(requestId: Long, error: String): JVal.Obj = JVal.Obj(
        "request_id" to JVal.num(requestId),
        "ok" to JVal.bool(false),
        "error" to JVal.str(error),
    )

    /** 0x04 应答 payload:`{exists, request_id, size}`(键序字母序 = daemon serde_json 默认;
     * size 为 App 查到的行尺寸,不在场时恒 0)。 */
    fun destQueryPayload(requestId: Long, exists: Boolean, size: Long): JVal.Obj = JVal.Obj(
        "exists" to JVal.bool(exists),
        "request_id" to JVal.num(requestId),
        "size" to JVal.num(size),
    )

    /** 0x05 publish_result payload:`{error?, ok, request_id}`(键序字母序;daemon
     *  FdBridgeHandler 读 ok(必填)+ error(可选)。ok:true 省略 error 键——
     *  Skipped 亦 ok:true(文件已在场的弃件,daemon 收尾照常,§6.4)。 */
    fun publishResultPayload(requestId: Long, ok: Boolean, error: String? = null): JVal.Obj {
        val entries = linkedMapOf<String, JVal>(
            "ok" to JVal.bool(ok),
            "request_id" to JVal.num(requestId),
        )
        if (error != null) entries["error"] = JVal.str(error)
        return JVal.Obj(entries)
    }

    /** 0x06/0x08 列表应答 payload:`{entries, ok, request_id, truncated}`
     *  (entries 逐项由调用方按桥面契约构造——服务 `{children?, is_dir,
     *  mtime_ms, name, size}` / 照片文件项加 `photo_id`;字母序由
     *  [JVal.toCanonicalJson] 统一;T14)。 */
    fun listReplyPayload(requestId: Long, entries: List<JVal>, truncated: Boolean = false): JVal.Obj = JVal.Obj(
        "entries" to JVal.Arr(entries),
        "ok" to JVal.bool(true),
        "request_id" to JVal.num(requestId),
        "truncated" to JVal.bool(truncated),
    )

    /** 0x07/0x09/0x0B 导出/缩略图应答 payload:`{ok, path, request_id}`
     *  (path = 落盘绝对路径,引擎按需读用——0x07/0x09 按普通文件读取/发送
     *  并在传输终态后 unlink,0x0B 读字节入源端缓存后 unlink;T14/V4-1 T9)。 */
    fun exportReplyPayload(requestId: Long, path: String): JVal.Obj = JVal.Obj(
        "ok" to JVal.bool(true),
        "path" to JVal.str(path),
        "request_id" to JVal.num(requestId),
    )

    /** 0x0A 删除应答 payload:`{deleted, ok, request_id}`(契约两字段钉死
     *  ——缺 deleted 引擎按畸形收口;deleted = 目标是否真被删,缺席 = false
     *  (引擎收 NOT_FOUND);T14)。 */
    fun deleteReplyPayload(requestId: Long, deleted: Boolean): JVal.Obj = JVal.Obj(
        "deleted" to JVal.bool(deleted),
        "ok" to JVal.bool(true),
        "request_id" to JVal.num(requestId),
    )

    /** 0x0C open/cancel 回执 payload:`{ok, request_id}`(键序字母序;拒答
     *  走 [refusePayload] 同通道同会话键;V4-1 T13)。 */
    fun renditionAckPayload(requestId: Long): JVal.Obj = JVal.Obj(
        "ok" to JVal.bool(true),
        "request_id" to JVal.num(requestId),
    )

    /** 0x0C 管线自然完毕 payload(field 修:`{eof, ok, request_id}`——App
     *  转码 EOF 后通知;引擎记会话完毕,此后越界段答段越界,查看端
     *  playlist 据此封 ENDLIST)。 */
    fun renditionEofPayload(requestId: Long): JVal.Obj = JVal.Obj(
        "eof" to JVal.bool(true),
        "ok" to JVal.bool(true),
        "request_id" to JVal.num(requestId),
    )

    /** 0x0C 段就绪回告 payload:`{index, ok, path, request_id}`(键序字母序;
     *  index 0 = init 段(T12 段序约定),path = 段文件落盘绝对路径,引擎读
     *  面按会话目录前缀校验;**不随帧带 fd**(段字节走临时件);V4-1 T13)。 */
    fun renditionSegmentPayload(requestId: Long, index: Int, path: String): JVal.Obj = JVal.Obj(
        "index" to JVal.num(index),
        "ok" to JVal.bool(true),
        "path" to JVal.str(path),
        "request_id" to JVal.num(requestId),
    )

    /** 0x06-0x0B 拒答形态 payload:`{error, ok:false, request_id}`(0x01
     *  拒开同语言;**0x0D 拒开同形**(无 fd = 拒开/不可开,error 词面透传
     *  ——daemon 落导出回退,词面仅日志消费;V4-1 T8);**0x0B 缩略图拒答
     *  同形**(无 path = App 不可解/拒,引擎落既有回退,缩略图缺位只是
     *  降级;V4-1 T9);**0x0C 转码拒答/管线失败同形**(open 待答窗内 =
     *  开启拒绝 → daemon 落 unsupported 回退原流;此后 = 管线失败标记,
     *  已产段照读;V4-1 T13);引擎 Refused 臂 = 单请求失败,桥仍在;T14)。 */
    fun refusePayload(requestId: Long, error: String): JVal.Obj = JVal.Obj(
        "error" to JVal.str(error),
        "ok" to JVal.bool(false),
        "request_id" to JVal.num(requestId),
    )

    /** 0x81 ack payload 解析:`{request_id, ok, error?}`(error 可缺省;解析与键序无关)。 */
    fun parseAck(payload: JVal.Obj): FdAck = FdAck(
        requestId = payload.req("request_id").asLong(),
        ok = payload.req("ok").asBoolean(),
        error = payload.opt("error").asStringOrNull(),
    )
}

/** 0x81 ack 应答(requestId 单调全局,daemon 侧不复用)。 */
data class FdAck(val requestId: Long, val ok: Boolean, val error: String?)

/** fdpass 线协议异常(帧超限/截断/非法 JSON/fd 数异常等;调用方按断连收口)。 */
class FdWireException(message: String) : Exception(message)

/**
 * 字节流式帧解码器(无 IO 状态;测试伪 server 复用)。feed 任意分块,
 * 帧完成即产出;帧头长度超上限抛 [FdWireException](镜像 read_frame 口径)。
 */
class FdWireDecoder {

    /** 半成品缓冲(帧头或 payload 的未完成部分)。 */
    private val partial = ByteArrayOutputStream(64)

    /** 当前期待的阶段:待读帧头(5)→ 待读 payload(len)。 */
    private var expect: Int = FdWire.HEADER_LEN

    /** 当前帧的 kind(帧头读完后有效)。 */
    private var kind: Int = -1

    fun atFrameBoundary(): Boolean = partial.size() == 0

    /** 喂入一段字节;返回本次完成的帧(kind + payload 原始字节,可能空表)。 */
    fun feed(bytes: ByteArray, off: Int = 0, len: Int = bytes.size - off): List<DecodedFrame> {
        var pos = off
        val end = off + len
        val out = mutableListOf<DecodedFrame>()
        while (pos < end) {
            val take = minOf(expect, end - pos)
            partial.write(bytes, pos, take)
            pos += take
            expect -= take
            if (expect > 0) break // 本段字节耗尽,帧未完成
            if (kind < 0) {
                // 帧头齐:切阶段(payload 长度经 FdWire 上限校验)
                val (k, plen) = FdWire.parseHeader(partial.toByteArray())
                kind = k
                expect = plen
                partial.reset()
                if (plen == 0) {
                    out += DecodedFrame(kind, ByteArray(0))
                    kind = -1
                    expect = FdWire.HEADER_LEN
                }
            } else {
                // payload 齐:一帧完成
                out += DecodedFrame(kind, partial.toByteArray())
                partial.reset()
                kind = -1
                expect = FdWire.HEADER_LEN
            }
        }
        return out
    }
}

/** 解码完成的一帧(payload 为原始字节,由调用方按需解析 JSON)。 */
class DecodedFrame(val kind: Int, val payload: ByteArray) {
    override fun equals(other: Any?): Boolean =
        other is DecodedFrame && other.kind == kind && other.payload.contentEquals(payload)

    override fun hashCode(): Int = kind * 31 + payload.contentHashCode()
}
