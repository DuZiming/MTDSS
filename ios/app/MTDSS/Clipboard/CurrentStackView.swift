/// 当前页叠堆(V4-2m iOS T3;android ui/clipboard/ClipboardScreen.kt
/// ClipStack 逐语义镜像,PC R4m 用户钦定 C 方案「微旋牌堆」):
/// - 方形同尺寸卡垂直居中(边长 = min(宽−边距, 高−储备),GeometryReader
///   现测,180pt 下限兜底——android R6#4 根修同口径:区铺满后量宽,免
///   「空拍量宽 0 → 地板 180 小卡贴左」死环);
/// - 顶卡完整卡面(``ClipCardFace``),下层 = **纯表面 ghost 面无内容零取数**
///   (PC R4n 同),微旋错位露轮廓(depth 1 = +1.6°/平移(6,10);depth≥2 =
///   −2°/平移(−4,20),深于 2 定格),最多可视 4 层(更深淡出);
/// - 翻面 = 上滑(负位移)下一张 / 下滑上一张:累计过阈(56pt)翻一档并
///   闩住(单手势单翻,松手复位闩),循环 wrap 由 VM 承担;翻面只动本地
///   游标零 RPC(绝不写系统剪切板,spec §2.1);
/// - ghost 仅露出的旋出窄条可点翻到该卡(``ClipboardViewModel/flipTo``);
///   顶卡点按纯消费(R6b 撤「点卡=首主钮」,动作只在右下钮行防误触);
/// - NEW 徽标恒在卡组原始顶(``ClipEntry/lastCopiedMs`` 最新 = 下标 0,
///   R6b#3 G 方案),翻面游标不改变它。
///
/// 分态:首拉错误(带重试)/装载中/空组/叠卡(PC CurrentPage 同序)。
/// **偏差记录**(android 检测器差):detectVerticalDragGestures 纵向专检
/// → SwiftUI DragGesture 全向 + 「纵向位移主导」门(横向拖动不计翻面,
/// 阈值面同语义);spring 240ms(damping 0.8)≈ SwiftUI spring(response
/// 0.3, dampingFraction 0.8)。
/// **T5 接线落点**:copy/gallery/download 动作本任务零动作(骨架铺位),
/// T5 以 ClipActions 收口;置顶(newest)已接线 VM IPC 臂(单槽在途
/// busy,在途全钮禁用——android hub.busy 同构)。

import MTDSSKit
import SwiftUI

struct CurrentStackView: View {
    @ObservedObject var vm: ClipboardViewModel
    /// 缩略图取数缝(顶卡位图/文件格;ipc = repo.ipc)。
    let ipc: IpcClient
    @Binding var toast: String?

    // MARK: 几何常量(android ClipboardScreen.kt 同值直译)

    /// 叠深可视上限(更深淡出防重复边,PC MAX_PEEK 同值)。
    static let maxPeek = 4
    /// 叠位区底部储备(第二档 y 偏移 20 + 边缘余量,PC PEEK_RESERVE 同值)。
    static let peekReserve: CGFloat = 28
    /// 上滑翻面阈值(单手势累计过阈翻一档;PC WHEEL_STEP 触摸当量)。
    static let swipeStep: CGFloat = 56
    /// 卡边下限(极窄窗退化面,不缩没)。
    static let minSide: CGFloat = 180
    /// 叠位区水平边距(android fillMaxWidth + padding 12 同值)。
    static let stackHPadding: CGFloat = 12

    /// 置顶动作在途单槽(在途全钮禁用,新点按吞;T5 hub.busy 同构)。
    @State private var busy = false
    /// 手势累计位移(纵向主导帧起算)。
    @State private var dragAcc: CGFloat = 0
    /// 单手势单翻闩(过阈即闩,松手复位 = 新手势重开)。
    @State private var latched = false

