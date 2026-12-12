/// 剪切板历史页(V4-2m iOS T4;android ui/clipboard/ClipHistory.kt 移动端
/// 镜像,PC HistoryPage 同语义,spec §2.2):
/// - 工具条 = kind 片四臂(全部/文字/文件/图片,**客户端过滤零 RPC**,
///   ``ClipHistFilter``/``filterByKind`` 注钉面)+ 搜索框(输入即时上面,
///   effective q 尾沿 300ms 去抖后整拉,VM 承担);
/// - 列表 = 按天分组粘头 LazyVStack(今天/昨天/yyyy-MM-dd,``groupByDay``
///   纯函数;pinnedViews 粘顶)+ 行(kind 字形 + 一行摘要 + 设备点/名 +
///   相对时间)+ 滚动到底续载(倒数 2 行/页脚可见即拉,offset 位置游标,
///   VM 承担)+ 页脚计数(已加载 X/Y 条,total = daemon 过滤后计数,kind 片
///   不作用,PC 同口径);组头可折叠(R6l#1 用户钦定,折叠集 @AppStorage
///   跨会话保持——控制器裁定);
/// - 行展开 = 文字全文(clipGet 仅截断条目发,LRU 50 会话缓存,预览文本恒
///   兜底)/ 文件清单(全名单内滚 + 前 4 缩略格共享 ``ClipThumbImage``)/
///   位图居中渲染(thumbs[0],限高 contain);展开行钮排(复制/保存到相册/
///   设为最新)T5 已全走 ``ClipActions`` 收口(单槽在途 busy,在途全钮
///   禁用;成功收起展开 + 回顶 + toast)——android ClipActionHub 同构;
/// - 左滑删除 = 自绘定宽揭示(68pt 停驻不滑到最左,DragGesture + snap,
///   控制器裁定——SwiftUI .swipeActions 即揭即散无定宽停驻面):点揭示钮
///   才删(确认直达无确认框,PC 同裁),clipDelete 成功本地摘行 + toast
///   「已删除」;失败 toast「删除失败」保行;展开态禁滑(android R6j#1b
///   同裁);单揭示互斥 + **直控收口**(揭示行注册收缩闭包,点他行/组头
///   直调——android R6k 零信号传播链同构);揭示 5s 无动作自动收回(R6i)。
///
/// **偏差记录**(android 检测器差):detectHorizontalDragGestures 横向专检
/// → SwiftUI DragGesture 全向 + 「横向位移主导」门(纵向让 ScrollView 滚动;
/// 本 App 浏览页曾有自绘滑行与滚动 pan 争用的真机教训,见 Common/
/// ListRows.swift——本面真机复验落后续实机波,评审注意)。
/// 归属设备恒显 origin_device(R4r);点名/点色 = devices 快照投影,缺该
/// 设备回退裸 id/中性点色(当前页同口径)。空态三词:暂无历史条目 /
/// 加载中…(过滤后无可见行但未装尽,自动续载在追)/ 无匹配条目(装尽仍
/// 无命中;PC 三分词同构)。

import MTDSSKit
import SwiftUI

// MARK: - 常量(android ClipHistory.kt 同值直译)

/// 续载触发余量(倒数 2 行可见即拉,视口不足一屏也覆盖;android
/// LOAD_MORE_TAIL 同值)。
private let histLoadMoreTail = 2
/// 展开正文高帽(PC FULL_BLOCK_MAX_PX 200 同值;全文/名单内滚)。
private let histFullBlockMax: CGFloat = 200
/// 文件展开缩略格数帽(裁定 ≤4;共享进程缩略缓存去重)。
private let histFileThumbTiles = 4
/// 位图展开限高(PC ImageExpandedBody maxHeight 260 同值)。
private let histImageMaxHeight: CGFloat = 260
/// 文件缩略格边长。
private let histThumbTileSize: CGFloat = 56
/// 左滑揭示宽(android SwipeButtonWidth 68 同值;停驻不滑到最左,R6e)。
private let histRevealWidth: CGFloat = 68
/// 揭示自动收回延时(R6i 用户钦定:5s 无点按 = 用户不想删,防误触)。
private let histRevealAutoCollapseNs: UInt64 = 5_000_000_000
/// 滑面回弹/收口动画时长(android tween 200 同值)。
private let histSnapDuration: TimeInterval = 0.2
/// 展开行全文取数限时(IpcClient 无内建超时;ClipboardViewModel.callTimeout
/// 同值 10s——internal 不可见,本文件同值直书)。
private let histFullTextTimeout: TimeInterval = 10

