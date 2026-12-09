package com.mtdss.android.clipboard

import com.mtdss.android.ipc.ContractViolationException
import com.mtdss.android.ipc.JVal
import com.mtdss.android.ipc.asArray
import com.mtdss.android.ipc.asBoolean
import com.mtdss.android.ipc.asLong
import com.mtdss.android.ipc.asLongOrNull
import com.mtdss.android.ipc.asString
import com.mtdss.android.ipc.asStringOrNull
import com.mtdss.android.ipc.opt
import com.mtdss.android.ipc.req

/**
 * 超级剪切板类型化契约面(V4-2m 移动端波):条目模型 + 请求参数构造 + 应答
 * 解析。线格式与 crates/daemon/src/api.rs 的 clipboard_* 臂逐字段对齐
 * (crates/ipc/contract/clipboard.* golden 目录同源锁定;Kotlin 侧
 * ClipboardModelsTest 解析矩阵 + ContractGoldenTest 目录登记)。
 *
 * 纯 JVM(零 android.* 依赖):实机/JVM 单测同一份实现;解析风格与
 * Contract.parse 同炉——必填键 req(缺即契约违规)、可选键 opt(缺席 =
 * 默认),与键序无关。op 常量仍在 Contract.Ops(模型不膨胀 Contract.kt)。
 */

/** 条目类型([label] = 无障碍朗读中文短词)。 */
sealed interface ClipKind {
    val label: String

    /** 文字条目([chars] = UTF-16 码元数,daemon capture 同口径)。 */
    data class Text(val chars: Int) : ClipKind {
        override val label: String get() = "文字"
    }

    /** 文件条目([count] = 清单条数(≤64 帽);截断披露见 [ClipEntry.truncatedTotal])。 */
    data class Files(val count: Int) : ClipKind {
        override val label: String get() = "文件"
    }

    /** 位图条目(缩略图逐张经 clipboard.thumb 取,张数见 [ClipEntry.thumbsN])。 */
    data object Image : ClipKind {
        override val label: String get() = "图片"
    }
}

/**
 * 条目内单文件(daemon R4n 投影四键):[path] 可空(远端 meta 合成面
 * 「不可得」口径,size 恒 0);[isDir] 由 daemon 侧尾分隔符推得。
 */
data class ClipFile(
    val name: String,
    val size: Long,
    val path: String?,
    val isDir: Boolean,
)

/**
 * 历史条目(daemon clipboard_entry_list_json 投影;list 页 text 有 4 KiB
 * 预览帽,展开全文经 clipboard.get 取)。
 *
 * @property text 文字/位图条目的文本(文件条目整键缺省 → null);list 页
 *            超帽被截(见 [textTruncated]),get 臂完整无帽。
 * @property textTruncated list 页预览帽截断标记(仅截断时在册,缺席 = false)。
 * @property truncatedTotal 文件清单截断披露(仅截断时在册,缺席 = null;值恒 ≥ 帽+1)。
 * @property originDevice 来源设备 id(路径坐标系,不可变,spec §1#10)。
 * @property lastDevice 最近持有设备 id(current 页叠堆分组键:每 last_device
 *            取最新一张 = 一卡;置顶 make_newest 不翻本键,R4s)。
 * @property lastCopiedMs 最近复制时刻(Unix 毫秒;列表排序键,降序)。
 * @property thumbsN 缩略图张数(位图/文件条目可 > 0)。
 */
data class ClipEntry(
    val id: String,
    val kind: ClipKind,
    val text: String?,
    val textTruncated: Boolean,
    val files: List<ClipFile>,
    val totalSize: Long,
    val truncatedTotal: Int?,
    val originDevice: String,
    val lastDevice: String,
    val lastCopiedMs: Long,
    val thumbsN: Int,
)

/** clipboard.list 分页([total] = 过滤后全量计数,分页不减;越界 = 空窗)。 */
data class ClipPage(
    val entries: List<ClipEntry>,
    val total: Long,
)

/**
 * 剪切板参数构造 + 应答解析(纯函数,无 IO;职责镜像 Contract,剪切板面
 * 独立成包)。
 */
object ClipboardModels {

    // ── 请求参数构造(键序无关,IpcClient 序列化统一按字母序规范写出)──────

