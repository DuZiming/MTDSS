# Task 6 报告:同步 actor(连接即对账 + 在线增量 + 旧端跳过)

**Status: DONE**(自评全绿;详见末节测试账)

## Commits

- `6152429` `feat(v4p2): 剪切板同步 actor(连接即对账/增量推/墓碑传播/旧端跳过)`
  (分支 v4p2,单提交;8 files changed, +1495/−26)

## 落地面

### 新文件
- `crates/daemon/src/clipboard/sync.rs` — 同步 actor 本体:
  - `pub(crate) fn on_peer_ready(state, device)`:per-device 5s 冷却 + 单飞
    (判定与标记同一把 std 锁临界区,并发触发恰一程胜出),过闸即
    `tokio::spawn` reconcile;收尾摘单飞,Done 清跳过集,失败 debug 留痕。
  - `pub(crate) fn note_dirty(state, ids)` / `pub(crate) fn broadcast_mutation(state)`:
    脏集按 id 记账(T7/T8/T9/T10 接线面,本任务带 doc(hidden) 测试缝);
    broadcast 整集 `mem::take` 原子排干(无丢窗),对 `CtrlPool::pooled_online_peers()`
    每对端 spawn 一程 push(载荷按 id 从 store 现读,含删除 id 的墓碑,
    spawn_blocking 装配);跳过集命中即拦(计数照记,不发送——无重试风暴)。
  - `reconcile(state, device)` 五段:digest 往返(count+fold 同即止,纯内存
    快面)→ fetch 流式拉全量 → 逐批经 **serve::push_body 同一应用面**落库
    (复用不复制,fold/压制/轮换/事件广播全在边界内)→ 尾推比对端
    `max_last_copied_ms` 严格更新的本机条目(≤HISTORY_KEEP)→
    `store.sweep_orphan_thumbs()` 收口。每程恰一条 info。
  - fetch 重组(评审 Ruling 契约):DataChunk 拼接至 DataEnd,累计超
    `FETCH_REASSEMBLY_CAP`(64 MiB = store 保险丝 2×)即协议错误中止;
    后按 `[u32 LE len][ClipboardBatch]` 切帧解码(`decode_frames` 纯函数,
    前缀残缺/帧体越界/批不可解码三臂全真 Result,零 assert/panic)。
  - 旧端形态判定 `is_old_peer_form`:CtrlError `INTERNAL` ∧ 文案含
    「缺 body」的合取(不放大到任意 INTERNAL)。命中即记跳过集
    (`ReconcileOutcome::OldPeerMarked` 臂——收尾不清集,下程成功对账清出)。
  - actor 状态 `ClipboardSyncActor` 挂 DaemonState 单份(state.rs 字段 +
    `clipboard_sync()` 访问器;计数/跳过集经 doc(hidden)
    `Daemon::clipboard_sync_stats` 透出,测试断言面,生产零负担)。
- `crates/daemon/tests/clipboard_sync_e2e.rs` — 三用例(brief Step 1 五案 +
  中继案,全 worker_threads=2 + case_gate=2,有界轮询纪律):
  1. `sync_reconcile_increment_tomb_and_idempotent`:①A 插 3 条(含 1 条
     带 blob 的文件条目)→ 关闭 B 侧暖连句柄逼真实重建路径 → B 限期收齐
     且 blob 物化;②note+broadcast → B 秒级收到,pushSends 计数推进;
     ③B delete(T10 形态:store.delete+note+broadcast)→ A 条目消失 +
     墓碑在场;④B 本地独有条目造 digest 差异 → 冷却窗走完强制二次
     on_peer_ready → 全量重放后条数不变无重复、blob 零孤儿风暴、双侧
     digest 全等。
  2. `sync_old_peer_skip_blocks_push_until_reconcile_heals`:⑤B serve 注错
     回「缺 body INTERNAL」→ skipped=true;广播被拦(pushSends 不动 +
     pushSkips 推进,无重试风暴);注错解除 → 对账重试 → 跳过清 + fetch
     自愈补齐 + 增量推恢复。
  3. `sync_reconcile_over_forced_relay`(缓债①):双侧 `start_with_force_relay`
     + 中继开通 + 数据面(镜像 relay_e2e::Pair::new_forced),单侧驱动
     对账,digest/fetch/push 三臂全走真中继——铁证双份:发起端池条目
     `ctrl_warm_state == Some(true)`(中继条目,直连竞速胜出即显形)+
     服务器 relay_usage 台账落库(直连恒 0)。第三缝(respond_session
     中继臂的剪切板 serve 链)实机证毕。