// MARK: - 页面

/// 历史页(壳内剪切板页「历史」签调用;VM 由屏面持有,ipc = 展开行全文/
/// 缩略图取数缝,动作收口 ``ClipActions`` 壳持单实例——busy/toast 单槽
/// 两页共槽,置顶/删除/动作反馈同槽)。
struct HistoryView: View {
    @ObservedObject var vm: ClipboardViewModel
    let ipc: IpcClient
    /// 动作收口(壳持有单实例;busy/toast 单槽在 hub——android hub.busy
    /// 同构,T5)。
    @ObservedObject var actions: ClipActions

    /// 展开单行互斥(页面态;PC expandedId 同构)。
    @State private var expandedId: String?
    /// R6k 直控收口槽:当前揭示行的收缩动作(揭示行注册/收口时清;点任何
    /// 行 → 本面直调——零信号传播链,确定性行为)。槽带属主 id:LazyVStack
    /// 回收只在属主行自身离场时清槽(R1#3 硬化——他行滚出视口不得误清在揭
    /// 示行的登记面,悬空闭包同防;revealedId 互斥槽全写无读,已整除)。
    @State private var collapseReveal: (owner: String, collapse: () -> Void)?
    /// 折叠组集(@AppStorage 跨会话保持;换行分隔——组标签无换行字)。
    @AppStorage("clip.history.collapsedGroups") private var collapsedRaw = ""

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            if vm.histLoadFailed {
                errorFace
            } else if vm.histLoading && vm.histEntries.isEmpty {
                centerFace("加载中…")
            } else if vm.histGroups.isEmpty {
                emptyFace
            } else {
                listView
            }
        }
        .task { await vm.histEnsureLoaded() }
        // 过滤/搜索后无可见行而未装尽 → 自动续载在追(滚动面无从触发;PC
        // 钉面补丁同构。键面装载态全量,任一翻新即重判——VM 闸再拦一道)
        .task(id: autoLoadKey) {
            guard vm.histGroups.isEmpty, !vm.histLoading, !vm.histLoadFailed,
                !vm.histEndReached, vm.histEntries.count < vm.histTotal else { return }
            await vm.histLoadMore()
        }
    }

    // MARK: 工具条(kind 片 + 搜索;全分态常驻,PC 同)

    private var toolbar: some View {
        HStack(spacing: 6) {
            ForEach(ClipHistFilter.allCases, id: \.self) { f in
                chip(f)
            }
            Spacer(minLength: 8)
            searchField
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    /// kind 片(选中 = chrome 底 + 主色粗体;切换零 RPC 即时重投影)。
    private func chip(_ f: ClipHistFilter) -> some View {
        let active = vm.histFilter == f
        return Button {
            vm.histSetFilter(f)
        } label: {
            Text(f.label)
                .font(.system(size: 12, weight: active ? .semibold : .regular))
                .foregroundStyle(active ? Color.accentColor : Color.secondary)
                .padding(.horizontal, 11)
                .padding(.vertical, 5)
                .background(
                    active ? Color(uiColor: .secondarySystemBackground) : Color.clear,
                    in: Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text(f.label))
        .accessibilityAddTraits(active ? .isSelected : [])
    }

    /// 搜索框(PC searchStyle 同形:细边圆角;输入即时上面,去抖在 VM)。
    private var searchField: some View {
        TextField("搜索历史…", text: Binding(
            get: { vm.histQInput },
            set: { vm.histSetQInput($0) }))
            .font(.system(size: 12.5))
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .padding(.horizontal, 8)
            .frame(height: 30)
            .frame(maxWidth: .infinity)
            .overlay(
                RoundedRectangle(cornerRadius: 9)
                    .strokeBorder(Color(uiColor: .separator), lineWidth: 1))
    }

    // MARK: 列表(分组粘头 + 行 + 页脚)

    private var listView: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0, pinnedViews: [.sectionHeaders]) {
                    ForEach(vm.histGroups, id: \.label) { group in
                        Section {
                            if !collapsedGroups.contains(group.label) {
                                ForEach(group.entries, id: \.id) { entry in
                                    HistRow(
                                        entry: entry,
                                        nowMs: vm.histNow,
                                        deviceName: nameById[entry.originDevice]
                                            ?? entry.originDevice,
                                        dotColor: colorById[entry.originDevice]
                                            ?? Color(uiColor: .systemGray),
                                        ipc: ipc,
                                        expanded: expandedId == entry.id,
                                        nearTail: tailIds.contains(entry.id),
                                        busy: actions.busy,
                                        onToggle: { handleRowTap(entry.id) },
                                        onDelete: { handleDelete(entry) },
                                        onCopy: { actions.dispatch(.copy, entry: entry) },
                                        onGallery: { actions.dispatch(.gallery, entry: entry) },
                                        onNewest: {
                                            handleNewest(entry) {
                                                proxy.scrollTo(
                                                    "h:\(vm.histGroups.first?.label ?? "")",
                                                    anchor: .top)
                                            }
                                        },
                                        onRegisterCollapse: {
                                            collapseReveal = $0.map {
                                                (owner: entry.id, collapse: $0)
                                            }
                                        },
                                        onLoadMore: { Task { await vm.histLoadMore() } })
                                        // LazyVStack 回收:揭示行离场即清其登记面
                                        // (悬空闭包防;属主面内守卫,他行离场不动槽)
                                        .onDisappear {
                                            if collapseReveal?.owner == entry.id {
                                                collapseReveal = nil
                                            }
                                        }
                                }
                            }
                        } header: {
                            HistGroupHeader(
                                label: group.label,
                                count: group.entries.count,
                                collapsed: collapsedGroups.contains(group.label),
                                onToggle: {
                                    // 组头点击同时收当前左滑揭示行(onToggle 纪律同)
                                    collapseReveal?.collapse()
                                    collapseReveal = nil
                                    toggleGroup(group.label)
                                })
                                .id("h:\(group.label)")
                        }
                    }
                    histFooter
                }
            }
        }
    }

    /// 页脚计数(total = daemon 过滤后全量计数,kind 片不作用;q 作用)。
    /// 可见即触发续载(VM 闸防重发;倒数 2 行触发面的兜底面)。
    private var histFooter: some View {
        Text("已加载 \(vm.histEntries.count)/\(vm.histTotal) 条")
            .font(.system(size: 11))
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .onAppear { Task { await vm.histLoadMore() } }
    }

    /// 续载触发面:倒数 2 行可见即拉(android LOAD_MORE_TAIL 同值)。
    private var tailIds: Set<String> {
        guard !vm.histEntries.isEmpty else { return [] }
        return Set(vm.histEntries.suffix(histLoadMoreTail).map(\.id))
    }

    /// 自动续载重判键(分组空面相关装载态全量;任一翻新即重跑追页闸)。
    private var autoLoadKey: String {
        "\(vm.histGroups.count)|\(vm.histEntries.count)|\(vm.histTotal)|"
            + "\(vm.histLoading)|\(vm.histLoadFailed)|\(vm.histEndReached)"
    }

    // MARK: 行为收口

    /// 行点按:先直调揭示行收缩(确定性,零信号链),再翻展开(android
    /// R6k 同构:点他行 = 收前行滑面 + 翻本行展开)。
    private func handleRowTap(_ id: String) {
        collapseReveal?.collapse()
        collapseReveal = nil
        expandedId = expandedId == id ? nil : id
    }

    /// 左滑删除(点揭示钮确认直达):成功 toast「已删除」(行随本地摘行
    /// 离场);失败 toast「删除失败」保行;在途被闸 = 未尝试,免误导 toast。
    private func handleDelete(_ entry: ClipEntry) {
        Task {
            let (ok, attempted) = await vm.deleteHist(entry.id)
            if ok {
                actions.toast = "已删除"
            } else if attempted {
                actions.toast = "删除失败"
            }
        }
    }

    /// 置顶(「设为最新」,展开行钮):走 ``ClipActions`` hub 单槽(在途
    /// 新点按吞,toast 归 hub);成功收起展开 + 回顶(PC onMakeNewest
    /// 整单重拉后 scrollTo top 同构,onSettled 回调收口)。
    private func handleNewest(_ entry: ClipEntry, scrollTop: @escaping () -> Void) {
        actions.makeNewest(entry) { ok in
            guard ok else { return }
            expandedId = nil
            scrollTop()
        }
    }

    // MARK: 折叠组集(@AppStorage 跨会话)

    private var collapsedGroups: Set<String> {
        Set(collapsedRaw.components(separatedBy: "\n").filter { !$0.isEmpty })
    }

    private func toggleGroup(_ label: String) {
        var set = collapsedGroups
        if set.contains(label) {
            set.remove(label)
        } else {
            set.insert(label)
        }
        collapsedRaw = set.sorted().joined(separator: "\n")
    }

    // MARK: 设备投影(卡面同口径)

    /// 设备点名投影(R4r:行面恒 origin_device;快照缺 = 裸 id 兜底)。
    private var nameById: [String: String] {
        Dictionary(
            vm.devices.map { ($0.deviceId, $0.name ?? $0.deviceId) },
            uniquingKeysWith: { first, _ in first })
    }

    /// 设备点色投影(FavoritesPalette 64 色色板,created_at 序取位——android
    /// deviceColorHexMap 同算法 Kit 单源;快照缺 = 中性点色兜底)。
    private var colorById: [String: Color] {
        FavoritesPalette.colorMap(devices: vm.devices).mapValues { clipPaletteColor($0) }
    }

    // MARK: 分态面(PC HistoryPage 同序:错误/装载中/空组)

    private var errorFace: some View {
        VStack(spacing: 8) {
            Text("加载失败")
                .font(.system(size: 12.5))
                .foregroundStyle(.secondary)
            Button("重试") {
                Task { await vm.histReload() }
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

    /// 历史空态三词(PC 同构):史内无条目(total=0)→「暂无历史条目」;
    /// 过滤/搜索后无可见行但未装尽 →「加载中…」(自动续载在追,不会久停);
    /// 装尽仍无命中 →「无匹配条目」。
    private var emptyFace: some View {
        centerFace(
            vm.histTotal == 0
                ? "暂无历史条目"
                : (vm.histEntries.count < vm.histTotal ? "加载中…" : "无匹配条目"))
    }
}

// MARK: - 日期组头(粘顶 + 可折叠)

/// 日期组头(R6l#1 用户钦定折叠;点按切换;折叠时右示「▸ N」组内条数)。
private struct HistGroupHeader: View {
    let label: String
    let count: Int
    let collapsed: Bool
    let onToggle: () -> Void

    var body: some View {
        Button(action: onToggle) {
            HStack {
                Text(label)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                Text(collapsed ? "▸ \(count)" : "▾")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 7)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(Color(uiColor: .systemBackground)) // 粘头不透底(行从底下滚过)
        .overlay(alignment: .bottom) {
            Rectangle()
                .fill(Color(uiColor: .separator).opacity(0.5))
                .frame(height: 0.5)
        }
        .accessibilityLabel(Text(collapsed ? "展开 \(label)" : "收起 \(label)"))
    }
}

// MARK: - 行(左滑揭示删除 + 收起面 + 展开面)

/// 历史行:左滑删除底(自绘定宽揭示,68pt 停驻)+ 收起面(kind 字形 +
/// 一行摘要 + 设备点名 + 相对时间,R6f#4 大字面)/ 展开面(元行副题 +
/// kind 三分支 + 行动钮排)。删除成功行随本地摘行离场;失败 toast + 滑回
/// (保行,裁定)。展开态禁左滑(拖拽面不挂,android R6j#1b 同裁)。
private struct HistRow: View {
    let entry: ClipEntry
    /// 相对时间基准(装载时刻;整拉成功即冻结,不逐帧抖动)。
    let nowMs: Int64
    /// origin_device 投影点名(快照缺 = 裸 id,调用侧兜底)。
    let deviceName: String
    /// origin_device 投影点色(色板缺 = 中性点色,调用侧兜底)。
    let dotColor: Color
    let ipc: IpcClient
    let expanded: Bool
    /// 倒数 2 行触发续载(可见即拉;VM 闸防重发)。
    let nearTail: Bool
    /// 动作在途(全钮禁用;hub 单槽——android hub.busy 同构)。
    let busy: Bool
    let onToggle: () -> Void
    let onDelete: () -> Void
    /// 「复制」(文字/位图行;hub .copy 按 kind 分文写板/图写板)。
    let onCopy: () -> Void
    /// 「保存到相册」(位图行)。
    let onGallery: () -> Void
    let onNewest: () -> Void
    /// R6k 直控收口注册面(揭示时注册收缩动作/收口时清)。
    let onRegisterCollapse: ((() -> Void)?) -> Void
    /// 续载触发(倒数 2 行可见时调用)。
    let onLoadMore: () -> Void

    var body: some View {
        Group {
            if expanded {
                rowFace // 展开态:拖拽面不挂(禁左滑)
            } else {
                ClipSwipeReveal(
                    onDelete: handleDeleteTap,
                    onRegisterCollapse: onRegisterCollapse
                ) {
                    rowFace
                }
            }
        }
        .onAppear {
            guard nearTail else { return }
            onLoadMore()
        }
    }

    /// 行面(R6#5 根修:不透明满铺底——红删底恒在前景之下,铺底后红只在
    /// 左滑位移时露出,原设计语义)。
    private var rowFace: some View {
        VStack(spacing: 0) {
            headerRow
            if expanded {
                expandedBody
            }
        }
        .background(Color(uiColor: .systemBackground))
    }

    /// 收起面头行(点按翻展开;R6f#4 字面:主 15/次 13/时间 12.5/纵向 12)。
    private var headerRow: some View {
        HStack(spacing: 9) {
            Image(systemName: Self.kindGlyph(entry.kind))
                .font(.system(size: 18))
                .foregroundStyle(.secondary)
            Text(Self.rowSnippet(entry))
                .font(.system(size: 15))
                .foregroundStyle(Color.primary)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
            Circle()
                .fill(dotColor)
                .frame(width: 7, height: 7)
            Text(deviceName)
                .font(.system(size: 13))
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: 110)
            Text(relTime(ms: entry.lastCopiedMs, now: nowMs))
                .font(.system(size: 12.5))
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 12)
        .contentShape(Rectangle())
        .onTapGesture { onToggle() }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(Text("\(Self.rowSnippet(entry)),\(deviceName),\(relTime(ms: entry.lastCopiedMs, now: nowMs))"))
        .accessibilityAddTraits(expanded ? [] : .isButton)
        .accessibilityHint(Text(expanded ? "收起" : "展开"))
    }

    /// 展开面(元行副题 + kind 三分支 + 行动钮排;chrome 身圆角内嵌)。
    private var expandedBody: some View {
        VStack(alignment: .leading, spacing: 8) {
            // 元行唯此一处(clipSubtitle zh 单源;PC metaLine 同位)
            Text(clipSubtitle(entry))
                .font(.system(size: 11))
                .foregroundStyle(.secondary)
                .lineLimit(1)
            switch entry.kind {
            case .text:
                ClipTextFullBody(entry: entry, ipc: ipc)
            case .files:
                ClipFilesBody(entry: entry, ipc: ipc)
            case .image:
                ClipImageBody(entry: entry, ipc: ipc)
            }
            actionRow
        }
        .padding(10)
        .background(
            Color(uiColor: .secondarySystemBackground),
            in: RoundedRectangle(cornerRadius: 8))
        .padding(EdgeInsets(top: 0, leading: 8, bottom: 6, trailing: 8))
    }

    /// 行动动作钮(icon-only 右下,卡面同语言 ⧉复制/⤒置顶):文字/位图行
    /// 「复制」(文件行无——手机无文件剪贴板,spec §4 口径)+ 位图行
    /// 「保存到相册」(R6h#4 用户钦定,卡面同款)+ 全行「设为最新」。在途
    /// 全钮禁用(hub 单槽);T5 已接线——复制/保存走 ``ClipActions``
    /// hub(平台写入面:UIPasteboard/PHPhotoLibrary)。
    private var actionRow: some View {
        HStack(spacing: 7) {
            Spacer(minLength: 0)
            switch entry.kind {
            case .text:
                ClipHistIconButton(icon: "doc.on.doc", label: "复制", enabled: !busy) {
                    onCopy()
                }
            case .image:
                ClipHistIconButton(icon: "doc.on.doc", label: "复制", enabled: !busy) {
                    onCopy()
                }
                // R2#2:合法 SF Symbol(卡面同款;旧「photo.on.rectangle.ios」
                // 不在目录 = 空字形钮,android AppIcons.actionGallery 同位)
                ClipHistIconButton(
                    icon: "photo.on.rectangle", label: "保存到相册", enabled: !busy
                ) {
                    onGallery()
                }
            case .files:
                EmptyView()
            }
            ClipHistIconButton(icon: "arrow.up", label: "设为最新", enabled: !busy) {
                onNewest()
            }
        }
        .padding(.top, 4) // 与正文拉开净距,防浏览性点按误触钮(android R6d 同)
    }

    /// 删除执行体(点揭示钮;滑面复位由揭示行收口 collapse() 承担,行随
    /// 本地摘行离场/失败保行已收位)。
    private func handleDeleteTap() {
        onDelete()
    }

    /// 收起行摘要(text = 预览文本;files/image = clipSubtitle 词面,裁定)。
    static func rowSnippet(_ e: ClipEntry) -> String {
        switch e.kind {
        case .text: return e.text ?? ""
        case .files, .image: return clipSubtitle(e)
        }
    }

    /// 行首 kind 字形(ClipCards 字形同炉:文字=文档/文件=目录/图片=相机)。
    static func kindGlyph(_ kind: ClipKind) -> String {
        switch kind {
        case .text: return "doc.text"
        case .files: return "folder.fill"
        case .image: return "camera"
        }
    }
}

/// 历史展开行 icon-only 动作钮(R6b:卡面 ClipIconButton 同形,30pt 圆角方)。
private struct ClipHistIconButton: View {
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
                    in: RoundedRectangle(cornerRadius: 9))
                .contentShape(RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.5)
        .accessibilityLabel(Text(label))
    }
}

