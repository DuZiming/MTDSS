/// 同步写回(V4-2m iOS Task 7;spec §4 裁定 #6,android clipboard/
/// SyncToSystem.kt 同构镜像):远端复制入库后,App 前台自动写系统剪贴板
/// ——`event.clipboard_changed`(hub 分接流)→ 双闸(登录 + 开关缓存)→
/// `clipList(current, offset 0, limit 1)`(daemon 条目按 last_copied_ms
/// 降序,首条 = 全局最新)→ ``SyncAction`` 纯决策 → 执行:
/// - writeText:截断条目先 clipGet 取全文(**复制必须全量**,list 页 text
///   有 4 KiB 预览帽,预览文本不入板;取文失败回预览兜底,android 同裁)
///   → UIPasteboard.general.string → 成功 noteEcho(echo 抑制防前台自捕
///   回环,spec §3;文字条目 id 与 sha256(text) 同域,门表同键);
/// - writeImage:clipThumb 取 thumbs[0] JPEG → UIImage → UIPasteboard
///   .general.image → 成功仅记空转闸(**不挂 echo**——echo 域 sha256(text)
///   文字专属,图像 id 恒不入域 = 死键占 32 帽环可挤掉活文字键;前台捕获
///   仅文字,图像写回永不被再捕获,无需 echo;小轮 A F4);取图/解码失败
///   = 降级 toast「图片已同步,可保存到相册」(尽力降级,条目已在册不重
///   试风暴);
/// - toastOnly(文件):**不写**(手机无文件剪贴板,spec §4)toast「文件
///   已入剪切板,点保存拉取」;
/// - none:零动作(非前台;防御:文字条目 text 缺席/空白不写空板)。
///
/// 三件套拆分(与 ForegroundCapture 同炉:纯面 macOS 宿主单测直驱):
/// - ``SyncAction``:决策矩阵 + 词面单源(两枚 toast 文案常量随决策面走,
///   单测钉死,执行端透传不重拼);
/// - ``WriteBackGate``:写回空转闸(android 终审修复波 Finding 2 同构)——
///   同 id 条目已在本会话**成功写入**过系统剪贴板的重复「写」事件静默跳过
///   (无写/无 toast/无 echo 重挂,前台读回仍命中旧 echo 无自捕回环面);
///   ToastOnly 无写板记忆语义,同 id 照常提示。记忆只在成功写入时落
///   (noteWritten,失败不记 = 下一轮自然重试);reset = 登出链 + 开关翻关;
/// - ``SyncWriteBack``:执行端(@MainActor——写板主线程亲和,控制器裁定;
///   latest-wins 单 Task 取消,新事件取消旧在飞拉取只写最终最新;**取消收
///   口闸**(T7 评审 Important #1):取消使各 await 的 try? 立得 nil 但执行
///   继续,每个 await 之后、写板/toast/记档之前 Task.isCancelled 闸收口,
///   败者零副作用——否则截断预览入板 + gate 记档毒化(胜者同 id 被误跳)
///   + 伪降级 toast)。写板效果面注入(UIKit 缺省 = UIPasteboard;macOS
///   宿主单测注入收口面,取消路径可测)。

import Foundation
import Observation
#if canImport(UIKit)
import UIKit
#endif

// MARK: - 纯决策面(零 UIKit 依赖;macOS 宿主单测直驱)

/**
 * 同步写回决策矩阵(spec §4 + 控制器裁定逐格):「写什么/写不写」一格一义
 * - 非前台 → ``none``(安卓 10+ 后台写板被系统拒,spec §4 前提;iOS 同
 *   口径宁缺勿错——inactive 窗口亦不写,Task 6 isForeground 语义);
 * - 文字 → ``writeText(text:)``(全支持保底;textTruncated 的全文补取归
 *   执行端,决策只携带已知文本);
 * - 位图 → 能力位真 ``writeImage``(尽力,失败口径在写入期)/ 假
 *   ``toastOnly(toast:)`` 降级(词面 ``toastImageDegraded``);
 * - 文件 → 恒 ``toastOnly(toast:)``(手机无文件剪贴板,词面
 *   ``toastFiles``)。
 */
public enum SyncAction: Equatable, Sendable {

    /// 文件条目 toast(spec §4 原文;词面单源,android TOAST_FILES 同字)。
    public static let toastFiles = "文件已入剪切板,点保存拉取"

    /// 位图降级 toast(不支持写入或写入失败的同款出口:条目已在册,指路相册;
    /// android TOAST_IMAGE_DEGRADED 同字)。
    public static let toastImageDegraded = "图片已同步,可保存到相册"