### 修改
- `crates/daemon/src/ctrl.rs`:
  - `CtrlPool::clipboard_fetch_stream`(生产 fetch 发起面,镜像
    preview_read_range 消费 `preview_streaming` 的同缝;T5 的
    `clipboard_streaming` 改为薄转发至此)。
  - `CtrlPool::pooled_online_peers()`:池内活连接设备清单(广播目标面)。
  - **连接钩点三处**(选点说明):①`spawn_initiator_serve` 缝内——它本身
    就是「本端拨号直连入池并挂 serve」四个收口点(request 新拨/preview
    新拨/ensure_warm/验证缝换新)的统一挂载面,一处挂钩全覆盖(含预热
    主连接源);②`CtrlPool::request` 拨号臂 warm_insert 成功的中继臂
    (中继连接不挂 serve,挂钩在此兜中继拓扑);③`respond_session` 的
    inserted 臂(被动侧 accept——大 pk 侧从不主动拨,被动侧对账由此驱动;
    decline 臂不挂,池内已有活连接即已对过)。单侧对账已双向收敛(fetch
    全量 + 尾推),双侧触发是幂等加速。
- `crates/daemon/src/clipboard/serve.rs`:
  - 旧端形态注错缝(`clipboard_old_peer_fault` 置位即三臂回「缺 body
    INTERNAL」单帧;生产恒 false,e2e 断言面)。
  - **缓债③**:BATCH_WINDOW 注释漂移修正(2 MiB 目标 / 4 批窗 ≈ 8 MiB、
    单条越界批最坏 ~10 MiB 在飞)。
- `crates/daemon/src/clipboard/store.rs`:
  - **缓债②**:`sweep_orphan_thumbs()`——枚举 clipboard-thumbs/ 差集清扫
    无活条目引用的盘上件;reconcile 全量收口处调一次 + doc(hidden) 可直驱;
    单测钉「恰两孤儿扫除/引用件保留/稳态零删除/目录未建零错」。
  - **携带修(评审级,本任务 reconcile 全量回放面的发散环收口)**:
    `store.delete` 增加墓碑 vs 在场条目的时刻仲裁——墓碑时刻**不早于**
    在场条目才摘除,陈旧墓碑(对端 fetch 全量回放里的旧删除撞上本端
    「复活晚于删除」新态)只录墓碑不摘条目。原无仲裁摘除会把较新条目
    错误抹掉并在下次全量对账形成「条目被抹 → digest 永不等 → 再 fetch
    再抹」的发散环。本机用户删除恒 now-ms > 条目时刻,删除路径行为不变;
    单测钉死(陈旧墓碑保条目/迟到复制仍压制/新鲜墓碑照常摘除)。
- `crates/daemon/src/clipboard/mod.rs` — sync 模块挂入 + 五面模块注更新。
- `crates/daemon/src/state.rs` — `clipboard_sync` actor 字段 + 访问器、
  `clipboard_old_peer_fault` 注错位 + 两访问器。
- `crates/daemon/src/lib.rs` — doc(hidden) 测试缝八件:
  `clipboard_upsert_file_entry`(blob 断言原料)/`clipboard_delete_entry`
  (T10 形态:store.delete+note+broadcast)/`clipboard_note_mutation`/
  `clipboard_broadcast`/`clipboard_on_peer_ready`(强制触发)/
  `clipboard_set_old_peer_fault`/`clipboard_sync_stats`(计数 + skipped)/
  `clipboard_tombstone_ids`。

## 测试账

- 单元(lib):`cargo test -p mtdss-daemon --lib` — **390 passed / 0 failed**
  (新增 sync 三测:旧端形态合取/切帧协议错误三臂/尾推严格新选择;store
  两测:时刻仲裁/孤儿清扫)。
- e2e(新):`cargo test -p mtdss-daemon --test clipboard_sync_e2e` —
  **3 passed / 0 failed**(单独跑与同文件并行跑各一轮均绿;
  15.6s / 23.0s / 11.2s,同文件并行 22.9s)。
