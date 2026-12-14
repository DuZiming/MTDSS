/// 悬浮球工具集合入口(V4-2m T2;brief
/// .superpowers/sdd/2026-12-10-mtdss-v4p2m-ios-clipboard/task-2-brief.md):
/// 48pt 半透明圆点叠加壳根(全 tab 覆盖但 app 级,非系统层窗),拖动
/// (DragGesture)松手吸边(``BallGeometry/snapEdge(x:width:)``)并落档
/// UserDefaults(``BallGeometry/posKey``,"x,y" 球心数值单行——android
/// BallPosStore 同格式跨端口径);点按展开**屏幕居中环形工具盘**(球原位
/// 隐身 = 中心核心即球的化身;scrim 任意点按/核心点按收菜单,工具节点
/// 点按先收起再回调 onTool)。菜单项命中交还 SwiftUI 手势(几何纯函数面
/// 只钉 snapEdge/clamp/ringNodeOffset/位置档,android R6 评审裁定同构)。
///
/// android 悬浮球(ui/tools/FloatingToolBall.kt + BallGeometry.kt,V4-2m
/// 安卓波 T3)为参考实现:几何/持久/菜单行为逐条对齐,同名纯函数直译。
/// **偏差记录**(android 现场裁定携带/平台语言差):
/// - 拖/点双检合并为单 DragGesture(minimumDistance: 0):位移 < 10pt 判
///   点按(Compose detectTapGestures + touch slop 同语义),否则拖动松手
///   吸边落档;
/// - 玻璃面 = 系统 .thinMaterial(iOS 26 无 API 门,android GlassCapable
///   <31 退化面不适用);描边/投影色沿用视觉稿同值(浅黑 8% / 深白 20%,
///   投影深蓝灰 14%);
/// - 键盘避让不垫(android 本层 imePadding 为根已消费后的零垫;iOS 键盘
///   为系统层覆盖,球原位不动,同口径);
/// - 菜单出入场单动画时长 0.18s(android 进 180/150ms 出 120/100ms 双段
///   面收敛为 SwiftUI 单 transition)。
/// 显隐双门:登录门在壳侧(model.session.loggedIn 包 overlay),本层
/// ``BallGeometry/enabledKey`` @AppStorage 档(T7 设置面接线;缺省开,
/// spec §1「设置里可关」)。

import SwiftUI

/// 工具条目(壳级菜单声明;android ToolSpec 同构):key 逐字 = 导航契约
/// (首枚 "clipboard" = 剪切板页);icon = SF Symbol 名——iOS 图标单源
/// (android AppIcons ImageVector 表同位);label = 节点下缀 + 无障碍朗读。
struct ToolSpec: Equatable, Identifiable {
    let key: String
    let icon: String
    let label: String

    var id: String { key }
}

/// 悬浮球几何纯函数面(android ui/tools/BallGeometry.kt 同名直译):全函数
/// 无状态、零 SwiftUI 依赖。单位口径 = pt 数值浮点(android dp 数值同位),
/// 球径/吸边净空常量同单位——纯函数与物理像素解耦,跨机型口径恒定。
struct BallGeometry {

    /// 球径(pt;半透明圆点 48,brief 钉死)。
    static let ballSize: CGFloat = 48
    /// 吸边后球缘与屏幕缘的最小净空(pt;brief 钉死 8)。
    static let edgeInset: CGFloat = 8
    /// 位置档键(brief 钉死逐字;UserDefaults 单键,"x,y" 球心 pt,android
    /// SharedPreferences "tools" 档同键名跨端口径)。
    static let posKey = "tools_ball_pos"
    /// 显隐档键(android BallPosStore.ENABLED_KEY 同词;T7 设置面写)。
    static let enabledKey = "tools_ball_enabled"
    /// 环形菜单节点半径(pt;工具图标围绕中心核心放射)。
    static let ringRadius: CGFloat = 96
    /// 环形节点直径(pt;android RingNodeSize 52 同值)。
    static let ringNodeSize: CGFloat = 52
    /// 环形中心核心直径(pt;android CoreSize 44 同值)。
    static let coreSize: CGFloat = 44
    /// 球心距屏缘最小可达值 = 净空 + 半径(pt)。
    static let minCenter: CGFloat = edgeInset + ballSize / 2

