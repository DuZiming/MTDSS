//! 剪切板(V4-2 超级剪切板):条目模型、合并规则与本地存储。
//!
//! 本模块汇出三面:[`model`](T2:条目/文件/墓碑类型、id 哈希、proto 双向
//! 转换、常量)、[`merge`](T4:合并规则/轮换/digest 折叠;当前为 store
//! 先行的最小桩,Task 4 落地完整实现与测试)、[`store`](T3:内存权威 +
//! 250ms 去抖原子写 + 轮换/保险丝 + blob)。同步编排(serve/sync)归后
//! 续任务。
//!
//! **窄豁免注**(T3 摘除 T2 的模块级 `#![allow]` 后的逐面留因):捕获
//! (Task 8)与 serve/sync(Task 5/6)接线前,`model` 的捕获上限、id
//! 哈希、proto 转换面在 crate 内尚无消费点,`store` 的方法消费面同起于
//! Task 5 接线——各自 `#[allow]` 上注明接线任务,到任务即摘。

// 临时桩:Task 4 落地完整实现与测试(store 写路径先行引用)。
pub(crate) mod merge;
// model 内捕获(Task 8)/proto 转换(Task 5)面接线前暂无 crate 消费点。
#[allow(dead_code)]
pub(crate) mod model;
// store 的方法消费面挂线于 Task 5(state 接线/serve/sync)、Task 7(api
// 七臂)、Task 8(capture):接线前整模块暂宽 dead_code,接线任务落地即摘。
#[allow(dead_code)]
pub(crate) mod store;

// 已接线消费面(store/merge,T3 起):类型与存储常量。
pub(crate) use model::{
    ClipEntry, ClipFile, ClipTomb, ThumbRef, HISTORY_KEEP, HISTORY_TTL_MS, STORE_FUSE_BYTES,
    TOMB_TTL_MS, WRITE_DEBOUNCE_MS,
};

// 待接线(Task 5 serve 的线上形态转换):窄豁免至接线即摘。
#[allow(unused_imports)]
pub(crate) use model::{from_proto, to_proto};

// 待接线(Task 8 捕获的上限与 id 哈希):窄豁免至接线即摘。
#[allow(unused_imports)]
pub(crate) use model::{
    files_entry_id, text_entry_id, FILES_PER_ENTRY_CAP, TEXT_CAPTURE_CAP, THUMB_MAX_BYTES,
    THUMB_WIDTH, THUMBS_PER_ENTRY,
};
