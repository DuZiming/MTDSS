### Task 2: 条目模型与常量(model.rs)

**Files:**
- Create: `crates/daemon/src/clipboard/mod.rs`(模块文档+pub(crate) use 汇出)、`crates/daemon/src/clipboard/model.rs`
- Modify: `crates/daemon/src/lib.rs`(mod clipboard;)
- Test: `crates/daemon/src/clipboard/model.rs` 内 #[cfg(test)]

**Interfaces:**
- Produces:
  - `pub(crate) struct ClipFile { path: String, name: String, size: u64, mtime: i64 }`
  - `pub(crate) struct ClipEntry { id: String, is_files: bool, text: String, chars: u32, files: Vec<ClipFile>, thumbs: Vec<ThumbRef>, total_size: u64, origin_device: String, last_device: String, last_copied_ms: u64, origin_ms: u64 }`(serde camelCase,全字段 serde default 前向兼容,沿 TaskRec 先例)
  - `pub(crate) struct ThumbRef { file: String }`(blob 文件名,存 `{home}/clipboard-thumbs/`)
  - `pub(crate) struct ClipTomb { id: String, deleted_ms: u64, deleted_by: String }`
  - `pub(crate) fn text_entry_id(text: &str) -> String`(sha256 hex)、`pub(crate) fn files_entry_id(origin_device: &str, files: &[ClipFile]) -> String`(sha256 over device+有序 path+size+mtime)
  - 常量:`TEXT_CAPTURE_CAP: usize = 1024*1024`、`FILES_PER_ENTRY_CAP: usize = 64`、`THUMBS_PER_ENTRY: usize = 4`、`THUMB_MAX_BYTES: usize = 64*1024`、`THUMB_WIDTH: u32 = 256`、`HISTORY_KEEP: usize = 1000`、`HISTORY_TTL_MS: u64 = 90*24*3600*1000`、`TOMB_TTL_MS: u64 = 30*24*3600*1000`、`STORE_FUSE_BYTES: u64 = 32*1024*1024`、`WRITE_DEBOUNCE_MS: u64 = 250`
  - proto 双向转换 `impl From<ClipEntry> for mtdss_proto::ctrl::ClipboardEntry` 与反向

- [ ] **Step 1: 写失败测试**——`text_entry_id` 稳定性(同文同 id/异文异 id);`files_entry_id` 与 last_device/last_copied_ms 无关(置顶不改 id);serde 往返含缺字段默认
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --lib clipboard::model`,Expected: FAIL
- [ ] **Step 3: 实现 model.rs**——纯数据+哈希+转换,无 IO
- [ ] **Step 4: 跑测试确认通过**——同 Step 2 命令,Expected: PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 剪切板条目模型+常量(id 哈希/proto 转换)"`

