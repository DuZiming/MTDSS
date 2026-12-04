//! 剪切板命令通道缝与变更事件(V4-2 T7)。
//!
//! [`ClipCmd`] 是 daemon 侧 api/capture 面与 clipwin(Task 9,Windows 消息
//! 窗)之间的桥:确认(写系统剪切板/挂延迟渲染壳)、手动导入(CaptureNow)、
//! 自动捕获开关沿([`Listen`])。通道在 `DaemonState` 构造期开好(容量
//! [`CLIP_CMD_CAP`]),Sender 常驻 state,Receiver 收在单槽里由 Task 9 的
//! `clipwin::start` 经 `state.clip_cmd_take()` **恰一次**领走(单槽
//! `Mutex<Option<_>>`,第二次 take 即 None——多窗/重启窗claim 幂等面)。
//! 无 clipwin 在场时 Sender 侧 best-effort(`try_send`):命令在通道里缓冲
//! 满即弃,debug 留痕不报错——Task 9 接线前七臂的命令面全部无害空转。
//!
//! [`emit_changed`] 是 `event.clipboard_changed` 的唯一发射点(serve push
//! 臂与本波七臂共用;T5 起同帧形 `{ids:[…]}`),UI 据此刷新剪切板列表。

use mtdss_ipc::EventFrame;
use std::sync::Arc;

use crate::state::DaemonState;

/// 通道容量:确认/导入/开关都是人手速事件,32 深度远超背压需要;满即
/// 弃(try_send 失败 debug 留痕),clipwin 滞塞不回压 IPC 面。
pub(crate) const CLIP_CMD_CAP: usize = 32;

/// 变更事件方法名(serve.rs T5 命名沿用;UI 据此刷新)。
pub(crate) const EV_CLIPBOARD_CHANGED: &str = "event.clipboard_changed";

/// daemon → clipwin 命令(Task 9 clipwin::start 消费;本任务先落类型与
/// 通道,Task 9 接真窗):
/// - `SetText`:确认文字条目 = 写系统剪切板(防回声 seq 由 clipwin 记);
/// - `SetDeferredFiles`:确认文件条目 = 挂延迟渲染壳(CF_HDROP owner,
///   WM_RENDERFORMAT 时按 render plan 拉取,Task 10);
/// - `CaptureNow`:手动导入 = 读现行系统剪切板入条(import 臂;
///   clipwin 回 store.upsert + 事件,Task 9 接线);
/// - `Listen`:自动捕获开关沿(capture_set 臂;开 = 挂
///   WM_CLIPBOARDUPDATE 监听,关 = 摘)。
///
/// **窄豁免注**:载荷字段(SetText 文本/SetDeferredFiles id/Listen 沿)
/// Task 9 的 clipwin 泵接线前无 crate 内读取点——发送面(七臂)本任务
/// 即接线,消费即摘。
#[allow(dead_code)]
#[derive(Debug)]
pub(crate) enum ClipCmd {
    SetText(String),
    SetDeferredFiles { entry_id: String },
    CaptureNow,
    Listen { on: bool },
}

/// 广播剪切板变更事件(唯一发射点;发送败 = 无订阅者,不拦调用方)。
/// `ids` = 本次变更的条目/墓碑 id 集(条目与墓碑同 id 域,UI 全量刷新
/// 剪切板列表足够)。
pub(crate) fn emit_changed(state: &Arc<DaemonState>, ids: &[String]) {
    let _ = state.events().send(EventFrame {
        method: EV_CLIPBOARD_CHANGED.into(),
        params: serde_json::json!({ "ids": ids }),
    });
}
