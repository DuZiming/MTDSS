//! 剪切板(V4-2 超级剪切板):条目模型与常量。
//!
//! 本模块汇出纯数据面([`model`]):条目/文件/墓碑类型、id 哈希与
//! proto 双向转换、历史/存储常量。存储落盘与同步编排归后续任务。
//!
//! **未接线期整模块豁免**(V4-2 T2):本任务只落模型与常量,消费面归
//! 后续任务(store/同步编排)——接线前生产构建里全是 dead code(且
//! dead 项不为其内部消费的 impl 兜底,逐项 `#[allow]` 需 20+ 处且易漏),
//! 故模块级统一豁免并在此留因;Task 3 首个消费面挂入即摘除。
#![allow(dead_code, unused_imports)]

pub(crate) mod model;

pub(crate) use model::{
    from_proto, to_proto, ClipEntry, ClipFile, ClipTomb, ThumbRef, FILES_PER_ENTRY_CAP,
    HISTORY_KEEP, HISTORY_TTL_MS, STORE_FUSE_BYTES, TEXT_CAPTURE_CAP, THUMB_MAX_BYTES,
    THUMB_WIDTH, THUMBS_PER_ENTRY, TOMB_TTL_MS, WRITE_DEBOUNCE_MS, files_entry_id, text_entry_id,
};
