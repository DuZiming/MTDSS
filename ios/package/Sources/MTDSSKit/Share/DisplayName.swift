/// 分享件展示名取名链(R5/J2 四道;R1#5a 重排):① 相册源 PHAsset 原名
/// (originalFilename)→ ② suggestedName(非空且非纯扩展名)→ ③ 载入件
/// 落地名(file representation 落地 URL 的 lastPathComponent)→ ④ 兜底
/// 「分享文件.ext」(保留,前置三道后应不可达)。
///
/// R1#5a 重排依据(用户实机:iOS 26 相册经 Synshu 分享,收件名变「文稿」
/// 无扩展):相册流 suggestedName 已不再是「常空」——iOS 26 给的是**泛化
/// 标签**(「文稿」,无点无扩展),旧链 ①「在场即必胜」让泛化名压过真名;
/// 而探针命中的 PHAssetResource/originalFilename 是源文件权威原名(IMG_xxx
/// .HEIC/.MOV,安卓侧 OpenableColumns.DISPLAY_NAME 同权威)→ 提为第一道。
/// 探针未命中(非相册源,返回 nil)时链序不变:suggested → 落地名 → 兜底,
/// 纯文件分享既有命名面零变化。
///
/// 用户 R5 实机旧案:相册流 suggestedName 空,旧实现只认 suggestedName 一道
/// ——落地名与 asset 原名两道真实名源未用。扩展名不丢不改:①②③ 所得缺
/// 扩展时按落地类型补(唯一允许的「改名」);已有扩展(无论异同)原样保
/// ——「分享文件.jpg」形只在 ④ 兜底出现。
///
/// 净化与追加语义与 R10 旧 displayName 逐字同锚(sanitizedName;ext 异名
/// 追加不剥不改),仅取名源扩为四道。
import Foundation

public enum ShareDisplayName {

    /// 取名链求解(fallbackExt = 落地类型首选扩展名,可空;nil/空则 ④ 回
    /// 「分享文件」不带扩展)。
    public static func resolve(
        suggested: String?, loadedName: String?, assetName: String?, fallbackExt: String?,
    ) -> String {
        let ext = (fallbackExt ?? "").lowercased()
        func accept(_ raw: String, pureExtGated: Bool) -> String? {
            let base = ShareQueueStore.sanitizedName(raw)
            if base.isEmpty { return nil }
            // ② 级特规:纯扩展名(如「jpg」「.jpg」)不算名,下沉
            if pureExtGated && isPureExtension(base, ext: fallbackExt) { return nil }
            // 扩展名不丢不改:已有扩展(无论异同)原样保;缺扩展按落地类型补
            let baseExt = (base as NSString).pathExtension.lowercased()
            return (ext.isEmpty || baseExt == ext) ? base : "\(base).\(ext)"
        }
        if let a = assetName, let v = accept(a, pureExtGated: false) { return v }
        if let s = suggested, let v = accept(s, pureExtGated: true) { return v }
        if let l = loadedName, let v = accept(l, pureExtGated: false) { return v }
        return ext.isEmpty ? "分享文件" : "分享文件.\(ext)"
    }

    /// 纯扩展名判定(suggested 面专用):无中缀点且(去前导点后)与落地扩展
    /// 名同字面(如 suggested「jpg」+ jpg);落地扩展名不可知时恒 false
    /// (无从比对,不冤枉真名)。
    static func isPureExtension(_ name: String, ext: String?) -> Bool {
        guard let ext, !ext.isEmpty else { return false }
        var trimmed = name
        if trimmed.hasPrefix(".") { trimmed = String(trimmed.dropFirst()) }
        if trimmed.contains(".") { return false }
        return trimmed.lowercased() == ext.lowercased()
    }

    /// item 手递对象的原名提取(R1#5a;纯面宿主可测):相册流 loadItem 除
    /// PHAsset 形外常回**文件 URL**(iOS 26 相册流主形——原文件即 URL 末段
    /// IMG_1234.HEIC,零解码快路)或路径字符串。无扩展的末段 = 目录/泛化占
    /// 位,不算名(nil,链下沉——真文件名必带扩展)。
    public static func itemFilename(_ item: Any) -> String? {
        let path: String?
        if let url = item as? URL {
            path = url.path
        } else if let string = item as? String {
            path = string
        } else {
            path = nil
        }
        guard let path else { return nil }
        let name = (path as NSString).lastPathComponent
        return (name as NSString).pathExtension.isEmpty ? nil : name
    }
}
