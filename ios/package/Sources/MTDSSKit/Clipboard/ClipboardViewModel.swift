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
/// 历史页(T4)/实时刷新(T8,clipboard_changed 去抖整拉)随波填。
/// 每个仓库调用均经 ``RpcGuard/withTimeout(seconds:_:)`` 限时;宿主可测:
/// 纯 MTDSSKit,无 SwiftUI(FakeDaemon 伪 daemon 直驱)。

import Foundation

@MainActor
public final class ClipboardViewModel: ObservableObject {

    /// 单次 RPC 限时(秒;DevicesViewModel 同值余量)。
    static let callTimeout: TimeInterval = 10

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

    public init(repo: MtdssRepository) {
        self.repo = repo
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

    // MARK: 置顶

    /// 「设为最新」:clip_make_newest 只翻 last_copied_ms 纯换序不写系统
    /// 剪切板;成功 = 回顶(flip=0)+ 当前页整单重拉(卡序已变;devices
    /// 快照顺带刷新,reload 既有语义);失败保序不动,返回 false(UI 层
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
            return true
        } catch {
            return false
        }
    }

    // MARK: 常量(daemon clipboard.list 字面/页长;android VM companion 同值)

    /// current 页签字面(daemon clipboard.list tab 臂)。
    static let tabCurrent = "current"
    /// 过滤不过(current 页投影 filter/q 不作用,既有缺省字面)。
    static let filterAll = "all"
    /// 页首偏移。
    static let offsetHead: Int64 = 0
    /// 页长(daemon 缺省 60,历史帽 200 内;首页足够)。
    static let pageLimit: Int64 = 60
}