// MARK: - 左滑定宽揭示行(android SwipeRevealRow 移植)

/**
 * 左滑定宽揭示(R6e/R6f#3/R6i/R6k 裁定面;控制器裁定:offset 自绘滑面,
 * 非 .swipeActions——原生滑动即揭即散,无定宽停驻面):
 * - 前景行不透明满铺(R6e 根修:红删底只在滑开时露出),offset 位移揭示
 *   定宽 68pt **停驻**(不滑到最左),松手落最近锚点(揭示/回弹),不触发
 *   动作;点揭示钮才删;
 * - 揭示 5s 无动作自动收回(R6i;LaunchedEffect(offsetX) 逐帧重起计时
 *   同象 = task(id: offsetX) 逐帧重跑);
 * - 收口三面共用 ``collapse()``(松手回弹到收位/他行点按直调注册闭包/
 *   5s 自动回收)——注册面由父面直调,零信号传播链(R6k)。
 *
 * **偏差记录**(android detectHorizontalDragGestures 横向专检):SwiftUI
 * DragGesture 全向 + 「横向位移主导」门,行手势 simultaneous 挂载(纵向
 * 触点恒达 ScrollView 滚动;R1#3 根修面见前景行挂载点注释)。
 */
private struct ClipSwipeReveal<Content: View>: View {
    let onDelete: () -> Void
    /// 直控收口注册面(揭示时注册收缩动作/收口时清)。
    let onRegisterCollapse: ((() -> Void)?) -> Void
    @ViewBuilder let content: () -> Content

