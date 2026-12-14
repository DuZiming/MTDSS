/// 剪切板页视图模型(V4-2m iOS T3 当前页;android
/// ui/clipboard/ClipboardViewModel.kt 当前页面语义镜像):装载 =
/// clipboard.list(tab=current)+ devices 快照并行(devices 失败不拖累
/// 卡组,卡面回退裸 id/中性点色);entries 进**原始列表页**,卡组经
/// ``currentCards``(纯函数)客户端再投影——与 PC/安卓同管道。
///
/// 当前页:
/// - **翻面只动本地游标**(``flipBy``/``flipTo`` 零 RPC:翻面绝不写系统
///   剪切板,spec §2.1 同语义),wrap 循环(首尾相接,PC R4n 同);
/// - **首拉失败落错误面**(带重试),复拉失败保旧数据(PC loadedRef 同构);
/// - 卡组缩水(重拉后)翻面游标随装载归位(coerce 回现存末张,空组回顶),
///   渲染面无需再钳。
/// - 置顶 ``makeNewest(id:)``:clip_make_newest 只翻 last_copied_ms 纯换序
///   不写系统剪切板(IpcClient 同注);成功 = 回顶(flip=0)+ 整单重拉
///   (PC/安卓 onMakeNewest 回顶同构)。busy 单槽归 UI 层动作收口
///   (T5 ClipActions;本 VM 不另设槽)。
///
/// 历史页(T4;android ClipboardViewModel.kt 历史面镜像,PC HistoryPage
/// 同构):
/// - **kind 片客户端过滤**(四臂,daemon filter 枚举无 image 臂且 text 臂
///   含位图——``ClipHistFilter`` 注钉面),切片零 RPC;**q 交 daemon**(全文
///   子串,客户端只见 4 KiB 预览复滤会错杀帽外命中),尾沿 300ms 去抖后
///   整单重拉(offset 0);
/// - **续载 = offset 位置游标**(按原始页长推进,展示层 id 去重——游标若
///   按去重后条数走,浏览中途头部插入会把窗口钉进已见集,fresh=0 误耗尽
///   楔死深分页,PC R1-3 同裁);窗全重影(fresh=0)且游标越过 total 落
///   耗尽闸;续载失败静默保旧 + **装载面复位**(histLoading 恒真会把续载/
///   自动续载双闸永久堵死,「再滚到底可重试」落空——android 评审 Fix1 I-1
///   同裁);
/// - 惰性装载:进历史页才首拉(``histEnsureLoaded()``,PC 页面挂载装载同构);
/// - 删除(左滑)确认直达:clipDelete 成功本地摘行 + total-1(零整拉,滚动位
///   不跳),位置游标随窗内行数扣减;失败保行;在途单槽被闸 = 未尝试即回
///   (false, false),UI 免「删除失败」误导 toast;
/// - 置顶 ``makeNewest(id:)`` 成功 = 当前页回顶重拉 + **历史已启动随两页
///   整拉**(行序已变;未启动不打扰惰性装载闸)。
///
/// 实时刷新(R1 #2 现场修;android ClipboardViewModel 构造即订阅同构):
/// `event.clipboard_changed` 分接流(hub.subscribe)→ 尾沿去抖 latest-wins
/// (``liveRefreshDebounceNs`` 短窗,突发合并)→ 当前页 + 历史页(已启动)
/// 整单重拉。订阅生命周期 = VM 生命周期(deinit 取消——VM 由屏面 StateObject
/// 持有,「仅页开时刷新」由生命周期天然成立,android scope 随屏离场同构,
/// 零额外门);历史未启动不打扰惰性装载闸(histStarted 闸照走)。事件无
/// 载荷消费需求(ids 集),恒整拉(重拉是既有幂等路径)。每个仓库调用均
/// 经 ``RpcGuard/withTimeout(seconds:_:)`` 限时;宿主可测:
/// 纯 MTDSSKit,无 SwiftUI(FakeDaemon 伪 daemon 直驱)。

import Foundation

@MainActor
public final class ClipboardViewModel: ObservableObject {

    /// 单次 RPC 限时(秒;DevicesViewModel 同值余量)。
    static let callTimeout: TimeInterval = 10
    /// transfer.start 受理限时(秒;= ``SendService/transferStartTimeout``,
    /// 冷对端首跳握手 25–35s 实测窗,30s 默认会在「对端真收下作业」时先到)。
    static let transferStartTimeout: TimeInterval = 90

    // MARK: 只读状态(UI 订阅)

