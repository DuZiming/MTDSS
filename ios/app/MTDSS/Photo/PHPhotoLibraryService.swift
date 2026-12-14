/// 照片图库 Photos 框架绑定(R5c 数据面 → R7 Ruling P 重定位:照片库 =
/// 其他设备可读来源;Kit ``PhotoLibraryService`` 协议的 App 目标实现——
/// Photos 为 iOS-only 系统框架,Kit/宿主测试不触碰本文件,LocalNotifier
/// 先案同款。R5c 的 App 内照片 UI 已撤,消费方 = Kit PhotoResponder
/// 0x06/0x07 照片桥应答):
/// - **权限**:`PHPhotoLibrary.authorizationStatus(for: .readWrite)` 查询
///   (对端浏览+下载要读资产 → readWrite 档;limited = 子集照常);请求
///   只在设置页「照片图库权限」段发起(App 启动不弹)。restricted 并入
///   denied(不可用同出指引面)。
/// - **相册**:最近项目(smartAlbumUserLibrary)恒首(标题钉「最近项目」
///   中文,与全 App 语言一致)+ 用户相册(albumRegular,系统本地化名);
///   计数 = 相册内媒体数(照片+视频谓词,R1#5b)。
/// - **资产**:照片+视频(R1#5b:旧 mediaType == image 谓词把视频全滤掉
///   ——PC/安卓照片浏览本就视频化[时长角标/缩略图/点播渲染],iOS 是唯一
///   缺口),新→旧;原始文件名走 `asset.value(forKey: "filename")` KVC
///   (简报钦定口径;视频同为 IMG_/VID_xxx.MOV 真名);资源字节数走
///   `PHAssetResource` KVC "fileSize"(0x06 文件项 size,声明值面)。
/// - **导出**:`PHAssetResourceManager.writeData` 落**原始字节**(HEIC/JPG
///   不转码;iCloud 资产放行网络拉取)——文件名 = ``PhotoAssetNaming``
///   (Kit 纯函数),批内撞名 ` (n)` 顺延。
/// - **可 seek 直读**(V4-1 T10,协议内):requestContentEditingInput 资产
///   文件 URL → open(2) 只读 fd(iCloud 未卸载 = 快败 `.icloudNotLocal`,
///   不静默全量拉);消费方 = Kit SeekResponder 0x0D seek 源桥应答。
/// - **缩略图**(App 面扩展,协议外):PHImageManager 同步请求出方图,
///   NSCache 缓存;网格 Cell 直接消费本类,不入 Kit 面。

import AVFoundation
import MTDSSKit
import Photos
import UIKit

/// **@MainActor 裁定**:PhotoKit 拉取(PHAsset/PHAssetCollection fetch)在
/// iOS 26 sim 的**非主线程实挂**(实证:同帧同型 fetch 主线程 10 资产在列/
/// 后台线程永不返回)——实现面整体主线程化;重活(PHAssetResourceManager
/// 写盘/PHImageManager 缩略图)本就走自有队列,await 挂起不占主线程。
@MainActor
final class PHPhotoLibraryService: PhotoLibraryService, @unchecked Sendable {

    static let shared = PHPhotoLibraryService()

    // MARK: 权限

    func permissionStatus() async -> PhotoLibraryPermission {
        Self.map(PHPhotoLibrary.authorizationStatus(for: .readWrite))
    }

    func requestAccess() async -> PhotoLibraryPermission {
        Self.map(await PHPhotoLibrary.requestAuthorization(for: .readWrite))
    }

    private static func map(_ status: PHAuthorizationStatus) -> PhotoLibraryPermission {
        switch status {
        case .notDetermined: .notDetermined
        case .restricted, .denied: .denied
        case .authorized: .authorized
        case .limited: .limited
        @unknown default: .denied
        }
    }

    /// 授权/图库变化流:PHPhotoLibraryChangeObserver 桥接(授权状态与照片
    /// 增删都触发 photoLibraryDidChange;订阅即发当前值兜底竞窗)。
    func permissionChanges() -> AsyncStream<PhotoLibraryPermission> {
        AsyncStream { continuation in
            let box = ChangeBox { continuation.yield(Self.map(PHPhotoLibrary.authorizationStatus(for: .readWrite))) }
            PHPhotoLibrary.shared().register(box)
            continuation.onTermination = { _ in
                PHPhotoLibrary.shared().unregisterChangeObserver(box)
            }
            continuation.yield(Self.map(PHPhotoLibrary.authorizationStatus(for: .readWrite)))
        }
    }

