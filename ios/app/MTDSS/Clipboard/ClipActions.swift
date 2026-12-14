/// 卡片动作收口(V4-2m iOS T5;android ui/clipboard/ClipboardScreen.kt
/// ClipActionHub 移动端镜像,PC busyId 同构单槽):卡面钮排/历史展开行
/// 复制-保存的动作执行端 + 平台写入面——文字/位图写 UIPasteboard(文字
/// 截断条目先取全文,位图 thumbs[0] JPEG 解码)+ 位图落相册
/// (PHPhotoLibrary .addOnly)+ 文件落收件箱(vm transfer.start download
/// 链)。决策矩阵(android clipboard/ClipActions.kt 同格):文字 = 复制、
/// 位图 = 复制 + 保存到相册、文件 = 保存(钮排渲染面已按 kind 分支,
/// 本件只收口执行;NSPhotoLibraryAddUsageDescription 随 T5 入 Info)。
///
/// **单槽在途**(busyKey 非 nil = 有动作在飞,期间一切动作钮禁用、新点
/// 按吞掉——android hub.busy 同构);**toast 单槽**也归本件(两页共槽,
/// 壳 .toast($actions.toast) 呈现——android Toast 同位);全部动作在
/// Main actor(动作恒用户前台点按;UIPasteboard 写板主线程亲和,控制器
/// 裁定)。失败口径(android 同裁「尽力支持」):位图写板/落相册失败只
/// toast 不撤钮(保存钮恒在,失败可重试);相册授权拒 = toast 失败,
/// 无重试循环(控制器裁定)。本件纯 UIKit/Photos 面无单测(决策矩阵由
/// 钮排渲染面钉死;VM IPC 臂 saveFilesToInbox 在 ClipboardViewModelTests
/// 伪 daemon 直驱——android ClipboardWriter 无 JVM 单测同口径)。

import MTDSSKit
import Photos
import UIKit

/// 卡片动作收口(叠堆/历史页共享单实例,壳持有——两页 busy/toast 同槽)。
@MainActor
final class ClipActions: ObservableObject {

    /// 单次 RPC 限时(秒;ClipboardViewModel.callTimeout 同值余量——
    /// internal 不可见,同值直书,HistoryView histFullTextTimeout 先例)。
    private let rpcTimeout: TimeInterval = 10

    /// 在途动作键("$id|$action" 形;nil = 空闲)。在途即全钮禁用(单槽)。
    @Published private(set) var busyKey: String?

    /// 动作反馈单槽(两页共槽;壳 .toast 呈现,置顶/删除/动作反馈同槽)。
    @Published var toast: String?

    /// 在途即全钮禁用(android hub.busy 同构)。
    var busy: Bool { busyKey != nil }

    private let ipc: IpcClient
    private let vm: ClipboardViewModel

    init(ipc: IpcClient, vm: ClipboardViewModel) {
        self.ipc = ipc
        self.vm = vm
    }

    // MARK: 分发(卡面钮排 + 历史展开行同一收口)

    /// 主钮分发(空闲外新点按吞掉——单槽闸在各执行体内)。矩阵按 kind
    /// 分支:.copy 在文字/位图行两义(写板路径分立:全文文字 / thumbs JPEG)。
    func dispatch(_ action: ClipCardAction, entry: ClipEntry) {
        switch action {
        case .copy:
            switch entry.kind {
            case .text: runTextCopy(entry)
            case .image: runImageCopy(entry)
            case .files: break // 文件行无复制(手机无文件剪贴板,spec §4)
            }
        case .gallery: runGallerySave(entry)
        case .download: runInboxSave(entry)
        case .newest: makeNewest(entry)
        }
    }

    // MARK: 动作体(toast 全在收口;词面 PC clipact.* 同词 + 移动端专有)

    /// 文字写板:截断条目先经 clipGet 取全文——**复制必须是全量**(list
    /// 页 text 有 4 KiB 预览帽,预览文本不入板),取文失败回预览文本兜底
    /// (截断超帽文本复制不全但可降级,好于拒绝);全文经共享会话缓存
    /// ``ClipFullTextLoader``(历史展开行同一取数面,命中零 RPC)。
    private func runTextCopy(_ entry: ClipEntry) {
        guard begin("\(entry.id)|copyText") else { return }
        Task {
            defer { busyKey = nil }
            var text = entry.text ?? ""
            if entry.textTruncated {
                text = await ClipFullTextLoader.shared.load(ipc: ipc, id: entry.id) ?? text
            }
            guard !text.isEmpty else {
                toast = "复制失败"
                return
            }
            UIPasteboard.general.string = text // Main actor 直发(控制器裁定)
            toast = "已复制"
        }
    }