    /// 投影后卡组(``currentCards`` 产物,降序最新在前)。
    @Published public private(set) var cards: [ClipEntry] = []
    /// 设备快照(卡面点名/点色投影源;拉取失败静默保旧)。
    @Published public private(set) var devices: [DirectoryDevice] = []
    /// 翻面游标(顶卡下标,wrap 后恒在界内;reload 随卡组缩水归位)。
    @Published public private(set) var flip: Int = 0
    @Published public private(set) var loading = false
    /// 首拉失败(带重试;有旧数据的复拉失败静默保旧,不翻本旗)。
    @Published public private(set) var loadFailed = false

    /// 已成功装载过(复拉失败保旧,首拉失败落错误面——PC loadedRef 同构)。
    private var loaded = false
    private let repo: MtdssRepository

    /// 实时刷新去抖窗(纳秒;尾沿 latest-wins,android
    /// LIVE_REFRESH_DEBOUNCE_MS 同值 500ms;public nonisolated = init 缺省
    /// 参引用面——缺省参表达式恒非隔离上下文,`Self` 前缀亦不可用(协变),
    /// 引用处写全类型名)。
    public nonisolated static let liveRefreshDebounceNs: UInt64 = 500_000_000
    /// 事件消费任务(hub 分接流逐帧入闸;deinit 取消 = 订阅随 VM 生命周期
    /// 消亡——android scope 随 ClipboardScreen 离场同构)。
    private var liveTask: Task<Void, Never>?
    /// 去抖后的整拉任务(尾沿:新事件取消旧窗,静默满窗才整拉一次)。
    private var liveJob: Task<Void, Never>?
    /// 去抖窗(参数化保留纯面可测性,android liveDebounceMs 同裁)。
    private let liveDebounceNs: UInt64

    /// ``events`` = clipboard_changed 分接流(hub.subscribe;nil = 不订阅
    /// ——既有单测缺省构造不受事件面影响,android emptyFlow 缺省同裁);
    /// ``liveDebounceNs`` = 去抖窗(测试短窗)。
    public init(
        repo: MtdssRepository, events: AsyncStream<IpcEvent>? = nil,
        liveDebounceNs: UInt64 = ClipboardViewModel.liveRefreshDebounceNs
    ) {
        self.repo = repo
        self.liveDebounceNs = liveDebounceNs
        guard let events else { return }
        liveTask = Task { [weak self] in
            for await event in events {
                guard let self, case .clipboardChanged = event else { continue }
                self.onLiveChanged()
            }
        }
    }

    deinit {
        liveTask?.cancel()
        liveJob?.cancel()
    }

    /// 事件入闸(尾沿去抖 latest-wins:突发多事件取消旧窗,静默满窗整拉
    /// 一次——android clipChanged.debounce 同语义)。当前页恒整拉;历史
    /// 已启动随两页整拉(未启动不打扰惰性装载闸)。
    private func onLiveChanged() {
        liveJob?.cancel()
        let window = liveDebounceNs
        liveJob = Task { [weak self] in
            try? await Task.sleep(nanoseconds: window)
            guard !Task.isCancelled, let self else { return }
            await self.reload()
            if self.histStarted {
                await self.histReload()
            }
        }
    }

    // MARK: 装载

    /// 整单重拉:devices 快照与 current 列表并行(devices 失败静默不覆盖
    /// 既有命名,卡面回退裸 id/中性点色);列表成功 = 投影落卡组 + 清错误
    /// 面,失败 = 无旧数据落错误面 / 有旧数据静默保旧。取消 = 良性收口
    /// (page 离场 .task 取消:保旧值不伪装失败,DevicesViewModel 同款)。
    /// 装载不改翻面游标(缩水由本函数 coerce 归位)。
    public func reload() async {
        loading = true
        // devices 快照并行(独立 Task;失败静默——卡组照常落位)
        let snapshot = Task { [repo] in
            try? await RpcGuard.withTimeout(seconds: Self.callTimeout) {
                try await repo.devices()
            }
        }
        do {
            let page = try await RpcGuard.withTimeout(seconds: Self.callTimeout) { [repo] in
                try await repo.ipc.clipList(
                    tab: Self.tabCurrent, filter: Self.filterAll, q: "",
                    offset: Self.offsetHead, limit: Self.pageLimit)
            }
            loaded = true
            let projected = currentCards(page.entries)
            // 翻面游标随新卡组归位(缩水钳回现存末张,空组回顶):
            // flip 恒为有效下标,渲染面无需再钳
            flip = min(max(flip, 0), max(projected.count - 1, 0))
            cards = projected
            loading = false
            loadFailed = false
        } catch {
            loading = false
            // 取消 = 良性(保旧值);首拉失败落错误面,复拉失败静默保旧
            if !(error is CancellationError) {
                loadFailed = !loaded
            }
        }
        if let result = await snapshot.value {
            devices = result.devices
        }
    }