    /// 观察者盒(register 持强引用,onTermination 注销)。
    private final class ChangeBox: NSObject, PHPhotoLibraryChangeObserver, @unchecked Sendable {
        private let onChange: () -> Void
        init(onChange: @escaping () -> Void) {
            self.onChange = onChange
            super.init()
        }
        func photoLibraryDidChange(_ changeInstance: PHChange) {
            onChange()
        }
    }

    // MARK: 相册

    /// albums TTL 缓存(field r26g 补:快径前置后 resolvePhoto 每请求一次
    /// albums()——全库计数 + 逐相册计数是 Photos IPC 往返,高频缩略图波下
    /// 与 assets 同患;与 r26d assets 缓存同 15s TTL 收口,增删新照时效同
    /// 口径)。
    private var albumsCache: (stamp: Date, albums: [PhotoAlbum])?
    private let albumsCacheLock = NSLock()

    func albums() async throws -> [PhotoAlbum] {
        albumsCacheLock.lock()
        if let hit = albumsCache, Date().timeIntervalSince(hit.stamp) < Self.assetsCacheTtl {
            let albums = hit.albums
            albumsCacheLock.unlock()
            return albums
        }
        albumsCacheLock.unlock()
        var result: [PhotoAlbum] = []
        // 最近项目(smartAlbumUserLibrary):**只走 subtype .any 全扫描过滤**
        // ——iOS 26 sim 上按 subtype 直取(smartAlbumUserLibrary 单值)实挂
        // (实证 DIAG:subtypeAny 扫描 21 条在列,单值直取永不返回;真机
        // 行为等价,扫描含全部智能相册)。扫不到 → 以全库照片数合成伪相册
        // (id="recents";assets 面 isRecents 传 nil 即全库照片,天然成立)。
        var recentsCollection: PHAssetCollection?
        let allSmart = PHAssetCollection.fetchAssetCollections(
            with: .smartAlbum, subtype: .any, options: nil)
        allSmart.enumerateObjects { collection, _, _ in
            if collection.assetCollectionSubtype == .smartAlbumUserLibrary {
                recentsCollection = collection
            }
        }
        // 最近项目计数 = 全库媒体数(Recents ≡ 全集;R1#5b 起照片+视频)
        let total = PHAsset.fetchAssets(with: Self.mediaFetchOptions()).count
        result.append(PhotoAlbum(
            id: recentsCollection?.localIdentifier ?? "recents",
            name: "最近项目",
            count: total,
            isRecents: true,
        ))
        // 用户相册(albumRegular;系统本地化名;v1 不含智能/云共享相册)
        let userAlbums = PHAssetCollection.fetchAssetCollections(
            with: .album, subtype: .albumRegular, options: nil)
        userAlbums.enumerateObjects { collection, _, _ in
            result.append(PhotoAlbum(
                id: collection.localIdentifier,
                name: collection.localizedTitle ?? "未命名相册",
                count: Self.mediaCount(in: collection),
            ))
        }
        albumsCacheLock.lock()
        albumsCache = (Date(), result)
        albumsCacheLock.unlock()
        return result
    }

    /// 媒体谓词(照片+视频,R1#5b;图片/视频混合按创建时间排序见
    /// fetchAssets。0x06 线上形态本就携 duration_secs/width/height——
    /// V4-1 T21/V4-1b T10 机会主义字段,PC/安卓浏览端时长角标即消费)。
    private static func mediaFetchOptions() -> PHFetchOptions {
        let options = PHFetchOptions()
        options.predicate = NSPredicate(
            format: "mediaType == %d OR mediaType == %d",
            PHAssetMediaType.image.rawValue, PHAssetMediaType.video.rawValue)
        return options
    }

    private static func mediaCount(in collection: PHAssetCollection) -> Int {
        PHAsset.fetchAssets(in: collection, options: mediaFetchOptions()).count
    }

    // MARK: 资产

