//! 剪切板命令通道缝与变更事件(V4-2 T7;R1 重裁定收口)。
//!
//! [`ClipCmd`] 是 daemon 侧 api/autosync 面与 clipwin(Windows 消息窗)
//! 之间的桥:写系统剪切板(文字/文件延迟渲染壳;确认→R1 拆分为 copy 臂
//! 与 autosync 引擎自动写,同一缝)、自动捕获开关沿([`Listen`])。通道
//! 在 `DaemonState` 构造期开好(容量 [`CLIP_CMD_CAP`]),Sender 常驻
//! state,Receiver 收在单槽里由 clipwin::start 经 `state.clip_cmd_take()`
//! **恰一次**领走(单槽 `Mutex<Option<_>>`,第二次 take 即 None——多窗/
//! 重启窗 claim 幂等面)。无 clipwin 在场时 Sender 侧 best-effort
//! (`try_send`):命令在通道里缓冲满即弃,debug 留痕不报错——命令面
//! 全部无害空转。
//!
//! [`emit_changed`] 是 `event.clipboard_changed` 的唯一发射点(serve push
//! 臂与本波 api 臂共用;同帧形 `{ids:[…]}`),UI 据此刷新剪切板列表。
//!
//! **R1 摘除注**:`CaptureNow` 变体(手动导入 = 读现行系统剪切板入条)
//! 随 clipboard.import RPC 臂一并退役(R1 §4.2 裁定:OFF 模式导入钮
//! 摘除;捕获面只剩 WM_CLIPBOARDUPDATE 自动捕获一臂)。V4-3 T9 起手动
//! 导入面回归为 `clipboard.capture_now` RPC(仅 Linux Wayland 降级形态
//! ):不走本命令缝——读半程是活动层同步读(clipwayland 模块直驱),
//! 不经 clipwin/clipx11 泵,故无命令变体。V4-3 T11 起缝上仅有一处读面
//! 例外:`clipboard.system_files` 的 **macOS 臂**(`ReadBoardFiles`——
//! AppKit 主线程亲和域必须经泵拍读板,oneshot 有界应答;Linux 读面仍
//! 活动层直驱,Windows 走桥的 shell 直读,均不经缝)。

use mtdss_ipc::EventFrame;
use std::sync::Arc;

use crate::clipboard::{ClipEntry, ClipboardStore};
use crate::state::DaemonState;

/// 通道容量:写/开关都是人手速事件,32 深度远超背压需要;满即弃
/// (try_send 失败 debug 留痕),clipwin 滞塞不回压 IPC 面。
pub(crate) const CLIP_CMD_CAP: usize = 32;

/// 变更事件方法名(serve.rs T5 命名沿用;UI 据此刷新)。
pub(crate) const EV_CLIPBOARD_CHANGED: &str = "event.clipboard_changed";