    @State private var offsetX: CGFloat = 0
    @State private var dragging = false
    @State private var dragStartOffset: CGFloat = 0

    var body: some View {
        ZStack(alignment: .trailing) {
            // 背景:删除钮贴尾缘(揭示宽 68;红底白垃圾桶字形,确认直达)
            Button(action: handleDeleteTap) {
                Image(systemName: "trash")
                    .font(.system(size: 18, weight: .medium))
                    .foregroundStyle(.white)
                    .frame(width: histRevealWidth)
                    .frame(maxHeight: .infinity)
            }
            .buttonStyle(.plain)
            .background(Color(uiColor: .systemRed))
            .accessibilityLabel(Text("删除"))
            // 前景行(offset 位移揭示;不透明满铺遮住红删底)。行手势改
            // simultaneous 挂载(R1#3:`.gesture` 声明即认领——全向 ≥12pt 任
            // 一方向成立即吞滚动触点,横向主导门在 onChanged 才判救不回;
            // simultaneous 与滚动并存,纵向触点恒达 ScrollView,横向主导才
            // 接管揭示;BrowseView R6 评审 I-2 同案)。
            content()
                .background(Color(uiColor: .systemBackground))
                .offset(x: offsetX)
                .simultaneousGesture(dragGesture)
        }
        .task(id: offsetX) {
            // R6i 自动回收:揭示后 5s 无点按 = 用户不想删(拖拽/动画逐帧重
            // 跑本任务,计时恒从最后一次位移起算——android 同象)
            guard offsetX != 0 else { return }
            try? await Task.sleep(nanoseconds: histRevealAutoCollapseNs)
            guard !Task.isCancelled, !dragging, offsetX != 0 else { return }
            collapse()
        }
    }