    /// 写文字(``text`` = 入库条目已知文本,list 页条目为预览值,全文补取
    /// 归执行端)。
    case writeText(text: String)

    /// 写位图(执行端取 thumbs[0] JPEG → UIImage → UIPasteboard)。
    case writeImage

    /// 只提示不写板(``toast`` = 词面单源常量,执行端透传;小轮 A F5 摘
    /// kindLabel——iOS 执行端无日志消费面,android 端日志用不随入)。
    case toastOnly(toast: String)

    /// 不动(非前台;防御:文字条目 text 缺席/空白不写空板)。
    case none

    /// 「写板」类动作判定(writeText/writeImage;空转闸 ``WriteBackGate/
    /// shouldSkip(id:action:)`` 的受闸面——toastOnly/none 不受闸)。
    public var isWrite: Bool {
        switch self {
        case .writeText, .writeImage: return true
        case .toastOnly, .none: return false
        }
    }

    /// 决策矩阵(``foreground`` = 宿主生命周期前台旗现值
    /// (ForegroundCapture.isForeground);``canCopyImage`` = 平台能力位
    /// ——iOS UIPasteboard 位图写入无失败预探针,调用方恒传 true,参数
    /// 保留为纯面可测性,android ClipActions 同裁;失败口径在写入期)。
    public static func apply(entry: ClipEntry, foreground: Bool, canCopyImage: Bool) -> SyncAction {
        guard foreground else { return .none }
        switch entry.kind {
        case .text:
            guard let text = entry.text,
                !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else { return .none }
            return .writeText(text: text)
        case .image:
            guard canCopyImage else {
                return .toastOnly(toast: toastImageDegraded)
            }
            return .writeImage
        case .files:
            return .toastOnly(toast: toastFiles)
        }
    }
}

/**
 * 写回空转闸(android 终审修复波 Finding 2 同构;宿主单测直驱):同 id
 * 条目的重复事件(daemon 对账期回灌/前台捕获入库回推等同内容重推)若已在
 * 上一轮**成功写入**系统剪贴板,则本轮跳过——不重写板、不弹降级 toast、
 * 无需重挂 echo(内容未变,前台读回仍命中旧 echo 表)。受闸面 = 「写」类
 * 动作(``SyncAction/isWrite``);ToastOnly(文件指路)无写板记忆语义,
 * 同 id 照常提示。
 *
 * 记忆只在成功写入时落(``noteWritten(id:)``,失败不记 = 下一轮自然重试);
 * ``reset()`` = 会话级清(登出链 + 开关翻关两落点),防陈旧记忆误跳新会话
 * 同 id 条目。MainActor 隔离由消费端 ``SyncWriteBack`` 承担(门本体零锁零
 * 隔离注记,宿主单测直驱面)。
 */
public final class WriteBackGate {

    /// 最近成功写入的条目 id(nil = 本会话尚无写入)。
    private var lastWrittenId: String?

    public init() {}

    /// 空转判定(true = 本轮静默跳过,无写无 toast 无 echo)。
    public func shouldSkip(id: String, action: SyncAction) -> Bool {
        id == lastWrittenId && action.isWrite
    }

    /// 成功写入后记档(下一轮同 id 即命中空转闸)。
    public func noteWritten(id: String) {
        lastWrittenId = id
    }

    /// 会话级清(登出/开关翻关;旧记忆不跨会话/不跨开关窗存活)。
    public func reset() {
        lastWrittenId = nil
    }
}

// MARK: - 执行端(效果面注入;iOS 缺省 UIPasteboard,android SyncWriteBack 类同象)