/// daemon → clipwin 命令(clipwin::start 泵线程消费):
/// - `SetText`:写系统剪切板文字(防回声 seq 由 clipwin 记)——消费面 =
///   clipboard.copy 臂(手动复制)与 autosync 引擎自动写(R1 拆分);
/// - `SetDeferredFiles`:挂延迟渲染壳(CF_HDROP owner,WM_RENDERFORMAT
///   时按 render plan 拉取)——消费面同上(文件条目臂);
/// - `Listen`:自动捕获开关沿(开 = 挂 WM_CLIPBOARDUPDATE 监听,关 = 摘;
///   clipboard.capture_set RPC 与托盘「自动接收剪切板内容」两处发)。
/// - `ReadBoardFiles`:单次读板文件臂(V4-3 T11 system_files 的 mac 面,
///   oneshot 有界应答;仅 mac 泵臂消费,其余平台泵臂弃置应答端)。
///
/// **窄豁免注**:载荷字段(SetText 文本/SetDeferredFiles id/Listen 沿/
/// ReadBoardFiles 应答端)消费面 = clipwin 泵(`#[cfg(windows)]`)、
/// clipx11/clipwayland 泵(`#[cfg(target_os = "linux")]`,V4-3 T8/T9)与
/// clipmac 泵(`#[cfg(target_os = "macos")]`,T10 起全量消费)——枚举级
/// 豁免保留(发送面跨平台)。
#[allow(dead_code)]
#[derive(Debug)]
pub(crate) enum ClipCmd {
    SetText(String),
    SetDeferredFiles { entry_id: String },
    /// R4d:Synshu 内部 Ctrl=C 直接挂壳(不创建 store 条目——用户钦定
    /// Synshu 复制不进超级剪切板;文件信息直存 pending 槽,渲染/传输
    /// 窗口从槽取料不经 store)。R4i:载荷 paths → files(远端臂要存
    /// direct claim 供传输窗口 claim 面取文件名/大小;本机写臂只用
    /// path,size 忽略)。
    ArmShellDirect { device: String, files: Vec<ClipShellFile> },
    Listen { on: bool },
    /// R4i 多次粘贴回写:粘贴传输 done 后,窗口经 clipboard.paste_complete
    /// 交回落盘文件表,泵臂**恰配在场 pending 壳**(Entry/Direct 同 id 域)
    /// 才直写真实本地 HDROP 并清壳——传输期间用户复制了别的内容(壳已被
    /// 翻动/清除)则跳过,不覆写用户现行剪贴板。
    PasteBack { expected_id: String, files: Vec<ClipShellFile> },
    /// R5 位图条目写回:CF_DIB 原始字节零转换落板(copy 臂与自动同步
    /// 共用;消费面 = clipwin 泵 write_dib_to_clipboard)。
    SetImage(Vec<u8>),
    /// 单次读板文件臂(V4-3 T11 `clipboard.system_files` 的 macOS 面):
    /// api 臂发入,泵拍(主线程 AppKit 亲和域)读板应答 files。仅 mac
    /// 泵臂有真消费(clipmac dispatch);clipwin/clipx11/clipwayland 泵臂
    /// = 弃置应答端(Linux 读面走活动层同步读、Windows 走桥的 shell 直读
    /// ,均不经缝)——api 臂超时/应答端弃置/通道满 = 空表口径(读不可用
    /// 不放大错误)。
    ReadBoardFiles(BoardFilesReply),
}

/// 单次读板应答缝(V4-3 T11):tokio oneshot 应答端的透明包装——Sender
/// 无 Debug,枚举体统一 Debug 面的手工补丁;载荷 = 文件臂路径表。仅
/// api.rs 的 mac 臂构造;非 mac 构建无构造点(枚举跨平台面,豁免门同
/// clipmac 纯面口径)。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct BoardFilesReply(
    pub(crate) tokio::sync::oneshot::Sender<Vec<std::path::PathBuf>>,
);

impl std::fmt::Debug for BoardFilesReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BoardFilesReply(<oneshot>)")
    }
}

/// 直接挂壳的文件描述(R4i):`path` = origin 设备上的绝对路径;
/// `name`/`size` = 传输窗口 claim 面(文件清单渲染/重名预扫)的原料。
/// 本机写臂只消费 path;is_dir 不入面(paste 写臂 is_file 过滤 = R4e
/// 既有语义,目录不进 HDROP)。
#[derive(Debug, Clone)]
pub(crate) struct ClipShellFile {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// R4m 图标统一面:UI 侧 FsEntry 有 is_dir,携入供弹窗行渲染文件夹
    /// 图标(与主页面平铺同语义)。
    pub is_dir: bool,
}

/// 远端直接壳的 claim 载荷(R4i):DaemonState 单槽持有,传输窗口经
/// clipboard.transfer_claim/transfer_start 以 id 取料(direct 形态,
/// 不经 store;字段语义同条目面)。
#[derive(Debug, Clone)]
pub(crate) struct ClipDirectClaim {
    pub id: String,
    pub device: String,
    pub files: Vec<ClipShellFile>,
}