    /// 位图写板(尽力):thumbs[0] → UIImage → UIPasteboard.general.image;
    /// 取图/解码失败 = 降级口径 toast「图片已复制失败,可保存到相册」
    /// (保存钮恒在不撤,android 同裁)。
    private func runImageCopy(_ entry: ClipEntry) {
        guard begin("\(entry.id)|copyImage") else { return }
        Task {
            defer { busyKey = nil }
            guard let image = await fetchThumbImage(entry) else {
                toast = "图片已复制失败,可保存到相册"
                return
            }
            UIPasteboard.general.image = image // Main actor 直发(控制器裁定)
            toast = "已复制"
        }
    }

    /// 位图落相册:thumbs[0] → 授权(.addOnly)→ performChanges 落册;
    /// 授权拒/写册失败 = toast「保存到相册失败」(无重试循环——控制器
    /// 裁定;JPEG 原样字节解码 UIImage 直存,daemon thumbs JPEG 同口径)。
    private func runGallerySave(_ entry: ClipEntry) {
        guard begin("\(entry.id)|gallery") else { return }
        Task {
            defer { busyKey = nil }
            guard let image = await fetchThumbImage(entry) else {
                toast = "保存到相册失败"
                return
            }
            let status = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
            guard status == .authorized || status == .limited else {
                toast = "保存到相册失败"
                return
            }
            do {
                try await PHPhotoLibrary.shared().performChanges {
                    PHAssetChangeRequest.creationRequestForAsset(from: image)
                }
                toast = "已保存到相册"
            } catch {
                toast = "保存到相册失败"
            }
        }
    }

    /// 文件落收件箱:vm IPC 臂(transfer.start download;android
    /// runInboxSave 同构)——发起成功即回,进度 = 传输列表既有行,卡面
    /// 零进度(spec §2.1)。
    private func runInboxSave(_ entry: ClipEntry) {
        guard begin("\(entry.id)|download") else { return }
        Task {
            defer { busyKey = nil }
            let ok = await vm.saveFilesToInbox(entry)
            toast = ok ? "已开始下载到收件箱" : "下载发起失败"
        }
    }

    /// 「设为最新」:VM IPC 臂(成功 = 回顶 + 两页整拉);收口 toast +
    /// onSettled(历史页收起展开/回顶用;叠堆面缺省空)。
    func makeNewest(_ entry: ClipEntry, onSettled: @escaping (Bool) -> Void = { _ in }) {
        guard begin("\(entry.id)|newest") else { return }
        Task {
            defer { busyKey = nil }
            let ok = await vm.makeNewest(entry.id)
            toast = ok ? "剪切板已更新" : "设为最新失败"
            onSettled(ok)
        }
    }

    // MARK: 取图(共享进程缩略缓存)

    /// 条目主缩略图(thumbs[0] → UIImage):先探进程缓存(ClipCard 渲染
    /// 面共享 ``ClipThumbCache``,命中零 RPC);未中 = clipThumb 拉 JPEG
    /// (限时闸同 VM 口径)→ UIImage 解码(破损字节 = nil 拒写——粘出
    /// 端白图不如写前失败,android 破损校验同裁)→ 回填缓存(渲染面复进
    /// 零重发)。guard 条件内不挂尾闭包(先赋值再守卫,T4 死穴记录)。
    private func fetchThumbImage(_ entry: ClipEntry) async -> UIImage? {
        let key = "\(entry.id)|0" as NSString
        if let hit = ClipThumbCache.value.object(forKey: key) {
            return UIImage(cgImage: hit)
        }
        let ipc = self.ipc
        let bytes = try? await RpcGuard.withTimeout(
            seconds: rpcTimeout,
            { [ipc] in try await ipc.clipThumb(id: entry.id, index: 0) })
        guard let jpeg = bytes else { return nil }
        guard let image = UIImage(data: jpeg) else { return nil }
        if let cg = image.cgImage {
            ClipThumbCache.value.setObject(cg, forKey: key)
        }
        return image
    }

    /// 单槽起闸(在途 = 新点按吞,返回 false)。
    private func begin(_ key: String) -> Bool {
        guard busyKey == nil else { return false }
        busyKey = key
        return true
    }
}
