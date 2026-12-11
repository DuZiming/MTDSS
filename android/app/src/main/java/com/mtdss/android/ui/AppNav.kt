package com.mtdss.android.ui

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import com.mtdss.android.Graph
import com.mtdss.android.clipboard.CaptureGate
import com.mtdss.android.clipboard.ForegroundCapture
import com.mtdss.android.ipc.ConnState
import com.mtdss.android.ui.clipboard.FullTextLoader
import com.mtdss.android.ui.login.ApprovalSheetHost
import com.mtdss.android.ui.login.LoginScreen
import com.mtdss.android.ui.tabs.AppTabView

/**
 * 应用导航(四标签壳版,spec docs/superpowers/specs/2026-11-08-mtdss-v3p4-android-design.md
 * §3-1):会话状态(SessionViewModel 的权威 status)是顶层路由依据:
 * - loggedIn == null:引擎冷启动「拉起 → socket 可连」间隙的 splash
 *   (IpcClient 自愈重连,秒级收敛);
 * - loggedIn == false:登录屏(登出/被移除 event.device_evicted 同样回到
 *   这里,「已被移除」警示条由 LoginScreen 呈现);
 * - loggedIn == true:四标签壳 [AppTabView](快捷目录/设备/传输列表/我的,
 *   胶囊底栏),已登录期间受信终端审批弹窗(event.approval)随时可弹
 *   ([ApprovalSheetHost] 在壳根挂载)。
 *
 * V3-4 收口(T16):旧版设备/浏览/本机/任务/设置并列路由已随四标签壳
 * 全数退役——本机浏览并入快捷目录收件箱面(T10),任务并入传输列表
 * tab(T8),旧屏类零残留。浏览位与「重连即弹回设备列表」语义一并退
 * 役——浏览位不存在后弹回对象消失,断连窗由壳内「重连中…」蓝胶囊呈
 * 现;远端浏览经设备 tab 重入(T7,系统返回/顶栏返回弹回设备标签根)。
 */
@Composable
fun MtdssApp(graph: Graph) {
    val sessionState by graph.session.state.collectAsState()

    // V4-1b T12(r60 挂票):edge-to-edge 正路——根级 safeDrawing 单一缝
    // (全 app 零 Scaffold 的清单实相下,逐面避让 = 专波面)。垫在 Surface
    // **内容面**(终审#2:Surface 背景绘于 caller modifier 后 = 条区露窗底;
    // 内容面垫 = 背景铺满含系统条后方,内容避让)。安卓 16 opt-out 移除前
    // 置齐;实机矩阵四屏见交付说明(条区底色/双垫回归面)。
    Surface(
        modifier = Modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.background,
    ) {
        Box(
            Modifier
                .fillMaxSize()
                .windowInsetsPadding(WindowInsets.safeDrawing),
        ) {
        when (sessionState.loggedIn) {
            null -> ConnectingSplash(sessionState.conn)

            false -> LoginScreen(
                graph,
                evicted = sessionState.evicted,
                onVerified = { graph.session.refresh() },
            )

            else -> {
                // 受信终端审批弹窗(任意已登录屏面期间 event.approval 到达即弹)
                ApprovalSheetHost(graph)
                // 前台文字捕获(V4-2m Task 7;spec §3):登录态分支内挂
                // lifecycle observer,登出/被移出随分支重组即摘
                ForegroundCaptureHost(graph)
                // 四标签壳;浏览选择模式经壳回调上提到此(T7:选择期间藏胶囊,
                // spec §3-1「选择模式与扫码 sheet 期间藏栏」)
                var selectionActive by remember { mutableStateOf(false) }
                AppTabView(
                    graph,
                    selectionHidden = selectionActive,
                    onSelectionActive = { selectionActive = it },
                )
            }
        }
        }
    }
}

@Composable
private fun ConnectingSplash(conn: ConnState) {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            if (conn == ConnState.Connected) {
                // 已连接但 status 未归:毫秒级瞬态,同 splash 呈现
                CircularProgressIndicator()
                Text("读取登录态…", Modifier.padding(top = 12.dp))
            } else {
                CircularProgressIndicator()
                Text("连接引擎中…", Modifier.padding(top = 12.dp))
            }
        }
    }
}

/**
 * 前台捕获 observer 挂载(V4-2m Task 7;spec §3 裁定 #5):登录态分支内
 * 才挂——[ForegroundCapture] 挂宿主 Activity 生命周期,登出/被移出随分支
 * 重组即摘。读板在 readOnce 内再过「登录 + 引擎在位」双闸(登录态在后台
 * 翻转先于重组到达的窗口由此兜住)。挂载时宿主已 RESUMED(冷启动已登录/
 * 登录完成即时挂载——observer 注册赶不上当轮 onResume)则当场补读一次;
 * 旋转重建重挂的重捕由引擎侧同 id 折叠吸收(幂等,不翻 last_copied)。
 *
 * Task 8:实例改挂 [Graph.clipCapture](app 级单例上提,同步写回读其前台
 * 旗);摘除时顺手清会话级本地记忆——登出/被移出即「登录态分支退出」,
 * 写回 echo 表(CaptureGate.clearEchoes)+ 捕获幂等闸 lastId(capture
 * .reset)+ 写回空转记忆(syncWriteBack.reset)+ 全文缓存(FullTextLoader
 * .clear)四份旧会话态一并清,不残留误杀/误跳新会话(终审修复波 Finding
 * 2/3/4 三清同位落点)。
 */
@Composable
private fun ForegroundCaptureHost(graph: Graph) {
    val context = LocalContext.current
    DisposableEffect(context) {
        val activity = context as? ComponentActivity
        val owner = activity?.lifecycle
        val capture = graph.clipCapture
        owner?.addObserver(capture)
        if (owner?.currentState?.isAtLeast(Lifecycle.State.RESUMED) == true) {
            // 补挂口(Task 8):前台旗置位 + 补读一次(旗不置位则同步写回
            // 在首次 pause/resume 前恒 false 全熄)
            capture.onHostResumed()
        }
        onDispose {
            owner?.removeObserver(capture)
            // 登出三清(终审修复波 Finding 2/3/4,与既有 echo 清表同位):
            // 捕获幂等闸 lastId(capture.reset)/ 写回空转记忆(syncWriteBack
            // .reset)/ 展开行全文缓存(FullTextLoader.clear)——三份旧会话
            // 本地记忆均不带入新会话。
            capture.reset()
            graph.syncWriteBack.reset()
            CaptureGate.clearEchoes()
            FullTextLoader.clear()
        }
    }
}
