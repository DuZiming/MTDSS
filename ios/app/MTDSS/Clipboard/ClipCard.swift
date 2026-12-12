/// 卡面组件库(V4-2m iOS T3;android ui/clipboard/ClipCards.kt 移动端镜像,
/// PC EntryCard 同语言,spec §2.1):
/// - ``ClipCardFace``:设备行(点色/名/相对时间 + NEW 跟随)+ kind chip +
///   副题 + 正文三分支(文字 6 行预览 / 文件摘要+四缩略格 / 位图居中
///   contain)+ icon-only 右下钮排(R6#4b 同语言);
/// - ``ClipCardAction``:钮排动作四枚(copy/gallery/download/newest)——
///   **平台写入面归 T5 ClipActions**(UIPasteboard/PHPhotoLibrary/下载落
///   收件箱;本任务只铺钮排与回调缝,newest 已接线 VM IPC 臂);
/// - 缩略图取数 = ``ClipThumbImage``(clipboard.thumb JPEG,进程级
///   NSCache——android rememberThumb #T4c 同语义:翻卡 wrap 往返重进组合
///   零重发;缺席/失败 = 字形兜底不落缓存,可重试)。
///
/// 卡面归属设备恒显 **origin_device**(内容真正来源;last_device 是叠堆
/// 分组/置顶排序机制面,不得进显示——PC R4r 同裁定),点名/点色由调用侧
/// 投影(设备快照缺该设备 → 裸 id/中性点色)。
/// T5 已接线:copy/gallery/download 三钮经 ``ClipCardAction`` 回调上行,
/// 平台写入面 = ``ClipActions`` 收口(UIPasteboard/PHPhotoLibrary/下载落
/// 收件箱)。

import MTDSSKit
import SwiftUI

/// 卡面动作(钮排四枚;key = 钮义,平台执行归 T5 ClipActions 收口)。
enum ClipCardAction {
    /// 文字写板(文字卡)/ 位图写板(图片卡)。
    case copy
    /// 位图落相册(图片卡)。
    case gallery
    /// 文件下载落收件箱(文件卡)。
    case download
    /// 设为最新(非原始顶卡;VM IPC 臂已接线)。
    case newest
}

/// 色板 hex(FavoritesPalette 同源,#可省)→ Color(不透明)。
func clipPaletteColor(_ hex: String) -> Color {
    var v: UInt64 = 0
    var trimmed = hex
    if trimmed.hasPrefix("#") { trimmed.removeFirst() }
    Scanner(string: trimmed).scanHexInt64(&v)
    return Color(
        red: CGFloat((v >> 16) & 0xFF) / 255,
        green: CGFloat((v >> 8) & 0xFF) / 255,
        blue: CGFloat(v & 0xFF) / 255)
}

/// 设备点径(卡面行首 10pt 圆点,android DotSize 同值)。
private let clipDotSize: CGFloat = 10
/// kind chip 圆角(小胶囊,android ChipShape 同值)。
private let clipChipRadius: CGFloat = 9
/// 卡面圆角(android CardShape 10 同值)。
let clipCardRadius: CGFloat = 10

/// 卡面(顶卡独占;ghost 面不在本件——非顶卡 = 纯表面轮廓无内容零取数,
/// PC R4n 同,叠堆面见 CurrentStackView)。
struct ClipCardFace: View {
    let entry: ClipEntry
    /// 相对时间基准(装载时刻;卡组变化即重算,不逐帧时钟抖动)。
    let nowMs: Int64
    /// origin_device 投影点名(快照缺 = 裸 id,调用侧兜底)。
    let deviceName: String
    /// origin_device 投影点色(色板缺 = 中性点色,调用侧兜底)。
    let dotColor: Color
    let ipc: IpcClient
    /// 动作在途(单槽;在途全钮禁用,T5 起由 ``ClipActions/busy`` 喂数
    /// ——hub 单槽跨四动作)。
    var busy: Bool = false
    /// R6b:顶卡若非叠堆原始顶(j>0)可置顶(PC canMakeNewest 同构)。
    var canNewest: Bool = false
    /// R6b#3:最新卡 G 方案 NEW 标识(点变 accent + NEW 跟随,PC 同)。
    var isNewest: Bool = false
    let onAction: (ClipCardAction) -> Void

