### Task 8: 捕获构建纯核心(上限/缩略图预算)

**Files:**
- Create: `crates/daemon/src/clipboard/capture.rs`
- Modify: `crates/daemon/src/clipboard/mod.rs`
- Test: `crates/daemon/src/clipboard/capture.rs` 内 #[cfg(test)]

**Interfaces:**
- Consumes: preview 缩略图面(`crates/daemon/src/preview/thumb.rs` 既有生成本地图;远端图走 CtrlPool thumb op,serve.rs 的 ThumbRequest 消费端既有)
- Produces:
  - `pub(crate) fn build_text_entry(device: &str, text: &str, now_ms: u64) -> Option<ClipEntry>`(超 1 MiB → None;chars=utf16 计数)
  - `pub(crate) fn build_files_entry(store: &Arc<ClipboardStore>, origin_device: &str, paths: &[PathBuf], now_ms: u64) -> ClipEntry`(存在性过滤→剔空丢弃为 Option 由调用处判;≤64 截断记 `truncated_total: Option<u32>` 于 ClipEntry 增字段;本机源缩略图取自 preview thumb 缓存/生成,w=256,jpeg 质量降到 ≤64 KB/张,≤4 张入 blob)
  - `pub(crate) async fn remote_thumbs(state, device, paths) -> Vec<Vec<u8>>`(in-Synshu 远端复制用)

- [ ] **Step 1: 写失败测试**——①文字恰 1 MiB 收、1 MiB+1 丢;②65 文件→64+truncated_total=65;③缩略图预算:输入假 100KB jpeg→产出 ≤64KB(重压缩);4 张帽;④不存在的路径被剔除、剔空返回 None
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --lib clipboard::capture`,Expected: FAIL
- [ ] **Step 3: 实现 capture.rs**(model.rs 补 truncated_total 字段+proto 对应字段号 12,roundtrip 测试随改)
- [ ] **Step 4: 跑测试确认通过**——同 Step 2 + `cargo test -p mtdss-proto`,Expected: PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 捕获构建核心(1MiB/64 文件/缩略图预算/截断可见)"`

