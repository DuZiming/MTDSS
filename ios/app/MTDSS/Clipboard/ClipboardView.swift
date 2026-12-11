/// 剪切板页壳(V4-2m iOS T3/T4/T5,spec §2.1;android ui/clipboard/
/// ClipboardScreen.kt 骨架镜像):顶栏(‹ 返回 + 标题「超级剪切板」)+
/// 页签(当前/历史)+ 当前页叠堆(``CurrentStackView``)+ 历史页
/// (``HistoryView``:过滤/搜索/按天分组折叠/展开/左滑删除/续载)。开合态
/// 由壳(MTDSSApp fullScreenCover)持有——球工具回调置 clipboardOpen,本页
/// 返回 = dismiss(控制器裁定:全屏覆盖面,非导航推入)。动作收口
/// ``ClipActions`` 壳持单实例(T5;busy/toast 单槽两页共槽,android
/// ClipActionHub 同构),toast 单槽在 hub,壳 .toast 呈现。
///
/// ⚙ 设置面不落本页(R6f#2 追认:双开关迁主设置页,T7 接线
/// SettingsView)。

import MTDSSKit
import SwiftUI

/// 剪切板页入口(repo 门;引擎 boot 未就绪 = 极短窗占位,球入口仅登录后
/// 在场,正常路径恒有 repo)。
struct ClipboardView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        if let repo = model.repository {
            #if DEBUG
            // MTDSS_DEBUG_CLIP_TAB=1:冒烟直落历史页(sim 无触点驱动,
            // T4 截图面;登录门照走,DEBUG 档——MTDSS_DEBUG_CLIP 同例报备)
            ClipboardScreen(
                repo: repo, onClose: { dismiss() },
                events: model.subscribeEvents(),
                initialTab: ProcessInfo.processInfo.environment["MTDSS_DEBUG_CLIP_TAB"] == "1" ? 1 : 0)
                .toast(syncToastBinding)
            #else
            ClipboardScreen(
                repo: repo, onClose: { dismiss() },
                events: model.subscribeEvents())
                .toast(syncToastBinding)
            #endif
        } else {
            VStack(spacing: 0) {
                ClipTopBar(onBack: { dismiss() })
                Spacer()
                ProgressView()
                Spacer()
            }
            .background(Color(uiColor: .systemBackground))
        }
    }

    /// 同步写回 toast 绑定(V4-2m T7;覆盖面半边——fullScreenCover 恒在壳
    /// overlay 之上,剪切板页在场期间同步写回的文件指路/位图降级提示须经
    /// 本面可见,android 系统 Toast 全屏同象;与页内 actions.toast 各占一
    /// 槽,同显时视觉叠加为罕见边角,android Toast 撞车同象)。
    private var syncToastBinding: Binding<String?> {
        Binding(
            get: { model.syncWriteBack.toast },
            set: { model.syncWriteBack.toast = $0 },
        )
    }
}

/// 剪切板页屏面(壳 + 页签 + 当前页;VM/动作收口随屏生命周期,StateObject
/// 首建持有——repo 换实例随屏重建,DevicesView 同款。``events`` =
/// hub 分接流,VM 构造即订阅(clipboard_changed 实时刷新,R1 #2 现场修;
/// android 构造即订阅同构;VM 生命周期 = 屏面,「仅页开时刷新」天然成立)。
struct ClipboardScreen: View {
    let repo: MtdssRepository
    let onClose: () -> Void
    /// 事件分接流(hub.subscribe;nil = 无 hub 形态不订阅,VM 闸内静默)。
    let events: AsyncStream<IpcEvent>?

    @StateObject private var vm: ClipboardViewModel
    /// 动作收口(单实例跨两页;busy/toast 单槽——android ClipActionHub
    /// 同构,T5。与 vm 同 init 内建,共享实例进 hub)。
    @StateObject private var actions: ClipActions
    /// 页签:0 = 当前(T3)/ 1 = 历史(T4)。
    @State private var tab: Int

    /// initialTab = 冒烟钩子落点(DEBUG;产线缺省 0 = 当前页)。
    init(
        repo: MtdssRepository, onClose: @escaping () -> Void,
        events: AsyncStream<IpcEvent>? = nil, initialTab: Int = 0
    ) {
        self.repo = repo
        self.onClose = onClose
        self.events = events
        let vm = ClipboardViewModel(repo: repo, events: events)
        _vm = StateObject(wrappedValue: vm)
        _actions = StateObject(wrappedValue: ClipActions(ipc: repo.ipc, vm: vm))
        _tab = State(initialValue: initialTab)
    }

    var body: some View {
        VStack(spacing: 0) {
            ClipTopBar(onBack: onClose)
            ClipTabs(selected: tab, onSelect: { tab = $0 })
            if tab == 0 {
                CurrentStackView(vm: vm, ipc: repo.ipc, actions: actions)
            } else {
                HistoryView(vm: vm, ipc: repo.ipc, actions: actions)
            }
        }
        .background(Color(uiColor: .systemBackground))
        .toast($actions.toast)
        .task { await vm.reload() }
    }
}

/// 顶栏:‹ 返回 + 标题「超级剪切板」(绝对居中;android ClipTopBar 同构,
/// BrowseNavBar 同语言——齿轮撤位 R6f#2 追认,设置迁主设置页)。
struct ClipTopBar: View {
    let onBack: () -> Void

    var body: some View {
        ZStack {
            HStack {
                Button(action: onBack) {
                    Image(systemName: "chevron.left")
                        .font(.system(size: 16, weight: .bold))
                        .foregroundStyle(Color.accentColor)
                        .frame(width: 20, height: 30)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel(Text("返回"))
                Spacer()
                Color.clear.frame(width: 34, height: 34) // 右侧净空(对称对齐)
            }
            Text("超级剪切板")
                .font(.system(size: 17, weight: .semibold))
                .lineLimit(1)
                .padding(.horizontal, 100) // 绝对居中:两侧各留净空(壳顶栏同构)
        }
        .padding(.horizontal, 18)
        .padding(.top, 10)
        .padding(.bottom, 8)
    }
}

/// 页签:当前 / 历史(选中 = 主色粗体 + 底缘 2pt 指示条;R6#3 用户钦定
/// 文本居中——半区铺满,android ClipTabs 同值面)。
struct ClipTabs: View {
    let selected: Int
    let onSelect: (Int) -> Void

    var body: some View {
        HStack(spacing: 0) {
            tabButton("当前", 0)
            tabButton("历史", 1)
        }
        .frame(height: 40)
    }

    private func tabButton(_ label: String, _ index: Int) -> some View {
        let isSelected = selected == index
        return VStack(spacing: 0) {
            Text(label)
                .font(.system(size: 14, weight: isSelected ? .semibold : .regular))
                .foregroundStyle(isSelected ? Color.accentColor : Color.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            Rectangle()
                .fill(isSelected ? Color.accentColor : Color.clear)
                .frame(height: 2)
        }
        .contentShape(Rectangle())
        .onTapGesture { onSelect(index) }
        .accessibilityLabel(label)
        .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : [.isButton])
    }
}