    // MARK: 翻面(本地游标,零 RPC)

    /// 翻面(delta = ±1,循环 wrap 首尾相接,PC R4n 同)。**零 RPC**——
    /// 翻面浏览绝不写系统剪切板;≤1 张卡不响应。
    public func flipBy(_ delta: Int) {
        let n = cards.count
        guard n > 1 else { return }
        flip = ((flip + delta) % n + n) % n
    }

    /// 翻到指定卡(下层 ghost 卡点按;越界钳制,空组吞掉)。
    public func flipTo(_ index: Int) {
        guard !cards.isEmpty else { return }
        flip = min(max(index, 0), cards.count - 1)
    }

    // MARK: 历史页(T4;PC HistoryPage 数据面同构)

    /// 历史原始条目(daemon 降序,分页增量拼接;展示层不去重即入,重影由
    /// ``histLoadMore()`` fresh 过滤吞掉)。
    @Published public private(set) var histEntries: [ClipEntry] = []
    /// 历史 kind 片(客户端过滤臂;切换零 RPC 即时重投影)。
    @Published public private(set) var histFilter: ClipHistFilter = .all
    /// 历史搜索输入面(TextField 绑定;effective q 尾沿 300ms 去抖后落 histQ)。
    @Published public private(set) var histQInput = ""
    /// 历史 effective q(去抖后;随 clipboard.list 下发)。
    @Published public private(set) var histQ = ""
    /// 历史按天分组(histFilter 客户端过滤 → ``groupByDay`` 投影)。
    @Published public private(set) var histGroups: [ClipDayGroup] = []
    /// 历史相对时间/分组基准(整拉成功时刻,不逐帧抖动,PC 同构)。
    @Published public private(set) var histNow: Int64 = 0
    /// 历史 daemon 过滤后全量计数(kind 片不作用,q 作用;footer 口径)。
    @Published public private(set) var histTotal: Int64 = 0
    /// 历史取数在途(首拉/续载共用;UI 门 + footer 面)。
    @Published public private(set) var histLoading = false
    /// 历史首拉失败(带重试;复拉失败静默保旧同当前页口径)。
    @Published public private(set) var histLoadFailed = false
    /// 历史耗尽闸(窗全重影 fresh=0 且游标越过 total;续载/自动续载停)。
    @Published public private(set) var histEndReached = false

    /// 历史页已启动(惰性装载闸;进页一次,重试走 ``histReload()``)。
    private var histStarted = false
    /// 历史取数在途(续载互斥闸,滚动连发不重发;首拉/续载共闸)。
    private var histBusy = false
    /// 历史已成功装载过(首拉失败落错误面判位)。
    private var histLoaded = false
    /// 历史位置游标(daemon offset 语义 = 已消费列表位置,原始页长推进)。
    private var histCursor: Int64 = 0
    /// 过期回应闸(q 重拉在场时,旧 q 的续载/重拉回应丢弃;单调序号)。
    private var histSeq = 0
    /// 历史删除在途(单槽;双击同行/多行并发删除互斥,PC busyId 同构)。
    private var histDeleteBusy = false
    /// 搜索去抖任务(尾沿 300ms;新输入取消旧任务)。
    private var histQDebounce: Task<Void, Never>?

    /// 历史页惰性装载闸(进页调用,只首拉一次;PC 页面挂载装载同构)。
    /// 重试(错误面/耗尽后的重看)走 ``histReload()``。
    public func histEnsureLoaded() async {
        guard !histStarted else { return }
        histStarted = true
        await histReload()
    }

    /// kind 片切换(客户端过滤,零 RPC 即时重投影;同片幂等)。
    public func histSetFilter(_ filter: ClipHistFilter) {
        guard histFilter != filter else { return }
        histFilter = filter
        histReproject()
    }