    /// 吸边:球心 x + 容器宽 w(pt)→ 松手吸附的球心 x。归属 = 距左右吸附
    /// 位近者;恰在中线归右(确定性钉面);越界值吸附即钳制;容器宽不足
    /// 两侧吸附位可达(< 2×minCenter = 64pt)退化为水平居中。
    static func snapEdge(x: CGFloat, width: CGFloat) -> CGFloat {
        let right = width - minCenter
        if right < minCenter { return width / 2 }
        return x < width / 2 ? minCenter : right
    }

    /// 纵向钳制:球心 y 保持球体全部可见;容器容不下球时居中。
    static func clampY(_ y: CGFloat, span: CGFloat) -> CGFloat { clampAxis(y, span) }

    /// 横向钳制(与 clampY 同形对称;静置渲染/容器尺寸变化后保持可见)。
    static func clampX(_ x: CGFloat, span: CGFloat) -> CGFloat { clampAxis(x, span) }

    private static func clampAxis(_ v: CGFloat, _ span: CGFloat) -> CGFloat {
        if span < minCenter * 2 { return span / 2 }
        return min(max(v, minCenter), span - minCenter)
    }

    /// 环形菜单节点偏移:第 index/count 枚工具节点的圆上位置(相对环心,
    /// pt;自正上方起顺时针均布)。count=1 恒在正上方;count=2 上下对峙;
    /// 后续工具加枚自动均布。屏幕坐标 y 向下为正(x=cos、y=sin),起点
    /// -90° = (0,-radius) 正上,android 同锚面。
    static func ringNodeOffset(index: Int, count: Int, radius: CGFloat = ringRadius) -> CGPoint {
        guard count > 0 else { return .zero }
        let deg = -90.0 + 360.0 * Double(index) / Double(count)
        let rad = deg * Double.pi / 180
        return CGPoint(x: radius * CGFloat(cos(rad)), y: radius * CGFloat(sin(rad)))
    }

    /// 球心编码为档值(pt 数值,"x,y" 单行;decodePos 可逆;android
    /// encodePos 同格式——跨端/跨版本档值互读)。
    static func encodePos(x: CGFloat, y: CGFloat) -> String { "\(x),\(y)" }

    /// 档值 → 球心(pt);nil/空串/段数不为 2/任段非数或非有限(NaN/±Inf,
    /// Double("NaN") 解析得出值但进不得几何面——NaN 会击穿 min-max 钳制),
    /// 一律不猜返回 nil(损坏档 = 缺省位,不炸面)。
    static func decodePos(_ raw: String?) -> CGPoint? {
        guard let raw else { return nil }
        let parts = raw.split(separator: ",", omittingEmptySubsequences: false)
        guard parts.count == 2,
              let x = Double(parts[0]), let y = Double(parts[1]),
              x.isFinite, y.isFinite else { return nil }
        return CGPoint(x: x, y: y)
    }
}

/// 球体/节点玻璃描边色(视觉稿 .capsule 同源:浅黑 8% / 深白 20%;android
/// glassBorder 同值面,系统材质自适应明暗后描边随环境补对比)。
private func glassBorder(_ scheme: ColorScheme) -> Color {
    scheme == .dark ? Color.white.opacity(0.2) : Color.black.opacity(0.08)
}

/// 玻璃投影色(视觉稿 .capsule 同源:深蓝灰 14%;android glassShadow 同值)。
private let glassShadow = Color(
    red: 0x12 / 255.0, green: 0x16 / 255.0, blue: 0x28 / 255.0, opacity: 0.14)

/// 吸边落位动画时长(HistoryView histSnapDuration 同值;R1#1:裸赋值松手
/// 一帧瞬移半屏,包 easeOut 滑落——android dragEnd snap 同象)。
private let ballSnapDuration: TimeInterval = 0.2

