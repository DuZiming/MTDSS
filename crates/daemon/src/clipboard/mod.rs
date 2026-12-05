//! 剪切板(V4-2 超级剪切板):条目模型、合并规则与本地存储。
//!
//! 本模块汇出九面:[`model`](T2:条目/文件/墓碑类型、id 哈希、proto 双向
//! 转换、常量)、[`merge`](T4:合并规则/轮换/digest 折叠哈希)、[`store`]
//! (T3:内存权威 + 250ms 去抖原子写 + 轮换/保险丝 + blob)、[`serve`]
//! (T5:ctrl 响应端三臂 digest/push 单帧、fetch 流式,serve 双缝链头)、
//! [`sync`](T6:发起端同步 actor——连接即对账/在线增量广播/旧端跳过)、
//! [`cmd`](T7:clipwin 命令缝与变更事件;R1 起含 copy/autosync 共用的
//! write_cmd_for 装配单点)、[`capture`](T8:捕获构建纯核心——上限/
//! 缩略图预算/远端缩略图拉取)、[`render`](T10:延迟渲染决策与拉取执行
//! ——render_plan/build_hdrop_bytes/execute_pull)、[`autosync`](R1 重
//! 裁定:自动同步系统剪切板引擎——newest 边沿触发、来源豁免)。
//!
//! **豁免注**:T2/T3 的模块级 `#[allow(dead_code)]`(model/store)已随
//! T8 捕获面接线摘除——model 的捕获上限、id 哈希与 store 的 put_thumb
//! 自 T8 起有 crate 消费点;`capture` 的豁免亦随 T10 note_copy 臂接线
//! 摘除(remote_thumbs/核心自此有真实消费面)。

pub(crate) mod merge;
// model 消费面已齐(T5 proto 转换 + T7 api/id 缝 + T8 捕获上限与 id 哈希
// )——T3 挂的模块级豁免摘除。
pub(crate) mod model;
// store 消费面已齐(T5/T6/T7 + T8 capture 的 put_thumb)——豁免摘除。
pub(crate) mod store;
/// ctrl 响应端三臂(V4-2 T5):serve 双缝统一链头,语义见 [`serve`]。
pub(crate) mod serve;
/// 发起端同步 actor(V4-2 T6):连接即对账/在线增量/旧端跳过,语义见
/// [`sync`]。
pub(crate) mod sync;
/// 命令通道缝与变更事件(V4-2 T7):ClipCmd 类型、通道常量与
/// event.clipboard_changed 唯一发射点,语义见 [`cmd`]。
pub(crate) mod cmd;
/// 捕获构建纯核心(V4-2 T8):文字/文件条目构建、缩略图预算与远端缩略
/// 图拉取,语义见 [`capture`]。消费面已齐(T9 clipwin 的 build_*;T10
/// note_copy 臂的 remote_thumbs/build_files_entry_with_thumbs)——豁免摘除。
pub(crate) mod capture;
/// 延迟渲染决策与拉取执行核心(V4-2 T10):决策纯函数 render_plan、
/// CF_HDROP 字节装配 build_hdrop_bytes、计划执行 execute_pull(缓存快
/// 路径 + 下载看门狗),语义见 [`render`]。消费面 = clipwin 泵臂
/// (WM_RENDERFORMAT)与 lib.rs doc(hidden) 直驱缝(e2e)。
pub(crate) mod render;
/// 自动同步系统剪切板引擎(V4-2 R1 重裁定):newest 边沿触发 + 来源豁免
/// (远端推送/make-newest 写,本地捕获/本机变更只入账),语义见
/// [`autosync`]。
pub(crate) mod autosync;

// 已接线消费面(store/merge,T3 起;store 句柄接线于 T5 state):类型
// 与存储常量。
pub(crate) use model::{
    ClipEntry, ClipFile, ClipTomb, ThumbRef, HISTORY_KEEP, HISTORY_TTL_MS, STORE_FUSE_BYTES,
    TOMB_TTL_MS, WRITE_DEBOUNCE_MS,
};
pub(crate) use store::ClipboardStore;

// 已接线(T6 ctrl.rs 连接钩点消费面):sync actor 的对账入口。
pub(crate) use sync::on_peer_ready;

// 已接线(T5 serve 的线上形态转换):serve.rs 为 crate 内唯一消费面。
pub(crate) use model::{from_proto, to_proto};

// 已接线(T7 api 七臂 + state 通道缝):命令类型与事件发射点(事件名
// 常量 cmd 内自消费,不外借)。
pub(crate) use cmd::{emit_changed, ClipCmd, CLIP_CMD_CAP};

// 已接线(R1 api copy 臂 + autosync 引擎):写命令装配单点。
pub(crate) use cmd::write_cmd_for;

// 已接线(T10 clipwin 泵臂 + lib.rs doc(hidden) 直驱缝):延迟渲染决策/
// 装配/缓存根名三面(execute_pull 经 render 模块路径直调——签名含
// Arc<DaemonState>,经模块路径消歧)。
pub(crate) use render::{render_plan, CLIP_CACHE_DIRNAME};
/// HDROP 装配的再导出:唯一消费面=clipwin 与 windows 门内 e2e(非 Windows
/// 再导出即 unused import——CI clippy 1.100 -D warnings 实红;随门走)。
#[cfg(windows)]
pub(crate) use render::build_hdrop_bytes;

// 已接线(T8 capture 消费的上限与 id 哈希;text_entry_id 另有 T5 lib.rs
// 注入缝)。
pub(crate) use model::{
    files_entry_id, text_entry_id, FILES_PER_ENTRY_CAP, TEXT_CAPTURE_CAP, THUMB_MAX_BYTES,
    THUMB_WIDTH, THUMBS_PER_ENTRY,
};