    /// 横向拖拽自绘(纵向主导不接管 = 让列表滚动;拖拽只触揭示锚点)。
    private var dragGesture: some Gesture {
        DragGesture(minimumDistance: 12)
            .onChanged { value in
                if !dragging {
                    guard abs(value.translation.width) > abs(value.translation.height)
                    else { return } // 纵向位移主导:滚动面优先(偏差记录)
                    dragging = true
                    dragStartOffset = offsetX
                }
                offsetX = min(max(dragStartOffset + value.translation.width, -histRevealWidth), 0)
            }
            .onEnded { _ in
                guard dragging else { return }
                dragging = false
                // 无全滑:松手落最近锚点(揭示/回弹),不触发动作(android 同)
                let target: CGFloat = offsetX < -histRevealWidth / 2 ? -histRevealWidth : 0
                withAnimation(.easeOut(duration: histSnapDuration)) { offsetX = target }
                if target != 0 {
                    onRegisterCollapse { collapse() }
                } else {
                    onRegisterCollapse(nil)
                }
            }
    }

    /// 收口(滑回收位;他行点按直调/5s 自动回收共用;在收位零动作)。
    private func collapse() {
        guard offsetX != 0 else { return }
        withAnimation(.easeOut(duration: histSnapDuration)) { offsetX = 0 }
        onRegisterCollapse(nil)
    }

