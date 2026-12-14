### Task 4: 合并规则与 digest(merge.rs 纯函数)

**Files:**
- Create: `crates/daemon/src/clipboard/merge.rs`
- Test: `crates/daemon/src/clipboard/merge.rs` 内 #[cfg(test)]

**Interfaces:**
- Consumes: Task 2 类型常量
- Produces:
  - `pub(crate) fn fold_entry(existing: &mut ClipEntry, incoming: &ClipEntry) -> bool`(同 id:last_copied_ms/last_device 取 max-wins;origin 字段不可变;返回是否变更)
  - `pub(crate) fn tomb_wins(tomb: &ClipTomb, e: &ClipEntry) -> bool`(`e.last_copied_ms > tomb.deleted_ms` → 条目胜=确定复活)
  - `pub(crate) fn rotate(entries: &mut Vec<ClipEntry>, now_ms: u64, budget_bytes: u64)`(1000 条/90 天/保险丝三闸,按 last_copied_ms 最老退役)
  - `pub(crate) fn fold_hash(entries: &[ClipEntry], tombs: &[ClipTomb]) -> u64`(对有序 (id,last_copied_ms) 对 + 墓碑 (id,deleted_ms) 做 FNV-1a 折叠)

- [ ] **Step 1: 写失败测试**——①双源同 id 合并单条且 last_device=较新者;②墓碑晚于置顶=删、早于=条目胜;③rotate 三闸各自触发;④fold_hash 对条目顺序不敏感、对任一 last_copied_ms 变化敏感
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --lib clipboard::merge`,Expected: FAIL
- [ ] **Step 3: 实现 merge.rs**——无 IO 纯函数
- [ ] **Step 4: 跑测试确认通过**——同 Step 2,Expected: PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 并集合并规则(max-wins/墓碑/轮换/digest 折叠哈希)"`