/**
 * 同步写回环(V4-2m iOS Task 7;spec §4 链路的 App 端执行端,app 级常驻,
 * 前台捕获/收件发布器同纪律):``run(events:)`` 消费 event.clipboard_changed
 * 分接流(bootEngine 挂;引擎重启随旧 client EOF 自然收口后重挂)→ 双闸
 * (登录 + 开关缓存)→ 拉条目(R3#2 按事件 ids 决策:ids 首个经
 * clipboard.get 直取目标条目,取败/空缺退回 current 首条)→ ``SyncAction``
 * 决策 → 执行(文件头注全表);``onForegroundReturn()`` = 前台回归补发
 * (R3#2,MTDSSApp scenePhase → .active 挂点)。
 *
 * @MainActor 隔离:UIPasteboard 写板主线程亲和(控制器裁定),toast 态为
 * 观察面——事件回调/在飞拉取/写板/toast 全在主 actor 串行,门/缓存无数据
 * 竞争。**latest-wins**:突发多事件取消旧在飞拉取,只写最终最新(单 Task
 * 取消,控制器裁定);**取消收口(T7 评审 Important #1)**:被取消的败者
 * 各 await 的 try? 立得 nil 但执行继续,故每个 await 之后、任何副作用
 * (写板/toast/noteWritten/noteEcho)之前 ``Task/isCancelled`` 闸收口
 * (``pullAndWrite()`` 内逐闸);开关缓存 = clipSyncGet 读一次(run 起,
 * IPC 未就绪失败留 nil,事件路径现读自愈)+ 设置面回填
 * (``onSyncSetApplied(enabled:)``,「toggle 翻转即知」,不等下一轮事件
 * 现读)。
 */
@MainActor
@Observable
public final class SyncWriteBack {

    /// 单次 RPC 限时(秒;ClipboardViewModel.callTimeout 同值余量——
    /// internal 不可见,同值直书,ClipActions.rpcTimeout 先例)。
    static let callTimeout: TimeInterval = 10

    /// 位图写板能力位(控制器裁定:恒 true,失败口径在写入期;参数保留为
    /// 决策面纯函数可测性)。
    static let canCopyImage = true

    /// 反馈单槽(R3#2 单槽化:应用根 MTDSSApp 唯一一处 ToastModifier 绑定
    /// 本槽——原壳级 + 覆盖面双修饰器各持消隐计时器可互掐,已收敛;
    /// ToastModifier 自动消隐回写 nil,词面由决策面携带,本件只落值)。
    public var toast: String?

    /// 开关缓存(nil = 未读到权威值;事件路径现读补齐——冷启动 IPC 未就绪
    /// 窗,android syncEnabledCache 同构;小轮 A F5 收 private——无外部
    /// 消费面,设置/登出链走 onSyncSetApplied/reset)。
    private var syncEnabledCache: Bool?

    /// 写回空转闸(同 id 成功写入过的重复事件静默跳过)。
    private let gate = WriteBackGate()

    /// 最近已提示(toast)条目 id(R3#2 回归补发防重):回前台补拉决策出
    /// 的条目与上次已提示相同则不重弹(否则每次切回 App 都弹,烦人);
    /// **事件路径不受限**(前台新事件恒提示),但同样记档。登出/开关翻关
    /// 随场清(与 ``WriteBackGate/reset()`` 同位——记忆不跨会话/开关窗存活)。
    private var lastToastId: String?

    /// 在飞拉取(latest-wins 闸;新事件取消旧 Task)。
    private var job: Task<Void, Never>?

    /// IPC 客户端供给缝(AppModel.repository?.ipc;引擎未 boot = nil,
    /// 闸内静默跳过——重启换实例随取随新,不持陈旧连接)。
    private let ipc: () -> IpcClient?

    /// 登录态缝(SessionModel.loggedIn;登出后事件窗静默)。
    private let loggedIn: () -> Bool

    /// 前台旗缝(ForegroundCapture.isForeground;决策入参)。
    private let foreground: () -> Bool

    /// 文字写板效果缝(UIKit 缺省 = UIPasteboard.general.string;宿主单测
    /// 注入收口面断言零副作用)。
    private let writeText: (String) -> Void

    /// 位图写板效果缝(解码+写入一体;UIKit 缺省 = UIImage(data:) 解码
    /// (破损字节拒写——粘出端白图不如写前失败,android 破损校验同裁)+
    /// UIPasteboard.general.image,返回 false = 降级 toast 口径;宿主单测
    /// 注入收口面)。
    private let writeImage: (Data) -> Bool

    public init(
        ipc: @escaping () -> IpcClient?,
        loggedIn: @escaping () -> Bool,
        foreground: @escaping () -> Bool,
        writeText: ((String) -> Void)? = nil,
        writeImage: ((Data) -> Bool)? = nil,
    ) {
        self.ipc = ipc
        self.loggedIn = loggedIn
        self.foreground = foreground
        #if canImport(UIKit)
        self.writeText = writeText ?? { text in
            UIPasteboard.general.string = text // Main actor 直发(控制器裁定)
        }
        self.writeImage = writeImage ?? { data in
            guard let image = UIImage(data: data) else { return false }
            UIPasteboard.general.image = image
            return true
        }
        #else
        // macOS 形态仅为宿主单测存在:效果面缺省空收口(用例恒注入真收口)
        self.writeText = writeText ?? { _ in }
        self.writeImage = writeImage ?? { _ in false }
        #endif
    }