    /// 删除(点揭示钮):先收滑面再删(行随本地摘行离场/失败保行已收位)。
    private func handleDeleteTap() {
        collapse()
        onDelete()
    }
}

// MARK: - 展开身三分支

/// 展开行文字全文缓存(clipGet 结果;PC fullTextCache 同炉:同 id 文字条目
/// 全文不可变,成功才入缓,帽 50 访问序 LRU,展开往返不重取;失败不入缓
/// ——传输错重试可得,负缓存只该给缩略图的防风暴面。T5 ClipActions 截断
/// 文字复制同一取数面(复制必须是全量,模块级共享)。
final class ClipFullTextLoader: @unchecked Sendable {
    static let shared = ClipFullTextLoader()
    private let lock = NSLock()
    private var order: [String] = []
    private var map: [String: String] = [:]
    /// 缓存帽(条;PC FULL_TEXT_CACHE_CAP 同值)。
    private let cap = 50

    /// 组合期直读(命中即全文,零 RPC;命中刷新访问序)。
    func peek(_ id: String) -> String? {
        lock.withLock {
            guard let hit = map[id] else { return nil }
            touch(id)
            return hit
        }
    }

    /// 取全文(命中零 RPC;失败 = nil 不入缓,预览文本兜底)。guard 条件内
    /// 不挂尾闭包(Swift 解析器不认——条件尾闭包需显式括号,故先赋值再守卫)。
    func load(ipc: IpcClient, id: String) async -> String? {
        if let hit = peek(id) { return hit }
        let fetched = try? await RpcGuard.withTimeout(
            seconds: histFullTextTimeout,
            { try await ipc.clipGet(id: id) })
        guard let text = fetched else { return nil }
        lock.withLock {
            if map[id] == nil {
                map[id] = text
                order.append(id)
            }
            while order.count > cap {
                map.removeValue(forKey: order.removeFirst())
            }
            touch(id)
        }
        return text
    }

