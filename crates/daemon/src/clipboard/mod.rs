//! 剪切板(V4-2 超级剪切板):条目模型、合并规则与本地存储。
//!
//! 本模块汇出五面:[`model`](T2:条目/文件/墓碑类型、id 哈希、proto 双向
//! 转换、常量)、[`merge`](T4:合并规则/轮换/digest 折叠哈希)、[`store`]
//! (T3:内存权威 + 250ms 去抖原子写 + 轮换/保险丝 + blob)、[`serve`]
//! (T5:ctrl 响应端三臂 digest/push 单帧、fetch 流式,serve 双缝链头)、
//! [`sync`](T6:发起端同步 actor——连接即对账/在线增量广播/旧端跳过)。
//!
//! **窄豁免注**(T3 摘除 T2 的模块级 `#![allow]` 后的逐面留因):捕获
//! (Task 8)面接线前,`model` 的捕获上限、id 哈希面在 crate 内尚无消费
//! 点(proto 转换面已由 T5 serve 接线),`store` 的 api/capture 面消费
//! 未齐(api 七臂 T7/capture T8;sync 面 T6 已接)——各自 `#[allow]` 上
//! 注明接线任务,到任务即摘。

pub(crate) mod merge;
// model 内捕获(Task 8)面接线前暂无 crate 消费点(proto 转换面 T5 起
// 经 serve 消费)。
#[allow(dead_code)]
pub(crate) mod model;
// store 的消费面 T5 已接 state 句柄/serve 三臂/digest;T6 已接 sync
// 面(digest/entries/get/tombstones/thumb_bytes/upsert/delete/sweep);
// T7 已接 api 七臂(entries/get/upsert/delete/tombstones/thumb_bytes/
// put_thumb/flush 间接);剩余面挂线于 Task 8(capture):接线前整模块
// 暂宽 dead_code,消费齐即摘。
#[allow(dead_code)]
pub(crate) mod store;
/// ctrl 响应端三臂(V4-2 T5):serve 双缝统一链头,语义见 [`serve`]。
pub(crate) mod serve;
/// 发起端同步 actor(V4-2 T6):连接即对账/在线增量/旧端跳过,语义见
/// [`sync`]。
pub(crate) mod sync;
/// 命令通道缝与变更事件(V4-2 T7):ClipCmd 类型、通道常量与
/// event.clipboard_changed 唯一发射点,语义见 [`cmd`]。
pub(crate) mod cmd;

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

// 待接线(Task 8 捕获的上限与 id 哈希;id 哈希的 text_entry_id 已由 T5
// lib.rs 注入缝消费,其余待 Task 8):窄豁免至接线即摘。
#[allow(unused_imports)]
pub(crate) use model::{
    files_entry_id, text_entry_id, FILES_PER_ENTRY_CAP, TEXT_CAPTURE_CAP, THUMB_MAX_BYTES,
    THUMB_WIDTH, THUMBS_PER_ENTRY,
};