/// 条目 → 写系统剪切板命令(R1 装配单点,按 kind:文字
/// [`ClipCmd::SetText`] / 文件 [`ClipCmd::SetDeferredFiles`] 延迟渲染壳 /
/// 位图 [`ClipCmd::SetImage`])。clipboard.copy 臂与 autosync 引擎共用
/// ——同一写入口,防回声表自动覆盖两面的回声(clipwin.rs 防回声节)。
/// **None = 位图臂 DIB blob 缺失**(终审修:DIB 载荷住 blob,悬空/落败
/// 不可写回)——调用方静默跳过本写(写空 DIB 无意义,也不得覆写用户现
/// 行板);文字/文件臂恒 Some。
pub(crate) fn write_cmd_for(store: &ClipboardStore, entry: &ClipEntry) -> Option<ClipCmd> {
    if entry.is_files {
        Some(ClipCmd::SetDeferredFiles {
            entry_id: entry.id.clone(),
        })
    } else if entry.is_image {
        // R5:位图条目 = DIB 原样写回(零转换保真);字节住 blob 现读。
        match store.entry_dib_bytes(entry) {
            Some(dib) if !dib.is_empty() => Some(ClipCmd::SetImage(dib)),
            _ => {
                tracing::warn!(id = %entry.id, "位图条目 DIB blob 缺失,写回跳过");
                None
            }
        }
    } else {
        Some(ClipCmd::SetText(entry.text.clone()))
    }
}

/// Linux 复制离线门判定(纯函数,单测直驱;终审 Important#2,spec §6.4
/// 失败语义「复制时源离线 = 文件不入板 + toast」):**文件条目** ×
/// **远端源** × **源设备离线** 三交才拦(真拦 = true,clipboard.copy 臂
/// 回业务错,文件不入板);文字/位图条目、本机源(`is_local_origin` 同一
/// 判据族:origin = "local" 字面或自机 id)、源在线恒不拦。Windows/
/// macOS 臂不设门(RPC 位 unix cfg 门,既有语义零改)。`device_online`
/// = 目录快照 online 标志(快照缺席/设备不在册 = false:无目录即无路由
/// ,state 读取面同口径);残余窗(复制时在线 → 粘贴时离线)不在本门,
/// 滞后到粘贴面有界 EIO——零预下载流式设计的诚实失败(spec §6.4 注记)。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn remote_files_source_offline(
    origin: &str,
    self_device: Option<&str>,
    device_online: bool,
    is_files_entry: bool,
) -> bool {
    is_files_entry
        && !crate::clipboard::clipmac::is_local_origin(origin, self_device.unwrap_or(""))
        && !device_online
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

#[cfg(test)]
mod tests {
    use super::remote_files_source_offline;

    /// 复制离线门判定矩阵(纯函数直驱;终审 Important#2):文件 × 源 ×
    /// 在线三因子,门只拦「文件+远端+离线」三交;源在线/本机源(local
    /// 字面与自机 id 两形态)/非文件条目恒不拦;未登录(None 自机 id)
    /// 下 local 字面仍本机、他机仍远端(is_local_origin 同判据)。
    #[test]
    fn remote_files_source_offline_matrix() {
        // 正身:文件 + 远端源 + 源离线 = 拦
        assert!(remote_files_source_offline("dev-b", Some("dev-a"), false, true));
        // 源在线 = 不拦(残余窗滞后粘贴面,不在本门)
        assert!(!remote_files_source_offline("dev-b", Some("dev-a"), true, true));
        // 本机源两形态不拦(离线也不拦:本地文件无源可达性问题)
        assert!(!remote_files_source_offline("local", Some("dev-a"), false, true));
        assert!(!remote_files_source_offline("dev-a", Some("dev-a"), false, true));
        // 非文件条目(文字/位图)不拦——门只看文件臂
        assert!(!remote_files_source_offline("dev-b", Some("dev-a"), false, false));
        assert!(!remote_files_source_offline("dev-b", Some("dev-a"), true, false));
        // 未登录(自机 id 缺席):local 字面仍本机,他机仍远端
        assert!(!remote_files_source_offline("local", None, false, true));
        assert!(remote_files_source_offline("dev-x", None, false, true));
    }
}