    func assets(albumId: String?) async throws -> [PhotoAsset] {
        // field r26d TTL cache hit path (15s; see assetsCache note)
        let key = albumId ?? "~recents"
        assetsCacheLock.lock()
        if let hit = assetsCache[key], Date().timeIntervalSince(hit.stamp) < Self.assetsCacheTtl {
            let assets = hit.assets
            assetsCacheLock.unlock()
            return assets
        }
        assetsCacheLock.unlock()
        let fresh = try await fetchAssets(albumId: albumId)
        assetsCacheLock.lock()
        assetsCache[key] = (Date(), fresh)
        assetsCacheLock.unlock()
        return fresh
    }

    private func fetchAssets(albumId: String?) async throws -> [PhotoAsset] {
        // R1#5b:照片+视频(旧 image-only 谓词 = PC 看不到 iOS 相册视频根因)
        let options = Self.mediaFetchOptions()
        options.sortDescriptors = [NSSortDescriptor(key: "creationDate", ascending: false)]
        let fetch: PHFetchResult<PHAsset>
        if let albumId,
           let collection = PHAssetCollection.fetchAssetCollections(
               withLocalIdentifiers: [albumId], options: nil).firstObject {
            fetch = PHAsset.fetchAssets(in: collection, options: options)
        } else {
            // 最近项目缺省档 = 全库媒体过滤
            fetch = PHAsset.fetchAssets(with: options)
        }
        var result: [PhotoAsset] = []
        fetch.enumerateObjects { asset, _, _ in
            result.append(PhotoAsset(
                id: asset.localIdentifier,
                filename: asset.value(forKey: "filename") as? String,
                creationDateMs: Int64((asset.creationDate?.timeIntervalSince1970 ?? 0) * 1000),
                // 资源字节数(R7:0x06 文件项 size——对端进度/记录面的声明值;
                // 清单以导出件 fstat 为准,此处偏差无害)。KVC "fileSize" 为
                // PHAssetResource 事实口径(公开 API 无尺寸面);不可得 → nil。
                resourceSize: Self.resourceSize(of: asset),
                // 媒体时长秒(V4-1 T21;视频行即携真时长,图片恒 0——
                // 0x06 面时长仅在 >0 时落键,PC/安卓角标按在场判视频)
                durationSecs: asset.duration,
                // 像素宽/高(V4-1b T10 机会主义:PHAsset 在册元数据,零额外拉取)
                width: asset.pixelWidth,
                height: asset.pixelHeight,
            ))
        }
        return result
    }

    /// 原始资源字节数(KVC "fileSize";不可得 = nil——0x06 回 0,引擎清单
    /// 以导出件 fstat 为准,显示偏差无害)。
    private static func resourceSize(of asset: PHAsset) -> Int64? {
        guard let resource = originalResource(of: asset) else { return nil }
        return (resource.value(forKey: "fileSize") as? NSNumber)?.int64Value
    }

    // MARK: 导出(原始字节)

    func exportAssets(ids: [String], to directory: URL) async throws -> [URL] {
        let fetch = PHAsset.fetchAssets(withLocalIdentifiers: ids, options: nil)
        var byId: [String: PHAsset] = [:]
        fetch.enumerateObjects { asset, _, _ in byId[asset.localIdentifier] = asset }
        var usedNames = Set<String>()
        var urls: [URL] = []
        for (index, id) in ids.enumerated() {
            guard let asset = byId[id] else {
                throw PhotoSendError("照片已不可用(\(id))")
            }
            let base = PhotoAssetNaming.displayName(
                filename: asset.value(forKey: "filename") as? String,
                creationDateMs: Int64((asset.creationDate?.timeIntervalSince1970 ?? 0) * 1000),
                index: index + 1,
            )
            let dest = directory.appendingPathComponent(PhotoAssetNaming.uniqueName(base, used: &usedNames))
            // 原始字节直写(不转码;HEIC/JPG 原样;iCloud 资产允许网络拉取)
            guard let resource = Self.originalResource(of: asset) else {
                throw PhotoSendError("照片资源不可读:\(asset.value(forKey: "filename") ?? "?")")
            }
            let options = PHAssetResourceRequestOptions()
            options.isNetworkAccessAllowed = true
            try await PHAssetResourceManager.default().writeData(
                for: resource, toFile: dest, options: options)
            urls.append(dest)
        }
        return urls
    }