    /// 相对时间基准(渲染期现值;body 随装载/翻面重估即重算,不逐帧抖动)。
    private var nowMs: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    var body: some View {
        ZStack {
            if vm.loadFailed {
                errorFace
            } else if vm.loading && vm.cards.isEmpty {
                centerFace("装载中…")
            } else if vm.cards.isEmpty {
                emptyFace
            } else {
                stackArea
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: 叠堆

    private var stackArea: some View {
        GeometryReader { proxy in
            // proxy.size = 边距内叠位区(android onSizeChanged 的 padded box
            // 同口径;宽已含 −2×12,卡边 = min(宽, 高−储备))
            let side = max(
                min(proxy.size.width, proxy.size.height - Self.peekReserve),
                Self.minSide)
            ZStack {
                ForEach(visibleCards) { card in
                    cardView(card, side: side)
                }
            }
            // 铺满叠位区(GeometryReader 子项默认 topLeading 贴顶——铺满后
            // 卡组自然垂直居中,R6e#3 用户钦定)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            // 翻面动画:几何值(rot/dx/dy/alpha)随游标变化平滑过渡
            // (android animate*AsState spring 240ms 同象)
            .animation(.spring(response: 0.3, dampingFraction: 0.8), value: vm.flip)
            .contentShape(Rectangle())
            .gesture(dragGesture)
        }
        .padding(.horizontal, Self.stackHPadding)
    }

    /// 叠堆单卡槽(index = 卡组原始下标,恒定 id;已翻过的卡 j < flip 不进
    /// 组合——全遮无交互,PC 评审 M② 同)。
    private struct StackCard: Identifiable {
        let index: Int
        let entry: ClipEntry
        var id: String { entry.id }
    }

    private var visibleCards: [StackCard] {
        vm.cards.enumerated()
            .filter { $0.offset >= vm.flip }
            .reversed()
            .map { StackCard(index: $0.offset, entry: $0.element) }
    }

    /// 深度 → 微旋几何(R4m C 方案两档:深于 2 定格在第二档防糊成一团)。
    private func peekGeom(_ depth: Int) -> (rot: Double, dx: CGFloat, dy: CGFloat) {
        switch depth {
        case ..<1: return (0, 0, 0)
        case 1: return (1.6, 6, 10)
        default: return (-2, -4, 20)
        }
    }

    @ViewBuilder
    private func cardView(_ card: StackCard, side: CGFloat) -> some View {
        let isTop = card.index == vm.flip
        let depth = card.index - vm.flip
        let geom = peekGeom(depth)
        Group {
            if isTop {
                ClipCardFace(
                    entry: card.entry,
                    nowMs: nowMs,
                    deviceName: nameById[card.entry.originDevice] ?? card.entry.originDevice,
                    dotColor: colorById[card.entry.originDevice] ?? Color(uiColor: .systemGray),
                    ipc: ipc,
                    busy: busy,
                    canNewest: card.index > 0,
                    isNewest: card.index == 0,
                    onAction: { handleAction($0, entry: card.entry) })
            } else {
                // ghost = 纯表面轮廓,无内容零取数(PC R4n 同)
                Rectangle().fill(Color(uiColor: .systemBackground))
            }
        }
        .frame(width: side, height: side)
        .clipShape(RoundedRectangle(cornerRadius: clipCardRadius))
        .overlay(
            RoundedRectangle(cornerRadius: clipCardRadius)
                .strokeBorder(Color(uiColor: .separator), lineWidth: 1))
        .shadow(color: Color.black.opacity(0.12), radius: isTop ? 10 : 2)
        .rotationEffect(.degrees(geom.rot))
        .offset(x: geom.dx, y: geom.dy)
        .opacity(depth > Self.maxPeek ? 0 : 1)
        // z 序:顶卡最高,其余按深度递减(android 同形)
        .zIndex(isTop ? Double(vm.cards.count + 1) : Double(vm.cards.count - card.index))
        .contentShape(RoundedRectangle(cornerRadius: clipCardRadius))
        .onTapGesture {
            if isTop {
                // 纯消费:动作走右下钮行(R6b 防误触)
            } else {
                vm.flipTo(card.index)
            }
        }
    }

    /// 设备点名投影(R4r:卡面恒 origin_device;快照缺 = 裸 id 兜底)。
    private var nameById: [String: String] {
        Dictionary(
            vm.devices.map { ($0.deviceId, $0.name ?? $0.deviceId) },
            uniquingKeysWith: { first, _ in first })
    }

    /// 设备点色投影(FavoritesPalette 64 色色板,created_at 序取位——
    /// android deviceColorHexMap 同算法 Kit 单源;快照缺 = 中性点色兜底)。
    private var colorById: [String: Color] {
        FavoritesPalette.colorMap(devices: vm.devices).mapValues { clipPaletteColor($0) }
    }

    /// 上滑/下滑翻面:纵向主导帧起算累计,过阈(56pt)翻一档并闩住
    /// (同手势不二翻,松手复位闩);上滑(负位移)= 下一张,下滑 = 上一张。
    private var dragGesture: some Gesture {
        DragGesture(minimumDistance: 10)
            .onChanged { value in
                guard !latched else { return }
                // 纵向位移主导才计(偏差记录:detectVerticalDragGestures 对应面)
                guard abs(value.translation.height) > abs(value.translation.width) else { return }
                dragAcc = value.translation.height
                if abs(dragAcc) >= Self.swipeStep {
                    latched = true
                    vm.flipBy(dragAcc < 0 ? 1 : -1)
                }
            }
            .onEnded { _ in
                dragAcc = 0
                latched = false
            }
    }

    /// 钮排动作收口(置顶已接线;copy/gallery/download = T5 接线落点)。
    private func handleAction(_ action: ClipCardAction, entry: ClipEntry) {
        switch action {
        case .newest:
            guard !busy else { return } // 单槽:在途新点按吞
            busy = true
            Task {
                let ok = await vm.makeNewest(entry.id)
                busy = false
                toast = ok ? "剪切板已更新" : "设为最新失败"
            }
        case .copy, .gallery, .download:
            break // T5 ClipActions 平台写入收口(骨架铺位)
        }
    }

    // MARK: 分态面(PC CurrentPage 同序:错误/装载中/空组/叠卡)

    private var errorFace: some View {
        VStack(spacing: 8) {
            Text("装载失败")
                .font(.system(size: 12.5))
                .foregroundStyle(.secondary)
            Button("重试") {
                Task { await vm.reload() }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func centerFace(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12.5))
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var emptyFace: some View {
        VStack(spacing: 6) {
            Text("剪切板还是空的")
                .font(.system(size: 17, weight: .semibold))
                .foregroundStyle(Color.primary)
            Text("各设备复制的内容会出现在这里")
                .font(.system(size: 13))
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
