/// 前台文字捕获 + echo 抑制门(V4-2m iOS Task 6;android clipboard/
/// ForegroundCapture.kt 同构镜像):scenePhase .active 边沿读一次系统剪
/// 切板 —— 仅文字(hasStrings 门,非文字板面静默跳过)→ 门
/// (``CaptureGate``:空/超帽/同 id/echo 命中全静默跳过)→
/// `clipCaptureText` fire-and-forget(失败静默不 toast,引擎自愈重连后
/// 的下次前台自然补捕)。
///
/// 双闸在 ``ForegroundCapture/readOnce()`` 时刻现查(非装配时刻):登录态
/// (loggedIn,SessionModel 权威)+ 捕获开关(captureEnabled,Task 7 已接
/// 设置页;未开时前台读板零 RPC)——登录态在后台翻转(登出/被踢)先于
/// scenePhase 回调到达的窗口由此兜住。
///
/// **800ms 延迟重试(R6j 焦点时序修,android 同值)**:.active 边沿
/// UIPasteboard 可能尚未就绪(后台回前台的系统时序),重试补读;若首次
/// 已捕获,门内同文幂等跳过,重试零开销。
///
/// 平台拆分:``CaptureGate`` 纯 Foundation(macOS 宿主单测直驱,android
/// CaptureGate object 同面);``ForegroundCapture`` 读 UIPasteboard
/// (canImport(UIKit) 守卫——macOS 形态仅为宿主单测存在,平台面决策已
/// 被门钉死,android ForegroundCapture 类同口径)。

import Foundation
#if canImport(UIKit)
import UIKit
#endif

/// 文字捕获帽(UTF-8 字节;镜像 daemon `TEXT_CAPTURE_CAP`,恰帽必收、
/// 超帽拒收不截断——客户端先行钳制,超帽根本不发 RPC)。
public let clipTextCaptureCap = 1024 * 1024

/// 前台捕获门(spec §3 的判定面,纯函数 + echo 表态;零 UIKit 依赖,
/// macOS 宿主单测直驱):
/// - ``shouldCapture(current:lastId:echoIds:idOf:cap:)``:nil/空白 → nil;
///   UTF-8 字节 > cap → nil(恰帽必收,daemon 同口径);id == lastId →
///   nil(上轮已捕获同文,本地幂等闸);id ∈ echoIds → nil(echo 抑制:
///   同步写回刚写入系统剪贴板的条目,前台读回即自捕回环,镜像桌面
///   note_remote_applied 语义,App 侧本地表);否则透传原文。语义顺序 =
///   先廉后贵(空/帽 → id 对账),idOf 由调用方注入(恒
///   ``textEntryId(_:)``,参数化保留纯面可测性)。
/// - ``noteEcho(_:)``/``echoIds()``/``clearEchoes()``:echo 表维护(Task 7
///   同步写回写板成功后调用;≤``echoTableCap`` 条环形,最老先退役;
///   NSLock 跨线程)。
public enum CaptureGate {

    /// echo 表容量(环形;最老先退役)。
    public static let echoTableCap = 32

    private static let lock = NSLock()
    /// echo 表(同步写回入册;同 id 命中即抑制捕获;旧→新序,超帽摘头)。
    private static var echoes: [String] = []

    /// 捕获判定(nil = 跳过)。
    public static func shouldCapture(
        current: String?, lastId: String?, echoIds: Set<String>,
        idOf: (String) -> String, cap: Int,
    ) -> String? {
        guard let current,
            !current.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return nil }
        guard current.utf8.count <= cap else { return nil }
        let id = idOf(current)
        guard id != lastId else { return nil }
        guard !echoIds.contains(id) else { return nil }
        return current
    }

    /// echo 入册(写板成功后调;随手保环形帽)。
    public static func noteEcho(_ id: String) {
        lock.lock()
        defer { lock.unlock() }
        echoes.append(id)
        while echoes.count > echoTableCap {
            echoes.removeFirst()
        }
    }

    /// echo 表快照(shouldCapture 的 echoIds 入参面)。
    public static func echoIds() -> Set<String> {
        lock.lock()
        defer { lock.unlock() }
        return Set(echoes)
    }

    /// 清表(登出/会话切换防陈旧 echo 误杀;单测隔离同用)。
    public static func clearEchoes() {
        lock.lock()
        defer { lock.unlock() }
        echoes.removeAll()
    }
}

// MARK: - 平台接线面(iOS;android ForegroundCapture 类同象)

#if canImport(UIKit)

/// 前台文字捕获(V4-2m iOS T6;spec §3):AppModel 装配(MTDSSApp
/// scenePhase 回调直驱),.active → ``readOnce()`` 读一次;旗面
/// ``isForeground``(.active 置位 / .inactive+.background 清位)为 Task 7
/// 同步写回的决策入参。@MainActor 隔离 = android @Volatile 跨线程可见
/// 语义的 Swift 形(scenePhase 回调/延迟重试/RPC 回写全在主 actor 串行,
/// lastId/旗无数据竞争)。
@MainActor
public final class ForegroundCapture {