    /// 原始资源择优(照片/视频双族,R1#5b):.photo(原片字节,HEIC/JPG
    /// 保真)→ .fullSizePhoto → .alternatePhoto(编辑版);.video(原片字节,
    /// MOV 保真)→ .fullSizeVideo → .adjustmentBaseVideo(编辑件基底);兜底
    /// 首个;全空 = nil(异常资产,拒导)。
    private static func originalResource(of asset: PHAsset) -> PHAssetResource? {
        let resources = PHAssetResource.assetResources(for: asset)
        let order: [PHAssetResourceType] = [
            .photo, .fullSizePhoto, .alternatePhoto,
            .video, .fullSizeVideo, .adjustmentBaseVideo,
        ]
        for type in order {
            if let match = resources.first(where: { $0.type == type }) { return match }
        }
        return resources.first
    }

    // MARK: 可 seek 直读(V4-1 T10 资产 URL 直读)

    /// 资产文件 URL 直读:`requestContentEditingInput`(公开 API)取底层
    /// 文件 URL——图片 = ``PHContentEditingInput/fullSizeImageURL``(未编辑
    /// 件 = 图库原片文件),视频 = `audiovisualAsset as? AVURLAsset` 的原流
    /// URL(brief AVURLAsset 面;照片根视频化 R1#5b 后视频行在册即走本臂)
    /// → open(2) 只读 fd——随机读免整件导出(预览 seek 源原语;Android
    /// openSeekable 同构)。**未卸载 iCloud 项先判**:isNetworkAccessAllowed
    /// = false——input 缺席且 PHImageResultIsInCloudKey = true →
    /// `.icloudNotLocal`(不静默全量拉;桥上拒开词面 `icloud_not_local`,
    /// 引擎落既有导出回退;T25 经本方法直查先行提示「原件在 iCloud,需先
    /// 下载」)。编辑件语义:fullSizeImageURL = 调整后渲染件(公开 API 无
    /// 原件 URL 面)——与 0x06 声明的原片 size 不符时引擎 size 门 NOT_FOUND
    /// 诚实拒(查看端重新浏览/走下载臂;实机场编辑件形态留冒烟)。
    /// SCM_RIGHTS 在 sendmsg 时复制,fd 关闭归 SeekResponder(交付即关)。
    func openSeekable(photoId: String) async throws -> Int32 {
        guard let asset = cachedAsset(photoId) else {
            throw SeekOpenError.unavailable("照片已不可用(\(photoId))")
        }
        let options = PHContentEditingInputRequestOptions()
        options.isNetworkAccessAllowed = false // iCloud 未卸载 = 快败判
        let probe: (inCloud: Bool, url: URL?) = await withCheckedContinuation {
            cont in
            asset.requestContentEditingInput(with: options) { input, info in
                cont.resume(returning: (
                    inCloud: info[PHImageResultIsInCloudKey] as? Bool == true,
                    url: Self.seekableURL(of: input),
                ))
            }
        }
        if let url = probe.url, FileManager.default.fileExists(atPath: url.path) {
            let fd = Darwin.open(url.path, O_RDONLY)
            guard fd >= 0 else {
                throw SeekOpenError.unavailable("资产文件不可开(errno \(errno))")
            }
            return fd
        }
        if probe.inCloud {
            throw SeekOpenError.icloudNotLocal
        }
        throw SeekOpenError.unavailable("资产文件 URL 不可得(未卸载且无本地副本)")
    }

    /// 内容编辑输入 → 可直读文件 URL(图片 = 全尺寸渲染件 URL;视频 =
    /// AVURLAsset 原流 URL)。
    private static func seekableURL(of input: PHContentEditingInput?) -> URL? {
        guard let input else { return nil }
        if input.mediaType == .image {
            return input.fullSizeImageURL
        }
        return (input.audiovisualAsset as? AVURLAsset)?.url
    }

    // MARK: 缩略图(网格消费;协议外 App 面)

