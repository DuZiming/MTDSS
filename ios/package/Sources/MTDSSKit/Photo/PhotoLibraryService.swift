/// 照片图库数据面(R5c 方案 A → R7 Ruling P 重定位):照片图库 = **其他
/// 设备可读的特殊来源**(引擎 `/照片图库` 虚拟根的 App 侧数据面)——
/// R5c 的 App 内照片 UI(相册/网格/选择/发送)已随 R7 撤除,本协议保留
/// 数据与导出能力,消费方 = ``PhotoResponder``(0x06/0x07 照片桥应答)。
///
/// **协议化(Ruling E 同款:逻辑归 Kit 可测,绑定归 App)**:Photos 框架
/// 是 iOS-only 系统框架,宿主单测(macOS)不可触碰——协议与应答面全在
/// Kit,`PHPhotoLibrary` 实现只在 App 目标(Photo/PHPhotoLibraryService)。
/// 模型纯 Foundation:
/// - ``PhotoLibraryPermission``:iOS 照片授权四态(restricted 并入 denied
///   ——不可用即出指引面,不区分成因);
/// - ``PhotoAlbum``:相册(最近项目 = `isRecents` 置顶默认档,计数 = 媒体数
///   ——0x06 目录项 children 的数据源);
/// - ``PhotoAsset``:单张照片/视频(原始文件名 + 拍摄时间 + 资源字节数——0x06
///   文件项 name/size/mtime 的数据源;photo_id 引擎面凭据 = `id`);
/// - ``PhotoServeEntry``:0x06 条目的线上形态(编解码钉测)。
import Foundation

/// 照片图库授权态(iOS `PHAuthorizationStatus` 的 Kit 投影)。
public enum PhotoLibraryPermission: Equatable, Sendable {
    /// 未询问(首次进入图库页时才弹系统授权,App 启动不弹)。
    case notDetermined
    /// 拒绝/restricted(合并:均出「前往设置」指引面)。
    case denied
    /// 完整授权。
    case authorized
    /// 受限访问(iOS 14+ limited:仅所选子集——浏览/发送照常,子集内)。
    case limited
}

/// 相册(最近项目 = `isRecents` 恒首的默认档;count = 相册内媒体数,
/// R1#5b 起照片+视频)。
public struct PhotoAlbum: Equatable, Sendable, Identifiable, Hashable {
    public let id: String
    public let name: String
    public let count: Int
    /// 最近项目档(实现方保证排序恒首;assets 面 isRecents 传 nil 即全库)。
    public let isRecents: Bool

    public init(id: String, name: String, count: Int, isRecents: Bool = false) {
        self.id = id
        self.name = name
        self.count = count
        self.isRecents = isRecents
    }
}

/// 单张照片/视频(R1#5b 起照片根含视频;durationSecs = 视频行时长,
/// 图片 0——0x06 面时长仅 >0 在场,对端时长角标即视频判)。
public struct PhotoAsset: Equatable, Sendable, Identifiable, Hashable {
    public let id: String
    /// 原始文件名(如 IMG_1234.HEIC;实现方取资源面原始名,缺省 nil 走回退命名)。
    public let filename: String?
    /// 拍摄时间 epoch 毫秒(0 = 未知;0x06 文件项 mtime_ms 数据源)。
    public let creationDateMs: Int64
    /// 资源字节数(原始文件;不可得为 nil → 0x06 文件项 size 0)。
    public let resourceSize: Int64?
    /// 媒体时长秒(V4-1 T21;PHAsset.duration 在册元数据,图片/未知 0)。
    public let durationSecs: Double
    /// 媒体像素宽/高(V4-1b T10;PHAsset.pixelWidth/Height 在册元数据,
    /// 未知 0 —— 0x06 文件项 width/height 数据源,信息面板分辨率行)。
    public let width: Int
    public let height: Int

    public init(
        id: String, filename: String?, creationDateMs: Int64,
        resourceSize: Int64? = nil, durationSecs: Double = 0,
        width: Int = 0, height: Int = 0
    ) {
        self.id = id
        self.filename = filename
        self.creationDateMs = creationDateMs
        self.resourceSize = resourceSize
        self.durationSecs = durationSecs
        self.width = width
        self.height = height
    }
}

/// 可 seek 直读开错误(V4-1 T10 预览波;`word` = fdpass 0x0D 拒开词面)。
public enum SeekOpenError: Error, Equatable {
    /// 原件未卸载到本机(iCloud 优化项)。UI 语义 =「原件在 iCloud,需先
    /// 下载」(T25 消费);桥上拒开词面恒 `icloud_not_local`(稳定词——
    /// 引擎透传落既有导出回退,词面不破回退链)。
    case icloudNotLocal
    /// seek fd 实际 size ≠ 0x06 声明 size(编辑件渲染面:公开 API 无原件
    /// URL,fullSizeImageURL = 调整后渲染件)。主动拒开让引擎落既有导出
    /// 回退交还**原件**字节——不拒则引擎 size 门 NOT_FOUND 且无回退
    /// (评审 T10 Important #1)。词面 `edited_render_size_mismatch`(稳定)。
    case editedRenderSizeMismatch
    /// 其余不可开(资产缺席/非图片/文件 URL 不可得等);词面仅日志消费。
    case unavailable(String)

    /// 0x0D 拒开 error 词面(iCloud/编辑件形 = 稳定词,其余透传 detail)。
    public var word: String {
        switch self {
        case .icloudNotLocal: return "icloud_not_local"
        case .editedRenderSizeMismatch: return "edited_render_size_mismatch"
        case .unavailable(let detail): return detail
        }
    }
}

