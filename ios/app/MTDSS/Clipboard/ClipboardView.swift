/// 剪切板页壳(V4-2m iOS T3,spec §2.1;android ui/clipboard/
/// ClipboardScreen.kt 骨架镜像):顶栏(‹ 返回 + 标题「超级剪切板」)+
/// 页签(当前/历史)+ 当前页叠堆(``CurrentStackView``)。开合态由壳
/// (MTDSSApp fullScreenCover)持有——球工具回调置 clipboardOpen,本页
/// 返回 = dismiss(控制器裁定:全屏覆盖面,非导航推入)。
///
/// ⚙ 设置面不落本页(R6f#2 追认:双开关迁主设置页,T7 接线
/// SettingsView)。
/// 历史页签 = 占位面(「历史页建设中」),T4 填充
/// (HistoryView:过滤/搜索/按天分组/展开/删除)。

import MTDSSKit
import SwiftUI

/// 剪切板页入口(repo 门;引擎 boot 未就绪 = 极短窗占位,球入口仅登录后
/// 在场,正常路径恒有 repo)。
struct ClipboardView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        if let repo = model.repository {
            ClipboardScreen(repo: repo, onClose: { dismiss() })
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
}

/// 剪切板页屏面(壳 + 页签 + 当前页;VM 随屏生命周期,StateObject 首建
/// 持有——repo 换实例随屏重建,DevicesView 同款)。
struct ClipboardScreen: View {
    let repo: MtdssRepository
    let onClose: () -> Void

    @StateObject private var vm: ClipboardViewModel
    /// 页签:0 = 当前(T3)/ 1 = 历史(T4 填)。
    @State private var tab = 0
    /// 动作反馈单槽(置顶 toast;T5 动作矩阵同槽复用)。
    @State private var toast: String?

    init(repo: MtdssRepository, onClose: @escaping () -> Void) {
        self.repo = repo
        self.onClose = onClose
        _vm = StateObject(wrappedValue: ClipboardViewModel(repo: repo))
    }

    var body: some View {
        VStack(spacing: 0) {
            ClipTopBar(onBack: onClose)
            ClipTabs(selected: tab, onSelect: { tab = $0 })
            if tab == 0 {
                CurrentStackView(vm: vm, ipc: repo.ipc, toast: $toast)
            } else {
                // 历史页占位(T4 填:过滤/搜索/按天分组/展开/删除)
                Text("历史页建设中")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(Color(uiColor: .systemBackground))
        .toast($toast)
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
