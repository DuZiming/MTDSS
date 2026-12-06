### Task 5: 响应端 serve 臂(digest/push 单帧、fetch 流式)

**Files:**
- Create: `crates/daemon/src/clipboard/serve.rs`
- Modify: `crates/daemon/src/ctrl.rs` `serve_pooled`(非 mux 臂)与 `crates/daemon/src/mux.rs` TAG_CTRL 分派缝:先 `clipboard::serve::handle_ctrl_request_reply`,返回 None 再落 `preview::handle_ctrl_request_reply`(两缝同改,mux/非 mux 行为一致)
- Test: `crates/daemon/tests/clipboard_serve_e2e.rs`(新)

**Interfaces:**
- Consumes: Task 1 proto、Task 3 store(经 DaemonState——本任务先加 `DaemonState.clipboard()` 访问器,持 `Arc<ClipboardStore>`;state.rs 构造处接线)
- Produces: `pub(crate) async fn handle_ctrl_request_reply(state: &Arc<DaemonState>, req: CtrlRequest) -> Option<CtrlReply>`
  - `ClipboardDigest` → Frame(ClipboardDigestResp,值=store digest)
  - `ClipboardPush` → 逐条 fold/墓碑应用,Frame(ClipboardPushResp{applied});有变更则广播 IPC 事件 `event.clipboard_changed`(经 state.events(),EventFrame 先例 state.rs:662)
  - `ClipboardFetch` → Stream(CtrlStreamOut):把 entries+tombstones 装进 ClipboardBatch(累计 proto 编码 ≤4 MiB 一批),逐批一 DataChunk(DataBegin→Chunk*→DataEnd,复用 DataBegin/DataChunk/DataEnd 帧序,preview::read_range_reply 同款)

- [ ] **Step 1: 写失败测试**——clipboard_serve_e2e.rs:双 daemon(spawn_test_server 同 ctrl_e2e.rs 模板)A 侧 IPC 插 2 条(测试注入缝:Task 7 的 clipboard.import 未到,先用 daemon 测试驱动直调 store——测试里拿 `state.clipboard()` upsert),B 侧直发 CtrlRequest{clipboard_digest} 过真连接,断言 count/fold;发 clipboard_fetch 拿到流式两批内全部条目;发 clipboard_push 应用 1 条回 applied=1
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --test clipboard_serve_e2e`,Expected: FAIL
- [ ] **Step 3: 实现 serve.rs + 两处分派缝 + state 接线**(DaemonOpts 无新参;store 在 Daemon 构造时 start,shutdown 时 flush)
- [ ] **Step 4: 跑测试确认通过**——同 Step 2,Expected: PASS(既有 ctrl_e2e/serve_e2e 同轮跑保回归)
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): ctrl 响应端剪切板三臂(digest/fetch 流式/push)双缝分派"`

