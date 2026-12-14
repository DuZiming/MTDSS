### Task 6: 同步 actor(连接即对账+在线增量+旧端跳过)

**Files:**
- Create: `crates/daemon/src/clipboard/sync.rs`
- Modify: `crates/daemon/src/ctrl.rs`——`CtrlPool` 加 `pub(crate) async fn clipboard_fetch_stream(&self, state, device, req: CtrlRequest) -> Result<CtrlStreamOutcome, CtrlErr>`(镜像 preview_read_range 的 send_streaming_by_mode 消费面);`warm_insert` 返回 true 的两处调用点(request 拨号臂/respond_session)+ `spawn_initiator_serve` 各插 `crate::clipboard::on_peer_ready(&state, &device)`
- Test: `crates/daemon/tests/clipboard_sync_e2e.rs`(新)

**Interfaces:**
- Consumes: Task 5 serve/DaemonState.clipboard()
- Produces:
  - `pub(crate) fn on_peer_ready(state: &Arc<DaemonState>, device: &str)`(per-device 去抖:同一对端 5s 冷却 + 单飞;spawn reconcile)
  - `pub(crate) fn broadcast_mutation(state: &Arc<DaemonState>)`(对本机 store 变更后,向当前池内在线对端各发 clipboard_push 单条/墓碑)
  - reconcile 流程:发 ClipboardDigest → 一致则止;不一致发 ClipboardFetch 收流→逐 batch fold→再互推一次自家独有条目(对端也会对我们对账,幂等);对端回「缺 body INTERNAL」形态错误→该对端记入本代际跳过集(不再推,直至下次对账重试)

- [ ] **Step 1: 写失败测试**——clipboard_sync_e2e.rs:①A 插 3 条→B 上线(warm 连接建立)后 2s 内 B store 有 3 条(对账补齐);②A 再插 1 条→B 秒级收到 push;③B delete→A 条目消失(墓碑传播);④**幂等**:强制 B 二次 on_peer_ready→条数不变无重复;⑤旧端模拟:对端 handler 返回缺 body 错误→跳过集生效(无重试风暴,日志一条)
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --test clipboard_sync_e2e`,Expected: FAIL
- [ ] **Step 3: 实现 sync.rs + CtrlPool 流式消费面 + 连接钩子**
- [ ] **Step 4: 跑测试确认通过**——同 Step 2,Expected: PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 剪切板同步 actor(连接即对账/增量推/墓碑传播/旧端跳过)"`