    /// 单次 RPC 限时(秒;ClipboardViewModel.callTimeout 同值余量)。
    static let callTimeout: TimeInterval = 10
    /// R6j 焦点时序重试窗(纳秒;android 同值 800ms)。
    static let retryDelayNs: UInt64 = 800_000_000

    /// IPC 客户端供给缝(AppModel.repository?.ipc;引擎未 boot = nil,
    /// 闸内静默跳过——引擎重启换实例随取随新,不持陈旧连接)。
    private let ipc: () -> IpcClient?
    /// 登录态缝(SessionModel.loggedIn;readOnce 双闸之一,nil 未知视同
    /// 未登录)。
    private let loggedIn: () -> Bool

    /// 捕获开关缝(设置页「自动发送剪切板内容」;readOnce 双闸之二,未开
    /// 时前台读板零 RPC。装配接线 = 设置页「自动发送剪切板内容」缓存
    /// 回填(AppModel.clipCaptureEnabled,Task 7 落位)。
    public var captureEnabled: () -> Bool

    /// 最近一次成功捕获的文字条目 id(本地幂等闸;同 id 重读跳过,android
    /// 评审裁定:本地态自洽即可,不与 VM/store 对账耦合)。
    private var lastId: String?

    /// 前台旗(Task 7 同步写回消费):.active 置位 / .inactive+.background
    /// 清位。
    public private(set) var isForeground = false

    /// 曾离前台(.inactive/.background 过至少一次;冷启首 .active 不算
    /// 「回归」)。R3#2 评审 M1:scenePhase 冷启常以 .inactive 起步、首
    /// .active 即为一次 onChange——无此护栏则每次冷启对陈旧 current[0]
    /// 落一次补发(toast 防重随进程亡而失效)=「总是提示」窄面回潮。
    /// android ForegroundCapture.backgrounded 同构。
    public private(set) var hasLeftForeground = false

    public init(
        ipc: @escaping () -> IpcClient?,
        loggedIn: @escaping () -> Bool,
        captureEnabled: @escaping () -> Bool = { true },
    ) {
        self.ipc = ipc
        self.loggedIn = loggedIn
        self.captureEnabled = captureEnabled
    }

    /**
     * 会话级清(登出链):lastId 复位——旧会话的本地幂等闸记忆不带入新
     * 会话,重登录后同文首次前台读板不被误拦(此前 lastId 跨登出存活,
     * 同内容在新会话的首捕被静默吞;android 终审 Finding 3 同裁)。echo
     * 表清场走 ``CaptureGate/clearEchoes()``,与 reset 同位(AppModel
     * event.login(false) 分支直驱)。
     */
    public func reset() {
        lastId = nil
    }

    /// scenePhase .active 入口:置前台旗 + 读一次(冷启 scenePhase 初值
    /// .active 不触发 onChange,根视图 .task 补一读同走本口——android
    /// onHostResumed 补读同象)。
    public func onEnterForeground() {
        isForeground = true
        readOnce()
    }

    /// scenePhase .inactive/.background:清前台旗 + 记「曾离前台」(回归
    /// 补发的冷启护栏面;读侧零动作)。
    public func onExitForeground() {
        isForeground = false
        hasLeftForeground = true
    }

    /// 读一次:双闸 → 读板 → 门 → fire-and-forget;随后 800ms 延迟重试一
    /// 次(R6j:首读恰在焦点边缘,首次 nil 时重试补上;首次已捕获则门内
    /// 同文跳过,重试零开销)。任何一环不满足都静默返回(零 toast 零异常
    /// 外泄,android 评审焦点 #2 同裁)。
    public func readOnce() {
        guard loggedIn(), captureEnabled() else { return }
        attemptCapture()
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.retryDelayNs)
            self?.attemptCapture()
        }
    }

    /// 单次读板 → 门 → 发(读板 nil/门跳 = 静默零 RPC)。RPC 经
    /// RpcGuard 限时(IpcClient 无内建超时,无应答帧不裹则悬挂);成功
    /// 回写 lastId,失败静默降级(引擎自愈重连后的下次前台自然补捕,同
    /// 文重发由 daemon 侧 upsert 同 id 折叠兜底)。
    private func attemptCapture() {
        guard loggedIn(), captureEnabled() else { return }
        guard let client = ipc() else { return }
        // 仅文字:hasStrings 门先探(纯图片/URI 类板面静默跳过,不取
        // string 免无谓的系统粘贴通告);系统「允许粘贴」通告为系统行为,
        // spec 已接受(android 12+ 读取提示同口径)。
        guard UIPasteboard.general.hasStrings,
            let current = UIPasteboard.general.string else { return }
        guard let toCapture = CaptureGate.shouldCapture(
            current: current, lastId: lastId, echoIds: CaptureGate.echoIds(),
            idOf: textEntryId, cap: clipTextCaptureCap,
        ) else { return }
        Task { [weak self] in
            do {
                try await RpcGuard.withTimeout(seconds: Self.callTimeout) {
                    try await client.clipCaptureText(text: toCapture)
                }
                self?.lastId = textEntryId(toCapture)
            } catch {
                // fire-and-forget:失败静默(下次前台补捕)
            }
        }
    }
}

#endif