/// 悬浮球工具集合入口(壳级 overlay;行为面见文件头文档)。
struct FloatingToolBall: View {
    /// 工具菜单(首枚「剪切板」= 契约 key;后续工具加枚自动均布)。
    let menu: [ToolSpec]
    /// 工具点按回调(先收起菜单再回调;壳侧按 key 接导航)。
    let onTool: (ToolSpec) -> Void

    /// 显隐档(V4-2m T7 设置面接线;缺省开)。
    @AppStorage(BallGeometry.enabledKey) private var ballEnabled = true
    /// 球位档("x,y" 球心 pt;缺省 "" = 未落位 → 右缘竖直中心)。
    @AppStorage(BallGeometry.posKey) private var posRaw = ""

    /// 球心现值(pt;nil = 未落位,渲染期自档回填)。拖动写此处,松手才
    /// 落档(拖动中不逐帧写 UserDefaults)。
    @State private var center: CGPoint?
    /// 菜单开合(球隐身/环形盘显隐单源)。
    @State private var menuOpen = false
    /// 拖动锚点(首帧球心;onChanged 期间 center = 锚点 + translation)。
    @State private var dragAnchor: CGPoint?
    /// 拖动进行中(渲染期钳制旁路:android 拖动不钳、松手才收,同口径)。
    @State private var dragging = false

    /// 点按判别阈值(pt 位移;Compose touch slop 同位)。
    private static let tapSlop: CGFloat = 10

    /// 拖动测量坐标系名(R2#5):钉在外层 ZStack(固定容器)上,手势以此
    /// 空间测量 translation——球自身 offset 平移不带动该空间,自反馈回路
    /// 断根(.local 空间随球动 = 球追自己,实测半程跟手 + 分裂闪烁;
    /// R1「不跟手」同病根,aca0e18 offset 化只改了可见性未除病)。
    private static let hostSpace = "ballHost"

    var body: some View {
        if ballEnabled {
            GeometryReader { proxy in
                content(in: proxy.size)
            }
            // 容器全屏(球可泊全屏;android fillMaxSize 同口径;键盘避让不
            // 垫——见文件头偏差记录)
            .ignoresSafeArea()
        }
    }

    @ViewBuilder
    private func content(in size: CGSize) -> some View {
        // topLeading 对齐 = 球锚定容器左上角(R1#1:拖动逐帧落位走 offset
        // 纯变换,不再逐帧重排包裹层;scrim 满铺/ToolRing .position 均与对
        // 齐无关,形态不变)
        ZStack(alignment: .topLeading) {
            if menuOpen {
                // scrim(android R6#2 用户选型 B 同值 28% 黑):任意点按收
                // 菜单;球/环形盘声明在后 = z 序更高,自身手势不受影响。
                // 瞬显瞬隐(android 无 scrim 动画,transition(.identity))。
                Rectangle()
                    .fill(Color.black.opacity(0.28))
                    .contentShape(Rectangle())
                    .onTapGesture { menuOpen = false }
                    .transition(.identity)
                // 屏幕居中环形工具盘(略高于几何中心 40pt = android「视觉
                // 重心」裁定携带;与球位置无关)
                ToolRing(menu: menu, onTool: handleTool, onCoreTap: { menuOpen = false })
                    .position(x: size.width / 2, y: size.height / 2 - 40)
                    .transition(.scale(scale: 0.6).combined(with: .opacity))
            }
            if !menuOpen {
                // 球(R6c 用户钦定形态:菜单开 = 原位隐身,菜单关 = 回原拖
                // 放位;球隐身无动画,android if !menuOpen 同口径)。落位 =
                // offset 变换式(R1#1:锚定左上角后平移到球心,拖动逐帧只走
                // 渲染变换;`.position` 布局式逐帧重排,真机帧落读作拖拽滞
                // 后——android Compose offset 同为变换式)
                BallFace()
                    .frame(width: BallGeometry.ballSize, height: BallGeometry.ballSize)
                    .contentShape(Circle())
                    .gesture(dragGesture(in: size))
                    .offset(
                        x: resolvedCenter(in: size).x - BallGeometry.ballSize / 2,
                        y: resolvedCenter(in: size).y - BallGeometry.ballSize / 2)
                    .transition(.identity)
                    .accessibilityLabel("工具")
                    .accessibilityAddTraits(.isButton)
            }
        }
        // R2#5:坐标空间钉固定容器(球拖动手势以此命名空间测量,见
        // ``FloatingToolBall/dragGesture(in:)``——默认 .local 空间随球每帧
        // 平移,translation 自反馈 = 半程跟手 + 分裂闪烁)。空间原点 =
        // ZStack topLeading = 容器 (0,0),与 ``center`` 同系同原点,锚点 +
        // translation 恒一致;空间尺寸随菜单开合变化不影响平移量测量。
        .coordinateSpace(name: FloatingToolBall.hostSpace)
        // 菜单出入场(android 进 180ms scale 0.6→1 + fade;出同面收敛单
        // 时长——见文件头偏差记录)
        .animation(.easeOut(duration: 0.18), value: menuOpen)
    }