- 全量:`cargo test -p mtdss-daemon --no-fail-fast` — **27 targets 全
  `test result: ok`,0 failed**(合计 571 测试;lib 390 / clipboard_sync_e2e
  3 / ctrl_e2e 31 / daemon_e2e 34 / jobs_e2e 23 / relay_e2e 18 / tray_logic
  14 / update_e2e 12 / login_v3p1 10 / ops_unit 7 / flow_unit 7 /
  daemon_basic 7 / jobs 23 / login 6 / online 4 / contract_golden 1 /
  clipboard_serve_e2e 1 / unix 门空壳若干 0)。
  - 注:首轮全量(与本人逐套件验证并发跑,资源争用)有 1 target 失败,
    tail 截断未留名;争用排除后的干净全量复跑 27 targets 全绿——判负载
    型偶发,非代码回归(疑涉套件已逐个复跑核实:lib/clipboard_sync/
    clipboard_serve/ctrl_e2e 31/daemon_e2e 34/jobs_e2e 23/relay ctrl_browse/
    contract_golden/daemon_basic/flow_unit)。非 login/reinitiated 家族,
    无需家族豁免。
- clippy(本机 1.99,比 CI 工具链新且更严):本任务新码零告警;余下告警
  (store.rs 模块注 doc_lazy_continuation、canonicalize_files ptr_arg、
  merge.rs 测试 redundant closure)均为 base 提交既有、不在本任务触碰面。
- 相邻套件回归抽查(钩子面无扰):clipboard_serve_e2e 1 绿 /
  ctrl_browse_via_relay 1 绿 / relay_e2e 全量 18 绿(全量轮内)。

## 设计说明与漏面钉档

1. **尾推启发式**:只推比对端 max 严格新的条目——本机较旧的独有条目漏推,
   由对端自己的对账 fetch 全量自愈;**墓碑不随尾推**(fetch 已携带全量
   墓碑;且推回陈旧墓碑会在无仲裁摘除面误删对端较新条目——该面已按上
   文携带修收口,但尾推仍不送墓碑,避免语义双路径)。
2. **旧端形态**:CTRL_VERSION 未随剪切板变体升版(proto3 加变体互通面),
   旧端对 digest/fetch/push 一律落既有「ctrl 请求缺 body」INTERNAL 臂;
   判定取 code+文案合取,不误吞真实 INTERNAL。
3. **对账事件面**:fetch 批应用复用 serve::push_body,变更即广播
   `event.clipboard_changed`(applied ids)——UI 刷新语义与 push 臂一致。
4. **中继臂钩点的单向性**:中继连接响应端不入池不挂 serve,被动侧无钩点
   ——发起端单侧对账已双向收敛(拉全量 + 尾推),不破一致性。
5. **孤儿清扫竞态**:并发 put_thumb(未来捕获面)刚落未挂引用的窗内可被
   误扫——后果 = 引用悬空取图 None(UI 无封面,条目照常),可丢便利
   数据下不成比例防御,store 注既定口径。
6. **中继 e2e 的竞速**:强制中继用例与 ctrl_browse_via_relay 同形(装配
   完成即驱动,发起端池尚空 → 拨号走 force 注错臂);warmer 直连若抢先
   入池会被 `ctrl_warm_state == Some(true)` 铁证断言显形(实测多轮未现)。

## Self-Review 对照

- 重组有界缓冲/真错误路径/零 assert ✓(64 MiB 闸 + decode_frames 三臂
  Result;单测钉死)。
- 冷却/单飞竞态 ✓(同锁临界区判定+标记;两程快速连发 → 一程;e2e ④⑤
  强制触发面回归)。
- broadcast 排干恰一次 ✓(mem::take 原子;载荷按 id 推时现读);跳过集
  成功对账清出 ✓(ReconcileOutcome::Done 臂;OldPeerMarked 臂保集——
  实现中发现并修掉「记了即被收尾撤」的自撤销 bug)。
- 中继案真中继 ✓(双铁证);幂等案无重复 + blob 零风暴 ✓。
- 全绿 ✓(lib 390 + e2e 3 + 全量 27 targets 0 failed)。

## 挂尾/移交

- broadcast/note/delete 的生产调用面按计划归 T7(import)/T8(capture)/
  T9(confirm)/T10(delete)接线;`clipboard_delete_entry` 即 T10 形态
  缝,api 层照搬即可。
- 中继臂被动侧无钩点为设计取舍(见上 4),若未来要求中继被动侧也即刻
  对账,可在 respond_session 中继臂补一发(冷却+单飞已兜幂等)。