    /// 缩略图缓存(上限 300 枚 / ~50MB,按像素字节计 cost——大相册滚动
    /// 不让缓存无界)
    /// assets TTL 缓存(field r26d:缩略图每请求全相册重放 = O(n^2)
    /// fetch+enumerate,大相册即卡顿波;15s TTL 兼顾增删新照时效)。
    private var assetsCache: [String: (stamp: Date, assets: [PhotoAsset])] = [:]
    private let assetsCacheLock = NSLock()
    private static let assetsCacheTtl: TimeInterval = 15

    private let thumbCache: NSCache<NSString, UIImage> = {
        let cache = NSCache<NSString, UIImage>()
        cache.countLimit = 300
        cache.totalCostLimit = 50 * 1024 * 1024
        return cache
    }()

    /// photoId → PHAsset 对象缓存(field r26g #4):thumbData/openSeekable/
    /// thumbnail 每请求一次 `fetchAssets(withLocalIdentifiers:)` 的照片库
    /// 往返免重复(大库高频缩略图波下显著;PHAsset = 轻量不可变元数据
    /// 句柄,NSCache 线程安全 + 内存压自回收)。
    private let assetCache: NSCache<NSString, PHAsset> = {
        let cache = NSCache<NSString, PHAsset>()
        cache.countLimit = 600
        return cache
    }()

    private func cachedAsset(_ photoId: String) -> PHAsset? {
        let key = photoId as NSString
        if let hit = assetCache.object(forKey: key) { return hit }
        guard let asset = PHAsset.fetchAssets(
            withLocalIdentifiers: [photoId], options: nil).firstObject else { return nil }
        assetCache.setObject(asset, forKey: key)
        return asset
    }

    /// 方形缩略图(点按级联缓存;同步请求在 utility 线程跑,LazyVGrid 只
    /// 渲染可见格)。scale = 视图 displayScale(targetSize 换算像素)。
    // MARK: - 系统缩略图快径(field r26d 相册卡顿根修)

    /// photoId → ≤w 宽 JPEG(PHImageManager 系统缩略图,aspectFit 不裁
    /// 切;Photos 自用缓存面,零全尺寸解码/零内容编辑渲染;iCloud 未卸载
    /// 项系统会给降分辨率本地缩略图——不拦)。同步请求在 utility 线程;
    /// 失败/不可得 = nil(调用方落 openSeekable+编码器全量路)。
    func thumbData(photoId: String, w: Int) async -> Data? {
        guard w > 0, let asset = cachedAsset(photoId) else { return nil }
        return await Task.detached(priority: .utility) { () -> Data? in
            let options = PHImageRequestOptions()
            options.isSynchronous = true
            // field r26g #2:opportunistic——嵌入缩略图优先(highQualityFormat
            // 强全图解码是冷缩略图慢的单项最大成本;同步请求恰一回调,降
            // 级产物即嵌入缩略图 = 缩略图场景正解)
            options.deliveryMode = .opportunistic
            options.resizeMode = .fast
            options.isNetworkAccessAllowed = false // 缩略图取本地缓存;iCloud 项落全量路回退
            var result: UIImage?
            PHImageManager.default().requestImage(
                for: asset,
                targetSize: CGSize(width: w, height: w),
                contentMode: .aspectFit,
                options: options,
            ) { image, _ in result = image }
            return result?.jpegData(compressionQuality: 0.85)
        }.value
    }

    func thumbnail(for assetId: String, side: CGFloat, scale: CGFloat) async -> UIImage? {
        let pixel = max(1, Int(side * max(1, scale)))
        let key = "\(assetId)#\(pixel)" as NSString
        if let cached = thumbCache.object(forKey: key) { return cached }
        guard let asset = cachedAsset(assetId) else { return nil }
        let image: UIImage? = await Task.detached(priority: .utility) {
            let options = PHImageRequestOptions()
            options.isSynchronous = true
            options.deliveryMode = .highQualityFormat
            options.resizeMode = .fast
            options.isNetworkAccessAllowed = true
            var result: UIImage?
            PHImageManager.default().requestImage(
                for: asset,
                targetSize: CGSize(width: pixel, height: pixel),
                contentMode: .aspectFill,
                options: options,
            ) { image, _ in result = image }
            return result
        }.value
        if let image {
            thumbCache.setObject(
                image, forKey: key,
                cost: max(1, Int(image.size.width * image.scale) * Int(image.size.height * image.scale) * 4))
        }
        return image
    }
}