    /// 球心落位(渲染期纯投影):拖动中 = 原值(android 拖动不钳,松手才
    /// 收);静置 = 钳回可视域(旋转等容器变化免显式回写);未落位 = 档位
    /// 恢复(损坏/缺席 = 缺省右缘竖直中心,android LaunchedEffect(container)
    /// 首测同口径)。
    private func resolvedCenter(in size: CGSize) -> CGPoint {
        guard size.width > 0, size.height > 0 else { return .zero }
        if let c = center {
            return dragging
                ? c
                : CGPoint(x: BallGeometry.clampX(c.x, span: size.width),
                          y: BallGeometry.clampY(c.y, span: size.height))
        }
        let saved = BallGeometry.decodePos(posRaw)
        let sx = saved?.x ?? size.width
        let sy = saved?.y ?? size.height / 2
        return CGPoint(
            x: BallGeometry.snapEdge(x: sx, width: size.width),
            y: BallGeometry.clampY(sy, span: size.height))
    }

    /// 拖/点合一手势(android detectDragGestures + detectTapGestures 双检
    /// 合并——见文件头偏差记录):位移 < slop 判点按开菜单;否则松手吸边
    /// + 钳制 + 落档(android dragEnd 同序)。
    /// 坐标空间 = ``FloatingToolBall/hostSpace``(R2#5 钉固定容器):默认
    /// .local 空间锚在球视图自身,球随 offset 每帧平移即测量原点随之平移
    /// →「手指动 d,球挪 d,下一帧测得 d-Δ」的自反馈——实测球以约半速
    /// 追手 + 逐帧抖动呈分裂闪烁。钉在固定容器后 translation = 手指真实
    /// 位移,``center``(同系同原点)锚点 + translation 直读一致;
    /// onEnded 同一语义面(slop 判距/吸边钳制均消费 translation/center,
    /// 随空间修正一并归真,别无改动)。
    private func dragGesture(in size: CGSize) -> some Gesture {
        DragGesture(minimumDistance: 0, coordinateSpace: .named(Self.hostSpace))
            .onChanged { value in
                let anchor: CGPoint
                if let a = dragAnchor {
                    anchor = a
                } else {
                    anchor = resolvedCenter(in: size)
                    dragAnchor = anchor
                    dragging = true
                }
                center = CGPoint(
                    x: anchor.x + value.translation.width,
                    y: anchor.y + value.translation.height)
            }
            .onEnded { value in
                defer {
                    dragAnchor = nil
                    dragging = false
                }
                let moved = hypot(value.translation.width, value.translation.height)
                guard moved >= Self.tapSlop else {
                    // 点按:开菜单(球隐身 + 居中环形盘)
                    menuOpen = true
                    return
                }
                guard let cur = center else { return }
                let snapped = CGPoint(
                    x: BallGeometry.snapEdge(x: cur.x, width: size.width),
                    y: BallGeometry.clampY(cur.y, span: size.height))
                // 吸边滑落(R1#1:裸赋值 = 一帧瞬移半屏;histSnap 同炉 easeOut)
                withAnimation(.easeOut(duration: ballSnapDuration)) { center = snapped }
                posRaw = BallGeometry.encodePos(x: snapped.x, y: snapped.y)
            }
    }