    /**
     * 环入口(bootEngine 分接流;android 构造即订阅同纪律):先读一次开关
     * 权威值(缓存种子),再逐事件入闸。引擎重启随旧流终结自然收口,重启
     * 后 bootEngine 重挂即新种子(InboxPublish 同款)。
     */
    public func run(events: AsyncStream<IpcEvent>) async {
        await refreshSyncEnabled()
        for await event in events {
            if case .clipboardChanged(let ids) = event {
                // R3#2:按事件 ids 决策——载荷 ids 首个 = 目标条目(空 = 退回
                // current 首条兼容)
                onClipboardChanged(targetId: ids.first)
            }
        }
    }

    /**
     * 开关缓存重读(run 起路径;IPC 未就绪失败 = 缓存留 nil,事件路径现读
     * 自愈,不另挂重连钩——android 同裁)。
     */
    func refreshSyncEnabled() async {
        guard let client = ipc() else { return }
        syncEnabledCache = try? await RpcGuard.withTimeout(seconds: Self.callTimeout) { [client] in
            try await client.clipSyncGet()
        }
    }

    /**
     * 设置面翻转成功后的缓存回填(权威值已落 daemon settings,缓存直写;
     * 权威读回填同走本口,android onSyncSetApplied 同名);翻关 = 写回记忆
     * 一并清(android 终审修复波同裁:关窗内不残留已写 id,重开不误跳;
     * R3#2 提示记忆同清)。
     */
    public func onSyncSetApplied(enabled: Bool) {
        syncEnabledCache = enabled
        if !enabled {
            gate.reset()
            lastToastId = nil
        }
    }

    /**
     * 会话级清(登出链;AppModel event.login(false) 分支落点,与
     * ``ForegroundCapture/reset()`` + ``CaptureGate/clearEchoes()`` 同位):
     * 写回记忆清——旧会话已写 id 不带入新会话,重登录后同 id 条目(同内容)
     * 应能重新写板;R3#2 提示记忆同清。
     */
    public func reset() {
        gate.reset()
        lastToastId = nil
    }

    /// 事件入闸(latest-wins:取消旧在飞,新 Task 拉取执行;``targetId`` =
    /// 事件载荷 ids 首个,nil = 无 ids 兼容走 current 首条)。
    func onClipboardChanged(targetId: String? = nil) {
        job?.cancel()
        job = Task { [weak self] in
            await self?.pullAndWrite(targetId: targetId, fromRegression: false)
        }
    }

    /**
     * 前台回归补发(R3#2):回前台重跑一次决策拉取——锁屏/后台期 PC 复制
     * 的事件单次消费已错过,前台闸内决策恒 none 零动作;回归现拉 current
     * 首条补上(写:新条目入板,同条空转闸吸收;toast:与上次已提示同条
     * 防重不弹,见 ``lastToastId``)。挂点 = MTDSSApp scenePhase → .active
     * (onEnterForeground 置前台旗之后调,决策读旗见 true;android
     * ForegroundCapture 前台沿同象)。
     */
    public func onForegroundReturn() {
        job?.cancel()
        job = Task { [weak self] in
            await self?.pullAndWrite(targetId: nil, fromRegression: true)
        }
    }