    /// 搜索输入(即时上面;effective q 由尾沿 300ms 去抖落定后整拉)。新输入
    /// 取消旧去抖任务(尾沿语义 = 最后一次输入后静默满窗才落)。历史未启动时
    /// 去抖结果落空(惰性装载闸照走,android 同裁)。
    public func histSetQInput(_ text: String) {
        histQInput = text
        histQDebounce?.cancel()
        histQDebounce = Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.histQDebounceNs)
            guard let self, !Task.isCancelled else { return }
            guard self.histStarted, text != self.histQ else { return }
            self.histQ = text
            await self.histReload()
        }
    }

    /**
     * 历史整单重拉(offset 0;首拉与 q 变化重拉共用):成功 = 原始列表页
     * /total/时间基准落位 + 游标归零重立 + 清耗尽闸;失败 = 无旧数据落错误
     * 面、有旧数据静默保旧(与当前页 loadedRef 同构)。过期回应(q 变化后
     * 的迟到回应)按 histSeq 丢弃;busy 由当期 seq 持有者在 defer 中清
     * (续载互斥不受陈旧滞留影响)。
     */
    public func histReload() async {
        histSeq += 1
        let my = histSeq
        let q = histQ
        histBusy = true
        histLoading = true
        defer { if my == histSeq { histBusy = false } }
        do {
            let page = try await RpcGuard.withTimeout(seconds: Self.callTimeout) { [repo] in
                try await repo.ipc.clipList(
                    tab: Self.tabHistory, filter: Self.filterAll, q: q,
                    offset: Self.offsetHead, limit: Self.histPageLimit)
            }
            guard my == histSeq else { return }
            histLoaded = true
            histCursor = Int64(page.entries.count) // 整拉归零重立位置游标
            histEntries = page.entries
            histTotal = page.total
            histNow = Int64(Date().timeIntervalSince1970 * 1000)
            histLoading = false
            histLoadFailed = false
            histEndReached = false
            histReproject()
        } catch {
            guard my == histSeq else { return }
            histLoading = false
            // 取消 = 良性(保旧值);首拉失败落错误面,复拉失败静默保旧
            if !(error is CancellationError) {
                histLoadFailed = !histLoaded
            }
        }
    }

    /**
     * 历史滚动续载:offset 取**位置游标**(已消费列表位置,非去重后条数
     * ——daemon offset 是位置语义,浏览中途头部插入/删除都会移位,拿条数
     * 当位置会把窗口钉进已见集,fresh=0 误耗尽楔死深分页,PC R1-3 同裁)。
     * id 去重只在展示层(重影行不上面);游标按**原始页长**推进,窗内重影
     * 由去重吞掉、窗后新条目照收。零新 id 且游标越过 total 才落耗尽闸
     * (自动续载防死循环;游标未尽时的零新页只说明窗内全是移位重影)。续载
     * 失败静默:已载面不动,但**装载面必须复位**——histLoading 恒真会把
     * 续载/自动续载双闸永久堵死,「再滚到底可重试」落空(android 评审
     * Fix1 I-1);下一次滚动/追页即真重试。
     */
    public func histLoadMore() async {
        guard !histBusy, !histLoading else { return }
        guard histEntries.count < Int(histTotal) else { return }
        guard histCursor < histTotal else { return } // 游标越过列表尾(防御)
        histSeq += 1
        let my = histSeq
        let cursor = histCursor
        let q = histQ
        histBusy = true
        histLoading = true
        defer { if my == histSeq { histBusy = false } }
        do {
            let page = try await RpcGuard.withTimeout(seconds: Self.callTimeout) { [repo] in
                try await repo.ipc.clipList(
                    tab: Self.tabHistory, filter: Self.filterAll, q: q,
                    offset: cursor, limit: Self.histPageLimit)
            }
            guard my == histSeq else { return }
            let seen = Set(histEntries.map(\.id))
            let fresh = page.entries.filter { !seen.contains($0.id) }
            histCursor += Int64(page.entries.count) // 原始页长推进,去重不回退
            histEndReached = fresh.isEmpty && histCursor >= page.total
            histEntries += fresh
            histTotal = page.total
            histLoading = false
            histReproject()
        } catch {
            guard my == histSeq else { return }
            histLoading = false // 装载面复位(重试闸);静默保旧不落错误面
        }
    }

    /**
     * 历史左滑删除(确认直达,无确认框;PC onDelete 同构):clipDelete
     * 成功 = 本地摘行 + total-1(零整拉,滚动位不跳)+ 位置游标随窗内行数
     * 扣减(daemon 侧列表同步移位,被删行在已消费窗 [0,cursor) 内则游标
     * -1,否则下一窗首条被跳过);失败 = 保行不动(attempted true,UI 面
     * toast)。返回 (ok, attempted):在途单槽被闸 = 未尝试即回 (false,
     * false),UI 免「删除失败」误导 toast(android 评审 Minor-1 同裁)。
     */
    public func deleteHist(_ id: String) async -> (ok: Bool, attempted: Bool) {
        guard !histDeleteBusy else { return (false, false) }
        histDeleteBusy = true
        defer { histDeleteBusy = false }
        do {
            try await RpcGuard.withTimeout(seconds: Self.callTimeout) { [repo] in
                try await repo.ipc.clipDelete(id: id)
            }
            if let idx = histEntries.firstIndex(where: { $0.id == id }),
                Int64(idx) < histCursor {
                histCursor -= 1
            }
            histEntries.removeAll { $0.id == id }
            histTotal = max(histTotal - 1, 0)
            histReproject()
            return (true, true)
        } catch {
            return (false, true)
        }
    }

    /// 历史分组重投影(kind 片过滤 → groupByDay;写态后随手一道)。
    private func histReproject() {
        histGroups = groupByDay(filterByKind(histEntries, histFilter), nowMs: histNow)
    }

    // MARK: 置顶

    /// 「设为最新」:clip_make_newest 只翻 last_copied_ms 纯换序不写系统
    /// 剪切板;成功 = 回顶(flip=0)+ 当前页整单重拉(卡序已变;devices
    /// 快照顺带刷新,reload 既有语义)+ **历史已启动随两页整拉**(历史行序
    /// 已变;未启动不打扰惰性装载闸);失败保序不动,返回 false(UI 层
    /// toast)。限时闸同 reload(IpcClient 无内建超时,无应答帧永久挂起
    /// ——不裹则 busy 单槽闩死全钮禁用,评审 T3 Important #1)。busy 单槽
    /// 由 UI 层动作收口承担(T5 ClipActions)。
    public func makeNewest(_ id: String) async -> Bool {
        do {
            try await RpcGuard.withTimeout(seconds: Self.callTimeout) { [repo] in
                try await repo.ipc.clipMakeNewest(id: id)
            }
            flip = 0
            await reload()
            if histStarted {
                await histReload()
            }
            return true
        } catch {
            return false
        }
    }

    // MARK: 卡片动作(T5 动作矩阵 IPC 臂)

    /// 文件卡「保存」= 下载到收件箱(android ClipboardViewModel
    /// saveFilesToInbox 移动端镜像,现有 transfer.start download 链):
    /// paths = 成员真实路径,合成面「不可得」成员(path null,R4n)摘除,
    /// 全空 = 无从拉取按失败收口(调用方 toast);bytes_total_hint = 条目
    /// 已知总量(R6f 进度修——download 起卡 meta 恒 0,hint 托起快照/活动
    /// 帧分母,清单到达后取真值;0 = 未知不携键);dir = 收件箱哨兵
    /// (``SendService/inboxSentinel``,iOS 引擎移动端家族放行,send/mixed
    /// 远端臂同口径);skip/overwrite 双空、cut 恒 false。发起成功即回
    /// (进度 = 传输列表既有行,卡面零进度,spec §2.1);busy 门归 UI 层
    /// 动作单槽(T5 ClipActions)。transfer.start 受理限时 90s
    /// (``SendService/transferStartTimeout`` 同值,冷对端握手窗)。
    public func saveFilesToInbox(_ entry: ClipEntry) async -> Bool {
        let paths = entry.files.compactMap(\.path)
        guard !paths.isEmpty else { return false }
        do {
            _ = try await RpcGuard.withTimeout(seconds: Self.transferStartTimeout) { [repo] in
                try await repo.transferStartDownload(
                    device: entry.originDevice, paths: paths, dir: SendService.inboxSentinel,
                    bytesTotalHint: entry.totalSize > 0 ? entry.totalSize : nil,
                )
            }
            return true
        } catch {
            return false
        }
    }

    // MARK: 常量(daemon clipboard.list 字面/页长;android VM companion 同值)

    /// current 页签字面(daemon clipboard.list tab 臂)。
    static let tabCurrent = "current"
    /// history 页签字面(daemon clipboard.list tab 臂;缺省同值)。
    static let tabHistory = "history"
    /// 过滤不过(current 页投影 filter/q 不作用,既有缺省字面)。
    static let filterAll = "all"
    /// 页首偏移。
    static let offsetHead: Int64 = 0
    /// 页长(daemon 缺省 60,历史帽 200 内;首页足够)。
    static let pageLimit: Int64 = 60
    /// 历史页长(控制器裁定 50;daemon 帽 200 内)。
    static let histPageLimit: Int64 = 50
    /// 历史搜索去抖窗(纳秒;尾沿,PC SEARCH_DEBOUNCE_MS 同值 300ms)。
    static let histQDebounceNs: UInt64 = 300_000_000
}