    /// 工具点按:先收起再回调(android 同序;回调按 key 接导航)。
    private func handleTool(_ spec: ToolSpec) {
        menuOpen = false
        onTool(spec)
    }
}

/// 球体本体:48pt 圆(thinMaterial 半透明 = SynshuBars 毛玻璃同语言)+
/// 中央百宝箱字形(R3#3 双端统一「百宝工具箱」:shippingbox.fill = SF 目录
/// 在册(iOS 14+;mac CoreGlyphs plist + NSImage(systemSymbolName:) 双探针
/// OK,候选序 shippingbox.fill > archivebox.fill > gift.fill 取首;
/// android AppIcons.toolBall = Inventory2 同位)。菜单开时球本体隐身,关闭
/// 叉由中心核心承担,android BallFace 同位。
private struct BallFace: View {
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        ZStack {
            Circle().fill(.thinMaterial)
            Image(systemName: "shippingbox.fill")
                .font(.system(size: 22, weight: .medium))
                .foregroundStyle(Color.accentColor)
        }
        .overlay(Circle().strokeBorder(glassBorder(scheme), lineWidth: 1))
        .shadow(color: glassShadow, radius: 8)
    }
}

/// 环形工具盘(android ToolRing 同构):中心核心(球的化身——点按关盘,
/// 字形 = 关闭叉)+ 工具节点圆上均布(自正上方顺时针,
/// ``BallGeometry/ringNodeOffset(index:count:radius:)`` 同源);节点 =
/// 圆形毛玻璃 + 字形(accent)+ 下缀标签。单工具恒在正上方——后续工具
/// 加枚自动均布。
private struct ToolRing: View {
    let menu: [ToolSpec]
    let onTool: (ToolSpec) -> Void
    var onCoreTap: () -> Void = {}

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        ZStack {
            // 中心核心(R6c:球的化身;点按关盘)
            core
            // 工具节点(圆上均布,ZStack 居中对齐 + offset 落圆点位)
            ForEach(Array(menu.enumerated()), id: \.element.id) { index, spec in
                ToolNode(spec: spec, action: { onTool(spec) })
                    .offset(nodeOffset(index: index))
            }
        }
        .frame(
            width: BallGeometry.ringRadius * 2 + 80,
            height: BallGeometry.ringRadius * 2 + 80) // 环外接方 + 标签余量
    }

    private func nodeOffset(index: Int) -> CGSize {
        let p = BallGeometry.ringNodeOffset(index: index, count: menu.count)
        return CGSize(width: p.x, height: p.y)
    }

    private var core: some View {
        ZStack {
            Circle().fill(.thinMaterial)
            Image(systemName: "xmark")
                .font(.system(size: 18))
                .foregroundStyle(.secondary)
        }
        .frame(width: BallGeometry.coreSize, height: BallGeometry.coreSize)
        .overlay(Circle().strokeBorder(glassBorder(scheme), lineWidth: 1))
        .shadow(color: glassShadow, radius: 4)
        .contentShape(Circle())
        .onTapGesture(perform: onCoreTap)
        .accessibilityLabel("收起菜单")
    }
}

/// 环上工具节点:52pt 圆形毛玻璃 + 字形(accent,22pt)+ 下缀标签
/// (10pt medium,android RingNode/label 同值面)。
private struct ToolNode: View {
    let spec: ToolSpec
    let action: () -> Void

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(spacing: 4) {
            ZStack {
                Circle().fill(.thinMaterial)
                Image(systemName: spec.icon)
                    .font(.system(size: 22))
                    .foregroundStyle(Color.accentColor)
            }
            .frame(
                width: BallGeometry.ringNodeSize,
                height: BallGeometry.ringNodeSize)
            .overlay(Circle().strokeBorder(glassBorder(scheme), lineWidth: 1))
            .shadow(color: glassShadow, radius: 4)
            Text(spec.label)
                .font(.system(size: 10, weight: .medium))
                .foregroundStyle(Color.primary)
        }
        .contentShape(Rectangle())
        .onTapGesture(perform: action)
        .accessibilityLabel(spec.label)
    }
}