    /**
     * 双闸 → 拉条目 → 决策 → 执行(全静默降级,零异常外泄;internal =
     * 宿主单测直驱缝,事件路径经 ``onClipboardChanged(targetId:)`` 间接)。
     *
     * **按事件 ids 决策(R3#2)**:``targetId`` 在场 = clipboard.get 直取目标
     * 条目(全量形:text 即全文/textTruncated 恒 false)——免经 current 首条,
     * 拉取窗口内新条目顶位不再吞掉目标条目的动作(toast 时有时无根因之一);
     * 取败(条目已折叠/清除/瞬断)或空缺 → current 首条兜底(兼容旧行为)。
     * ``fromRegression`` = 前台回归补发路径(ToastOnly 防重,见
     * ``lastToastId``);事件路径恒提示。
     *
     * **取消收口(latest-wins 败者尸身,T7 评审 Important #1)**:取消使
     * 各 await 的 try? 立得 nil 但**执行继续**——每个 await 之后、任何副
     * 作用(写板/toast/noteWritten/noteEcho)之前 ``Task/isCancelled`` 闸
     * 收口,败者零副作用:
     * - 文本臂:clipGet 取消 → 若续走则回退**截断预览**写板 + gate 记档
     *   (胜者同 id 被 shouldSkip 误跳,板恒留 4KiB 预览违「复制必须全量」;
     *   echo 环持全文 id 而板持预览 → 前台读板把预览当新条目收进,垃圾重卡);
     * - 图像臂:clipThumb 取消 → 若续走则 jpeg nil 落降级口径,**伪「图片
     *   已同步」toast**。
     */
    func pullAndWrite(targetId: String? = nil, fromRegression: Bool = false) async {
        guard loggedIn(), let client = ipc() else { return }
        if syncEnabledCache == nil {
            syncEnabledCache = try? await RpcGuard.withTimeout(seconds: Self.callTimeout) { [client] in
                try await client.clipSyncGet()
            }
        }
        guard !Task.isCancelled else { return } // 取消收口:缓存读后(败者不续走)
        guard syncEnabledCache == true else { return }
        // ids 决策:事件 ids 首个直取(clipboard.get 全量形);取败/空缺 →
        // current 首条兜底(daemon 条目 last_copied_ms 降序,首条 = 全局最新)
        var entry: ClipEntry?
        if let targetId {
            entry = try? await RpcGuard.withTimeout(seconds: Self.callTimeout) { [client] in
                try await client.clipGetEntry(id: targetId)
            }
            guard !Task.isCancelled else { return } // 取消收口:目标条目拉取后
        }
        if entry == nil {
            let page = try? await RpcGuard.withTimeout(seconds: Self.callTimeout) { [client] in
                try await client.clipList(tab: "current", filter: "all", q: "", offset: 0, limit: 1)
            }
            guard !Task.isCancelled else { return } // 取消收口:current 首条拉取后
            entry = page?.entries.first
        }
        guard let entry else { return }
        let action = SyncAction.apply(entry: entry, foreground: foreground(), canCopyImage: Self.canCopyImage)
        switch action {
        case .writeText(let preview):
            // 空转闸:同 id 已成功写入过的重复事件静默跳过——无写、无 toast、
            // 无 echo 重挂(前台读回仍命中旧 echo,无自捕回环面)
            if gate.shouldSkip(id: entry.id, action: action) { return }
            var text = preview
            if entry.textTruncated {
                // 复制必须全量:取文失败回预览兜底(截断超帽文本复制不全但
                // 可降级,好于拒绝;android 同裁)
                let full = try? await RpcGuard.withTimeout(seconds: Self.callTimeout) { [client] in
                    try await client.clipGet(id: entry.id)
                }
                if let full {
                    text = full
                }
            }
            // 取消收口(文本臂):败者不写板/不记档/不挂 echo——防「截断
            // 预览入板 + gate 记档毒化胜者误跳 + echo 板面错位垃圾重卡」
            guard !Task.isCancelled else { return }
            guard !text.isEmpty else { return }
            writeText(text)
            gate.noteWritten(id: entry.id) // 空转闸记档(下一轮同 id 跳过)
            CaptureGate.noteEcho(entry.id) // echo 抑制(spec §3,防自捕回环)
        case .writeImage:
            // 空转闸(位图重复事件同内容不重写不重弹降级 toast)
            if gate.shouldSkip(id: entry.id, action: action) { return }
            let jpeg = try? await RpcGuard.withTimeout(seconds: Self.callTimeout) { [client] in
                try await client.clipThumb(id: entry.id, index: 0)
            }
            // 取消收口(图像臂):败者不写板/不记档/**不弹伪降级 toast**
            guard !Task.isCancelled else { return }
            guard let jpeg, writeImage(jpeg) else {
                // 尽力降级:条目已在册不重试风暴,toast 指路相册(android 同裁)
                toast = SyncAction.toastImageDegraded
                return
            }
            // 成功仅记空转闸,**不挂 echo**(F4:echo 域 sha256(text) 文字
            // 专属,图像 id 恒不入域 = 死键占 32 帽环可挤掉活文字键;前台
            // 捕获仅文字,图像写回永不被再捕获)
            gate.noteWritten(id: entry.id)
        case .toastOnly(let message):
            // 文件指路(spec §4:手机无文件剪贴板,不写只提示;无写板记忆
            // 语义,同 id 照常提示)。回归补发防重(R3#2):与上次已提示同条
            // 不重弹(事件路径不受限,恒提示;两路都记档供回归路比对)。
            if fromRegression && entry.id == lastToastId { return }
            lastToastId = entry.id
            toast = message
        case .none:
            break
        }
    }
}