    var body: some View {
        VStack(spacing: 10) {
            deviceRow
            chipRow
            bodyBranch
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            buttonRow
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // ── 设备行:点色 + 名 + NEW(R6d#2 NEW 紧跟设备名)+ 相对时间 ──

    private var deviceRow: some View {
        HStack(spacing: 0) {
            // R6b#3 G 方案:最新卡点变 accent + NEW 跟随(PC 同形)
            Circle()
                .fill(isNewest ? Color.accentColor : dotColor)
                .frame(width: clipDotSize, height: clipDotSize)
            Color.clear.frame(width: 8, height: clipDotSize) // 点-名间距(android Spacer 8dp 同位)
            Text(deviceName)
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(Color.primary)
                .lineLimit(1)
            if isNewest {
                Text("NEW")
                    .font(.system(size: 10, weight: .bold))
                    .tracking(1)
                    .foregroundStyle(Color.accentColor)
                    .padding(.leading, 6)
            }
            Spacer(minLength: 8)
            Text(relTime(ms: entry.lastCopiedMs, now: nowMs))
                .font(.system(size: 12))
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
    }

    // ── kind chip + 副题(zh 词面单源 ClipProject)──

    private var chipRow: some View {
        HStack(spacing: 8) {
            Text(entry.kind.label)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(Color.accentColor)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(
                    Color(uiColor: .secondarySystemBackground),
                    in: RoundedRectangle(cornerRadius: clipChipRadius))
            Text(clipSubtitle(entry))
                .font(.system(size: 12))
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // ── 正文三分支(spec §2.1)──

    @ViewBuilder
    private var bodyBranch: some View {
        switch entry.kind {
        case .text:
            textBody
        case .files:
            filesBody
        case .image:
            ClipThumbImage(ipc: ipc, id: entry.id, index: 0, fill: false) {
                Image(systemName: "photo")
                    .font(.system(size: 28))
                    .foregroundStyle(.secondary)
            }
        }
    }

    /// 文字正文:6 行预览(list 页 4 KiB 帽内文;lineHeight 22 视觉同源
    /// lineSpacing 6)+ 截断披露小字。
    private var textBody: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(entry.text ?? "")
                .font(.system(size: 14))
                .lineSpacing(6)
                .foregroundStyle(Color.primary)
                .multilineTextAlignment(.leading)
                .lineLimit(6)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            if entry.textTruncated {
                Text("已截断,历史页可看全文")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                    .padding(.top, 6)
            }
        }
    }

    /// 文件正文:摘要由 chip 行副题承担;四缩略格 = 前 4 个成员(真缩略经
    /// ``ClipThumbImage`` 取图;缺席/失败 = 目录/文档字形兜底)。
    private var filesBody: some View {
        HStack(spacing: 6) {
            ForEach(Array(entry.files.prefix(4).enumerated()), id: \.offset) { index, file in
                VStack(spacing: 4) {
                    ClipThumbImage(ipc: ipc, id: entry.id, index: index, fill: true) {
                        // R3#6:兜底 doc→doc.text 对齐 android Description
                        Image(systemName: file.isDir ? "folder.fill" : "doc.text")
                            .font(.system(size: 18))
                            .foregroundStyle(file.isDir ? Color.accentColor : Color.secondary)
                    }
                    .aspectRatio(1, contentMode: .fit)
                    .background(
                        Color(uiColor: .secondarySystemBackground),
                        in: RoundedRectangle(cornerRadius: clipChipRadius))
                    .clipShape(RoundedRectangle(cornerRadius: clipChipRadius))
                    Text(file.name)
                        .font(.system(size: 10.5))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
    }

    // ── 主钮行(R6#4b:icon-only 右下角;矩阵按 kind 分支)──

    private var buttonRow: some View {
        HStack(spacing: 7) {
            if canNewest {
                ClipIconButton(icon: "arrow.up", label: "设为最新", enabled: !busy) {
                    onAction(.newest)
                }
            }
            switch entry.kind {
            case .text:
                ClipIconButton(icon: "doc.on.doc", label: "复制", enabled: !busy) {
                    onAction(.copy) // hub:UIPasteboard 写板(截断取全文)
                }
            case .image:
                ClipIconButton(icon: "doc.on.doc", label: "复制", enabled: !busy) {
                    onAction(.copy) // hub:UIPasteboard setImage(thumbs JPEG)
                }
                // R2#2:合法 SF Symbol(photo.on rectangle 家族;旧
                // 「photo.on.rectangle.ios」不在目录,Image 渲染空 = 钮面
                // 有壳无字形,用户视作「保存到相册缺失」)
                ClipIconButton(icon: "photo.on.rectangle", label: "保存到相册", enabled: !busy) {
                    onAction(.gallery) // hub:PHPhotoLibrary 落相册
                }
            case .files:
                ClipIconButton(icon: "arrow.down.circle", label: "保存", enabled: !busy) {
                    onAction(.download) // hub:下载落收件箱
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

/// icon-only 动作钮(R6c 用户钦定:30pt 圆角方 + chrome 底 + 主色字形,
/// 全 unfilled——置顶钮同款,无主色填充钮;android ClipIconButton 同值面)。
private struct ClipIconButton: View {
    let icon: String
    let label: String
    var enabled: Bool = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 15))
                .foregroundStyle(enabled ? Color.accentColor : Color.secondary)
                .frame(width: 30, height: 30)
                .background(
                    Color(uiColor: .secondarySystemBackground),
                    in: RoundedRectangle(cornerRadius: clipChipRadius))
                .contentShape(RoundedRectangle(cornerRadius: clipChipRadius))
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.5)
        .accessibilityLabel(label)
    }
}

/// 进程级缩略图缓存(android rememberThumb #T4c 同语义:翻卡 wrap 往返
/// 重进组合零重发;NSCache 内存压力自逐。T5 ClipActions 动作取图同缓存——
/// 同 id 同键复用,复制/保存零重发)。
enum ClipThumbCache {
    static let value = NSCache<NSString, CGImage>()
}

/// 剪切板缩略图槽(clipboard.thumb JPEG → CGImage;fill = 文件格裁满 /
/// contain = 位图面等比)。缓存命中零 RPC;未中拉取解码落缓存;缺席/失败
/// = placeholder 字形兜底不落缓存(下次可重试,android ThumbLoader 同口径)。
struct ClipThumbImage<Placeholder: View>: View {
    let ipc: IpcClient
    let id: String
    let index: Int
    /// true = scaledToFill 裁满(文件格);false = scaledToFit 等比(位图面)。
    var fill: Bool = false
    @ViewBuilder let placeholder: () -> Placeholder

    @State private var image: CGImage?

    var body: some View {
        ZStack {
            if let image {
                let base = Image(uiImage: UIImage(cgImage: image)).resizable()
                if fill {
                    base.scaledToFill()
                } else {
                    base.scaledToFit()
                }
            } else {
                placeholder()
            }
        }
        .task(id: "\(id)|\(index)") {
            // 槽换(翻卡 wrap 重进组合)先撤旧图防串号,再走缓存/拉取
            image = nil
            let key = "\(id)|\(index)" as NSString
            if let hit = ClipThumbCache.value.object(forKey: key) {
                image = hit
                return
            }
            guard let bytes = try? await ipc.clipThumb(id: id, index: index),
                  let decoded = ThumbImageLoader.decode(bytes) else {
                return // 缺席/失败 = 字形兜底,不落缓存
            }
            ClipThumbCache.value.setObject(decoded, forKey: key)
            image = decoded
        }
    }
}