    /**
     * clipboard.list {tab, filter, q, offset, limit}:tab = current|history
     * (缺省 history)、filter = all|text|files(缺省 all,history 页生效)、
     * q = 不区分大小写子串(空串 = 不过滤)、limit = 页长(daemon 缺省 60
     * 帽 200,超出钳到帽)。
     */
    fun clipListParams(tab: String, filter: String, q: String, offset: Long, limit: Long): JVal.Obj =
        JVal.Obj(
            "tab" to JVal.str(tab),
            "filter" to JVal.str(filter),
            "q" to JVal.str(q),
            "offset" to JVal.num(offset),
            "limit" to JVal.num(limit),
        )

    /** clipboard.get / delete / make_newest 共用的 {id} 参数。 */
    fun clipIdParams(id: String): JVal.Obj = JVal.Obj("id" to JVal.str(id))

    /** clipboard.thumb {id, index}([index] = 缩略图下标,0 起,须 < thumbs_n)。 */
    fun clipThumbParams(id: String, index: Int): JVal.Obj = JVal.Obj(
        "id" to JVal.str(id),
        "index" to JVal.num(index),
    )

    /** clipboard.sync_set {enabled}(自动同步 = newest 变更自动写系统剪切板)。 */
    fun clipSyncSetParams(enabled: Boolean): JVal.Obj = JVal.Obj(
        "enabled" to JVal.bool(enabled),
    )

    /** clipboard.capture_text {text}(空串 = daemon -32602,调用方先行拦截)。 */
    fun clipCaptureTextParams(text: String): JVal.Obj = JVal.Obj(
        "text" to JVal.str(text),
    )

    // ── 应答解析(输入 = 信封剥壳后的 result 值;与键序无关)────────────────

    /** {ok:true} 回执(delete / make_newest / sync_set / capture_text 四臂同形)。 */
    fun parseClipOk(v: JVal) {
        v.req("ok").asBoolean()
    }

    /** clipboard.sync_get {enabled}(settings 权威,默认关)。 */
    fun parseClipSyncEnabled(v: JVal): Boolean = v.req("enabled").asBoolean()

    /** clipboard.list {entries, total}(条目 = list 页投影,见 [parseClipEntry])。 */
    fun parseClipPage(v: JVal): ClipPage = ClipPage(
        entries = v.req("entries").asArray().map(::parseClipEntry),
        total = v.req("total").asLong(),
    )

    /**
     * 条目投影(kind 判别:未知字面即契约违规不猜;text_truncated 仅截断时
     * 在册恒 true、truncated_total 仅文件清单截断时在册、text 仅非文件条目
     * 在册——缺席即默认,与 Contract.parse 容错口径同炉)。
     */
    fun parseClipEntry(v: JVal): ClipEntry {
        val files = v.req("files").asArray().map(::parseClipFile)
        val kind: ClipKind = when (val k = v.req("kind").asString()) {
            "text" -> ClipKind.Text(chars = v.req("chars").asLong().toInt())
            "files" -> ClipKind.Files(count = files.size)
            "image" -> ClipKind.Image
            else -> throw ContractViolationException("未知剪切板条目 kind: $k")
        }
        return ClipEntry(
            id = v.req("id").asString(),
            kind = kind,
            text = v.opt("text").asStringOrNull(),
            textTruncated = (v.opt("text_truncated") as? JVal.Bool)?.v ?: false,
            files = files,
            totalSize = v.req("total_size").asLong(),
            truncatedTotal = v.opt("truncated_total").asLongOrNull()?.toInt(),
            originDevice = v.req("origin_device").asString(),
            lastDevice = v.req("last_device").asString(),
            lastCopiedMs = v.req("last_copied_ms").asLong(),
            thumbsN = v.req("thumbs_n").asLong().toInt(),
        )
    }

    // ── 私有共用投影 ──────────────────────────────────────────────────────

    /** 条目内单文件(path 键恒在可 null,缺席同容 null)。 */
    private fun parseClipFile(v: JVal): ClipFile = ClipFile(
        name = v.req("name").asString(),
        size = v.req("size").asLong(),
        path = v.opt("path").asStringOrNull(),
        isDir = v.req("is_dir").asBoolean(),
    )
}
