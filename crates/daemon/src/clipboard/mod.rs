//! 剪切板(V4-2 超级剪切板):条目模型、合并规则与本地存储。
//!
//! 本模块汇出四面:[`model`](T2:条目/文件/墓碑类型、id 哈希、proto 双向
//! 转换、常量)、[`merge`](T4:合并规则/轮换/digest 折叠哈希)、[`store`]
//! (T3:内存权威 + 250ms 去抖原子写 + 轮换/保险丝 + blob)、[`serve`]
//! (T5:ctrl 响应端三臂 digest/push 单帧、fetch 流式,serve 双缝链头)。
//! 发起端同步编排(sync)归 Task 6。
//!
//! **窄豁免注**(T3 摘除 T2 的模块级 `#![allow]` 后的逐面留因):捕获
//! (Task 8)面接线前,`model` 的捕获上限、id 哈希面在 crate 内尚无消费
//! 点(proto 转换面已由 T5 serve 接线),`store` 的 sync/api/capture 面
//! 消费未齐(sync T6 /api 七臂 T7/capture T8)——各自 `#[allow]` 上注明
//! 接线任务,到任务即摘。

pub(crate) mod merge;
// model 内捕获(Task 8)面接线前暂无 crate 消费点(proto 转换面 T5 起
// 经 serve 消费)。
#[allow(dead_code)]
pub(crate) mod model;
// store 的消费面 T5 已接 state 句柄/serve 三臂/digest;剩余面挂线于
// Task 6(sync)、Task 7(api 七臂)、Task 8(capture):接线前整模块暂
// 宽 dead_code,消费齐即摘。
#[allow(dead_code)]
pub(crate) mod store;
/// ctrl 响应端三臂(V4-2 T5):serve 双缝统一链头,语义见 [`serve`]。
pub(crate) mod serve;

// 已接线消费面(store/merge,T3 起;store 句柄接线于 T5 state):类型
// 与存储常量。
pub(crate) use model::{
    ClipEntry, ClipFile, ClipTomb, ThumbRef, HISTORY_KEEP, HISTORY_TTL_MS, STORE_FUSE_BYTES,
    TOMB_TTL_MS, WRITE_DEBOUNCE_MS,
};
pub(crate) use store::ClipboardStore;

// 已接线(T5 serve 的线上形态转换):serve.rs 为 crate 内唯一消费面。
pub(crate) use model::{from_proto, to_proto};

// 待接线(Task 8 捕获的上限与 id 哈希;id 哈希的 text_entry_id 已由 T5
// lib.rs 注入缝消费,其余待 Task 8):窄豁免至接线即摘。
#[allow(unused_imports)]
pub(crate) use model::{
    files_entry_id, text_entry_id, FILES_PER_ENTRY_CAP, TEXT_CAPTURE_CAP, THUMB_MAX_BYTES,
    THUMB_WIDTH, THUMBS_PER_ENTRY,
};
