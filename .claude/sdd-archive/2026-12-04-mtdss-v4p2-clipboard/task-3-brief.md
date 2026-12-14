### Task 3: 本地存储(store.rs:原子写+去抖+轮换+保险丝+blob)

**Files:**
- Create: `crates/daemon/src/clipboard/store.rs`
- Test: `crates/daemon/src/clipboard/store.rs` 内 #[cfg(test)]

**Interfaces:**
- Consumes: Task 2 类型与常量
- Produces:
  - `pub(crate) struct ClipboardStore`(内部 `Mutex<StoreInner>` + 专属写线程 mpsc;构造 `ClipboardStore::start(home: &Path) -> Arc<Self>`)
  - `fn entries(&self) -> Vec<ClipEntry>`(按 last_copied_ms 降序快照)、`fn get(&self, id: &str) -> Option<ClipEntry>`、`fn tombstones(&self) -> Vec<ClipTomb>`
  - `fn upsert(&self, e: &ClipEntry) -> bool`(经 merge::fold_entry 合并;变更才触发写)、`fn delete(&self, t: &ClipTomb) -> bool`(同步删 thumbs blob 与 clip-cache)
  - `fn put_thumb(&self, jpeg: &[u8]) -> ThumbRef`、`fn thumb_bytes(&self, r: &ThumbRef) -> Option<Vec<u8>>`
  - `fn flush(&self)`(同步屏障:排干写线程;daemon shutdown 调)
  - 写语义:250ms 去抖合并(taskstore write_atomic 同款临时件+rename);损坏=改名 `clipboard.json.bad-<ts>` 重开+warn;轮换在写路径收口(调 merge::rotate,超限/超龄/超保险丝退役最老,退役清 blob;**墓碑 30 天 TOMB_TTL_MS 过期同路径清扫**);存 `{home}/clipboard.json` 形如 `{"entries":[…],"tombstones":[…]}`

- [ ] **Step 1: 写失败测试**——①去抖:500ms 内 upsert 10 次只落盘 ≤2 次(数写线程 rename 次数或暴露测试缝计数);②轮换:插 1001 条→盘上 ≤1000 且最老被退役、blob 被删;③保险丝:伪造超 32MiB 的条目集→轮换到线下;④损坏:写坏 JSON→load 重开为空且 .bad 文件存在;⑤flush:upsert 后 flush→读盘可见
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --lib clipboard::store`,Expected: FAIL
- [ ] **Step 3: 实现 store.rs**——写线程用 `std::thread`+mpsc+`park_timeout` 去抖(不占 tokio worker);轮换/合并调 Task 4 merge(先写测试后实现次序在本任务内允许前向引用 merge 的最小桩,Task 4 落地真实现)
- [ ] **Step 4: 跑测试确认通过**——同 Step 2,Expected: PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 剪切板本地存储(原子写/250ms 去抖/轮换/32MiB 保险丝/blob)"`

