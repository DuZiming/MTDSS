/// 分享 URL 手递面数据导入(R2#3):iOS 26 相册流主形 = **文件 URL 手递**
/// (``ShareDisplayName`` 探针面同证:loadItem 回 URL,末段即原名)。该形态
/// 下 url 类型的「文件表示」是 URL 本身的序列化(bookmark/path 数据,~1KB
/// 壳),不是引用文件的字节——旧装载面把 url 类型也喂 loadFileRepresentation,
/// 视频即发壳(收件名对[探针取的同一 URL]而内容 ~1KB)。本面承担两件事:
/// - **装载类型定序**(稳定三档):具体媒体/文件类先行(其文件表示即真
///   字节)→ url 手递类次之(走引用文件拷贝臂,绝不喂 file representation)
///   → 文本垫底。旧装载面的比较器 `sorted { lhs, _ in !isText }` 只看 lhs
///   恒真的非严格弱序,序不定,url 类可排首;
/// - **引用文件字节落位**(保真拷贝):只拷手递 URL **引用的文件**,
///   缺失/目录/零字节引用一律拒(壳拒发——装载失败计数呈现,不静默落壳)。
/// 纯 Foundation + UniformTypeIdentifiers,宿主可测。
import Foundation
import UniformTypeIdentifiers

public enum ShareFileImport {

    /// 装载类型序(filter 拼接,保 provider 注册面内的相对次序——探针
    /// probeOrderedIdentifiers 同法):非 url 非 text(具体媒体/文件)→
    /// url 手递 → 文本。
    public static func orderedIdentifiers(_ identifiers: [String]) -> [String] {
        func isURL(_ s: String) -> Bool { Self.isURLIdentifier(s) }
        func isText(_ s: String) -> Bool { UTType(s)?.conforms(to: .text) ?? false }
        return identifiers.filter { !isURL($0) && !isText($0) }
            + identifiers.filter(isURL)
            + identifiers.filter(isText)
    }

    /// url 手递类型判定(装载分发:命中者走引用文件拷贝臂)。
    public static func isURLIdentifier(_ identifier: String) -> Bool {
        UTType(identifier)?.conforms(to: .url) ?? false
    }

    /// 引用文件字节落位:源必须存在且非常目录;拷贝后尺寸 >0(零字节 =
    /// 引用已失效/空壳,拒——dest 不留残件)。安全作用域进出(跨进程手递
    /// URL 可能带 scope;不可启 = 照常直读,Photos tmp 面即此形)。返回
    /// 落地尺寸(字节;调用方据实声明,两步暂存的 declared==actual 守卫
    /// 才有真锚)。
    public static func copyReferencedFile(
        from source: URL, to dest: URL, fileManager: FileManager = .default,
    ) throws -> Int64 {
        var isDir: ObjCBool = false
        guard fileManager.fileExists(atPath: source.path, isDirectory: &isDir),
            !isDir.boolValue
        else {
            throw ShareQueueError.staleReference(name: source.lastPathComponent)
        }
        let scoped = source.startAccessingSecurityScopedResource()
        defer {
            if scoped { source.stopAccessingSecurityScopedResource() }
        }
        if fileManager.fileExists(atPath: dest.path) {
            try fileManager.removeItem(at: dest)
        }
        try fileManager.copyItem(at: source, to: dest)
        let attrs = try fileManager.attributesOfItem(atPath: dest.path)
        let size = (attrs[.size] as? NSNumber)?.int64Value ?? 0
        guard size > 0 else {
            try? fileManager.removeItem(at: dest)
            throw ShareQueueError.staleReference(name: source.lastPathComponent)
        }
        return size
    }
}