/// 照片图库数据源(Kit 协议;App 目标 PHPhotoLibrary 实现,宿主测试注入伪)。
public protocol PhotoLibraryService: Sendable {

    /// 当前授权态(不弹窗;纯查询)。
    func permissionStatus() async -> PhotoLibraryPermission

    /// 请求授权(首次调用弹系统窗;结果 = 请求后的授权态)。
    func requestAccess() async -> PhotoLibraryPermission

    /// 授权/图库变化流(订阅即发当前值;此后实现方在有变化时推送——
    /// 设置页改权限、用户增删照片都算)。
    func permissionChanges() -> AsyncStream<PhotoLibraryPermission>

    /// 相册列表(最近项目恒首;其后用户相册;空 = [])。
    func albums() async throws -> [PhotoAlbum]

    /// 相册内媒体(照片+视频,R1#5b;新→旧;`albumId` = nil 走最近项目缺省档)。
    func assets(albumId: String?) async throws -> [PhotoAsset]

    /// 导出原始字节到目录(保原始 HEIC/JPG/MOV 不转码;文件名 = 发送命名规则,
    /// 批内撞名顺延;返回落盘文件 URL,顺序 = ids 序)。
    func exportAssets(ids: [String], to directory: URL) async throws -> [URL]

    /// 可 seek 只读开(V4-1 T10 预览波):photoId → 本机原始字节文件的
    /// **自有只读 fd**(资产文件 URL 直读,随机读免整件导出;调用方用毕
    /// 即关——SCM_RIGHTS 交付后应答器关本侧,引擎侧副本自主生命周期);
    /// 未卸载到本机的 iCloud 优化项抛 `.icloudNotLocal`(T25 UI「原件在
    /// iCloud,需先下载」提示语义;桥上拒开词面 = `icloud_not_local`,
    /// 引擎侧落既有导出回退)。图片 = fullSizeImageURL,视频 = AVURLAsset
    /// 原流 URL(照片根视频化 R1#5b 后视频行在册即走本臂)。
    func openSeekable(photoId: String) async throws -> Int32

    /// 系统缩略图快径(field r26d 相册卡顿根修):photoId → ≤w 宽 JPEG
    /// 字节,走 PHImageManager 系统缩略图缓存(Photos 自用面,零全尺寸
    /// 解码、零 requestContentEditingInput 渲染)。缺省 nil = 无快径
    /// (实现方未提供 → 调用方落 openSeekable+编码器既有全量路)。
    func thumbData(photoId: String, w: Int) async -> Data?
}

extension PhotoLibraryService {
    /// 快径缺省面:未实现 = nil(既有全量路不变)。
    public func thumbData(photoId: String, w: Int) async -> Data? { nil }
}

/// 导出/列表面命名(R5c 简报钦定:原文件名优先,缺省回退
/// IMG_<yyyyMMddHHmmss UTC>_<序号>.HEIC;纯函数,宿主可测)。序号 = 批内
/// 1 起顺位;批内重名由调用方以 ``uniqueName(_:)`` 顺延收口(R8 终审
/// I-1 起 0x06 列表面与导出面同规:序号 = 批内真实顺位,不再恒 1)。
public enum PhotoAssetNaming {

    /// 第 `index`(1 起)资产的导出文件名。
    public static func displayName(filename: String?, creationDateMs: Int64, index: Int) -> String {
        if let filename, !filename.isEmpty {
            // 路径分隔/盘符冒号净化(ShareQueueStore.sanitizedName 同语言)
            let stripped = filename.split(separator: "/").last.map(String.init) ?? filename
            return stripped
                .replacingOccurrences(of: ":", with: "_")
                .replacingOccurrences(of: "\\", with: "_")
        }
        let stamp = Self.timestamp(creationDateMs)
        return "IMG_\(stamp)_\(index).HEIC"
    }

    /// 批内撞名顺延:`name.ext` → `name (1).ext`、`name (2).ext` …(收件箱
    /// 发布/分享队列同语言——InboxPublisher.nextAvailable、ShareQueue
    /// uniqueInboxPath、PHPhotoLibraryService 导出同格式;纯集合面,宿主
    /// 可测)。0x06 列表面批内收口唯一名,engine rel 面逐条唯一(R8 终审
    /// I-1:相册下载不再因 App 命名撞车硬败)。
    public static func uniqueName(_ base: String, used: inout Set<String>) -> String {
        var candidate = base
        if used.contains(candidate) {
            let ns = base as NSString
            let stem = ns.deletingPathExtension
            let ext = ns.pathExtension
            var n = 1
            repeat {
                candidate = ext.isEmpty ? "\(stem) (\(n))" : "\(stem) (\(n)).\(ext)"
                n += 1
            } while used.contains(candidate)
        }
        used.insert(candidate)
        return candidate
    }

    /// 拍摄时间戳段(yyyyMMddHHmmss;0 = 未知,全零占位——确定性,可测)。
    static func timestamp(_ ms: Int64) -> String {
        guard ms > 0 else { return "00000000000000" }
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyyMMddHHmmss"
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(identifier: "UTC")
        return formatter.string(from: Date(timeIntervalSince1970: Double(ms) / 1000))
    }
}

/// 照片发送链错误(实现方包装为用户文案)。
public struct PhotoSendError: Error {
    public let message: String
    public init(_ message: String) { self.message = message }
}