    /// 访问序刷新(LRU;调用方持锁)。
    private func touch(_ id: String) {
        order.removeAll { $0 == id }
        order.append(id)
    }
}

/**
 * 文字展开身:全文块(仅截断条目发 clipGet,``ClipFullTextLoader`` 会话
 * 缓存,命中零发);预览文本恒兜底(full 未决/失败回落 list 页预览——
 * 取数中/失败不空块,评审 R1-2 同构),小字缀在块下。块高帽内滚
 * (ViewThatFits:矮内容不撑满高帽,android heightIn(max) 同象)。
 */
private struct ClipTextFullBody: View {
    let entry: ClipEntry
    let ipc: IpcClient

    @State private var full: String?
    @State private var failed = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ViewThatFits(in: .vertical) {
                fullText
                ScrollView {
                    fullText
                        .padding(.trailing, 4) // 内滚右缘净距(滚动条位)
                }
                .frame(height: histFullBlockMax)
            }
            if entry.textTruncated && full == nil {
                Text(failed ? "全文加载失败" : "全文加载中…")
                    .font(.system(size: 11))
                    .foregroundStyle(failed ? Color(uiColor: .systemRed) : Color.secondary)
            }
        }
        .task(id: entry.id) {
            guard entry.textTruncated, full == nil else { return }
            if let hit = ClipFullTextLoader.shared.peek(entry.id) {
                full = hit
                return
            }
            if let got = await ClipFullTextLoader.shared.load(ipc: ipc, id: entry.id) {
                full = got
            } else {
                failed = true
            }
        }
    }

    private var fullText: some View {
        Text(full ?? (entry.text ?? ""))
            .font(.system(size: 12.5))
            .lineSpacing(7)
            .foregroundStyle(Color.primary)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/**
 * 文件展开身:缩略格带(前 4 格,张数 = min(thumbsN, files.count, 4),经
 * 共享 ``ClipThumbImage`` 进程缓存)+ 全名单(name+size 行,daemon 收录帽
 * ≤64,超帽内滚——ViewThatFits 矮名单不撑满高帽)。
 */
private struct ClipFilesBody: View {
    let entry: ClipEntry
    let ipc: IpcClient

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            let tiles = min(entry.thumbsN, entry.files.count, histFileThumbTiles)
            if tiles > 0 {
                HStack(spacing: 8) {
                    ForEach(0..<tiles, id: \.self) { i in
                        ClipThumbImage(ipc: ipc, id: entry.id, index: i, fill: true) {
                            // R3#6:兜底 doc→doc.text 对齐 android Description
                            Image(systemName: entry.files[i].isDir ? "folder.fill" : "doc.text")
                                .font(.system(size: 18))
                                .foregroundStyle(
                                    entry.files[i].isDir ? Color.accentColor : Color.secondary)
                        }
                        .frame(width: histThumbTileSize, height: histThumbTileSize)
                        .background(
                            Color(uiColor: .secondarySystemBackground),
                            in: RoundedRectangle(cornerRadius: 6))
                        .clipShape(RoundedRectangle(cornerRadius: 6))
                    }
                }
            }
            ViewThatFits(in: .vertical) {
                fileList
                ScrollView {
                    fileList
                        .padding(.trailing, 4)
                }
                .frame(height: histFullBlockMax)
            }
        }
    }

    private var fileList: some View {
        VStack(spacing: 0) {
            ForEach(Array(entry.files.enumerated()), id: \.offset) { _, f in
                HStack(spacing: 8) {
                    Text(f.name)
                        .font(.system(size: 12))
                        .foregroundStyle(Color.primary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Text(humanSize(f.size))
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 3)
            }
        }
    }
}

/// 位图展开身:thumbs[0] 居中等比(限高 contain;缺席/失败 = 图标回退)。
private struct ClipImageBody: View {
    let entry: ClipEntry
    let ipc: IpcClient

    var body: some View {
        ClipThumbImage(ipc: ipc, id: entry.id, index: 0, fill: false) {
            Image(systemName: "photo")
                .font(.system(size: 34))
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: histImageMaxHeight)
        .padding(.vertical, 4)
        .accessibilityLabel(Text("位图预览"))
    }
}
