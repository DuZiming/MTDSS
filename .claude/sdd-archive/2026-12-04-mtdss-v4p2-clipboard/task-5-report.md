# Task 5 报告:响应端 serve 臂(digest/push 单帧、fetch 流式)

**Status: 完成** · 提交:`81cc02c` feat(v4p2): ctrl 响应端剪切板三臂(digest/fetch 流式/push)双缝分派(branch v4p2,worktree)

## 落地面

### 新文件
- `crates/daemon/src/clipboard/serve.rs` —— 三臂分派缝:
  - `handle_ctrl_request_reply(&Arc<DaemonState>, CtrlRequest) -> Option<CtrlReply>`(plan 钉死签名):版本闸(不符落既有链回 UNSUPPORTED_VERSION)→ 三变体就地消化,其余 None 落 preview 缝再落既有单帧分发。
  - **digest**(单帧):`store.digest()` 直取(count / fold_hash / max_last_copied_ms,空 store max=0、fold=0 确定性)。
  - **push**(单帧):整段应用在 `spawn_blocking` 收口(blob 写/退役清是盘面)——逐条先 `put_thumb` 物化线上 JPEG 字节拿引用,`from_proto` 转本地形态再 `store.upsert`(max-wins/墓碑压制/轮换/files 规范化全在 store 边界);墓碑走 `store.delete`(产物同步清)。applied=变更条数;有变更才广播 `event.clipboard_changed`{ids:[applied ids]}(state.rs:662 EventFrame 先例)。
  - **fetch**(流式):快照 → 有界通道(BATCH_WINDOW=4)+ 生产任务(Sender 不出任务,preview 缝纪律)→ 逐批 `spawn_blocking` 装配(thumbs 读是盘面,内存同时只驻一批)→ 每批恰一 `Ok(bytes)`,core 泵 begin/chunk*/end。装配收尾异常(理论不可达)以 CtrlError 帧收尾、无 DataEnd(transport 契约)。

### 修改
- `clipboard/store.rs`:加 `digest()`(本任务唯一 store 改动,plan 指定)。
- `clipboard/merge.rs`:摘 `fold_hash` 的 `#[allow(dead_code)]`(digest 臂消费)。
- `clipboard/mod.rs`:声明 `serve` 模块;`from_proto/to_proto` 窄豁免摘除(serve 消费);豁免注更新(model 剩捕获面归 T8,store 剩 sync/api/capture 面归 T6/T7/T8)。
- `state.rs`:`clipboard: Arc<ClipboardStore>` 字段 + `load()` 构造(`ClipboardStore::start(home)`)+ `clipboard()` 访问器(同 `tasks()` Arc 出借模式)。
- `lib.rs`:`Daemon::shutdown` 在 ctrl 池 reset 后加 `state.clipboard().flush()`(屏障后删启动锁)。
- `ctrl.rs`:`serve_pooled` 非 mux 臂链头剪切板;**中继响应端裸 serve 臂同样链头**(见 §偏差 3);直驱遗留臂占位替换(digest/push 经 serve 真帧,fetch 因单帧 CtrlResponse 承载不了流保留 INTERNAL 明示);守卫臂保留并更新注释;新增 `CtrlPool::clipboard_request/clipboard_streaming` 两个 pub(crate) 薄包(见 §偏差 2)。
- `mux.rs`:TAG_CTRL 臂链头剪切板(与非 mux 臂逐字同形)。
- `Cargo.toml`:prost 升直依赖(见 §偏差 1)。

### 测试
- `crates/daemon/tests/clipboard_serve_e2e.rs`(新):进程内双 daemon(spawn_test_server 同 ctrl_e2e 模板),单用例九段:①空仓 fetch 良构流零批;②A 侧 doc(hidden) 缝注入 2 条;③digest 过真连接与本地全等;④fetch 批内全条目(逐帧解码 ClipboardBatch);⑤事件订阅;⑥push applied=1 + A store 可见 + `event.clipboard_changed`{ids};⑦幂等重推 applied=0 且无事件(600ms 负面断言);⑧墓碑臂 applied=1 条目消失 + 事件;⑨收口 digest 删后仍全等。日志实证本用例走 mux=true(覆盖 mux TAG_CTRL 缝)。

## 偏差与理由(全部为评审留痕)

1. **Cargo.toml 加 `prost.workspace = true`**:serve.rs 的 `encode_to_vec/encoded_len` 是 daemon 生产面首次直接用 prost trait;prost 已是 mtdss-core 传递依赖,零新增编译单元(daemon dev-dep 本就有 prost,注释同款口径)。
2. **lib.rs 加 5 个 `#[doc(hidden)]` 直驱面 + ctrl.rs 加 2 个 pub(crate) 池薄包**:任务书要求「A 侧经 Daemon test handle 直驱 `state.clipboard().upsert`」,但 `Daemon.state` 私有、`ClipboardStore`/`ClipEntry` 均 pub(crate),跨 crate 测试唯一可达形是 doc(hidden) 标量参数方法——沿 `punch_note_exhaust`/`preview_read_range`/`preview_thumb` 现成先例:`clipboard_upsert_text`(注入,返回 id)、`clipboard_digest`(本地 digest 投影)、`clipboard_entry_ids`(应用面断言)、`clipboard_ctrl`(单帧发起)、`clipboard_ctrl_stream`(流式发起);池薄包 `clipboard_request`(转发 `request`)/`clipboard_streaming`(转发 `preview_streaming`)是它们的 pub(crate) 后端,同 `CtrlPool::preview_thumb` 先例,均不进 RPC 契约。
3. **中继响应端裸 serve 臂也链头(第三处 serve 面)**:任务书只点名两缝,但 ctrl.rs 中继臂注释里就写着 V4-1 field 修复的教训(「唯一漏接的第四处 serve 面」——preview 请求走中继线落 INTERNAL 桩,probe e2e RED 实证)。不链头则剪切板 fetch 走中继线复刻同一坑(digest/push 会落直驱臂真帧,fetch INTERNAL),Task 6 sync 在「两设备仅中继可达」拓扑下即坏。三臂同链同序,行为一致。
4. **fetch 分批帽取 `STREAM_CHUNK_CAP`(256 KiB)而非 4 MiB**:core 泵把生产者超 256 KiB 的块拆成多个 DataChunk(`bytes.chunks(STREAM_CHUNK_CAP)`),Task 1 proto 契约「DataChunk.data = 恰一个编码后的 ClipboardBatch」只在批 ≤ 拆帧帽时成立。256 KiB 严格在 spec §2 的 4 MiB 预算内(预算是上界),大历史多几帧、背压粒度更细;serve.rs 常量注释钉死推理。**(Fix Round 1 被 Ruling 替代:改长度前缀帧序 + 2 MiB 打包目标,见文末 Fix Round 1 §1/§2。)**
5. **空仓 fetch = 零批(begin+end),非「一个空批」**:空批 prost 编码为 0 字节,泵的 `chunks()` 对空块不产生帧(transport 空段零帧纪律,preview 缝同款口径,preview.rs 模块注「空段零帧」钉死)。发起端见良构流正常收尾即知空仓;serve.rs 模块注与测试断言均按此收口(plan 的「仍发一个空批」机制描述在 transport 纪律下不可表达,意图=良构流,已满足)。

## 已知角落(记录不处理)
- push 条目被墓碑压制(upsert=false)时,已物化的 thumbs blob 成孤儿(≤4 张 × 64KB/次;仅「带缩略图的迟到复制撞新鲜删除」窄窗,无害)。store 接口面本任务只许 `digest()`,孤儿清归 sync 波的接口面机会(serve.rs 注释留痕)。**(Fix Round 1 已收口此半边:upsert=false 即撤本次新落 blob,见文末 §4;fold 臂弃 ref 半边仍为 store 级缓债。)**

## 测试
- `cargo test -p mtdss-daemon --test clipboard_serve_e2e`:1 passed(RED→GREEN 全程留痕:先跑出 INTERNAL「剪切板同步未接线」预期红,实现后绿)。
- `cargo test -p mtdss-daemon --lib clipboard`:23 passed。
- `cargo test -p mtdss-daemon --no-fail-fast` 全量(终码复跑):**全绿零败**——lib 385 / clipboard_serve_e2e 1 / ctrl_e2e 31(双缝回归)/ relay_e2e 18(中继臂回归)/ daemon_e2e 34 / jobs_e2e 23 / login 族 16 / tray 14 / update 12 / 其余全过,exit 0。
- `cargo clippy -p mtdss-daemon --all-targets`:本任务新增代码零告警;余量告警均为 T3/T4 既有(store.rs 模块注 doc 缩进 ×8、`canonicalize_files` &mut Vec、merge.rs 测试 to_vec),未动。
- 过程一次全量跑中 `jobs::tests::remote_copy_transient_poll_failure_resets_counter` 负载下红(50ms/100ms/300ms 计时窗),单跑复绿,终码全量复跑亦绿——判负载性偶红与本次改动无关(jobs 面零接触)。

## 自核对账(brief 的 Before-You-Report 清单)
- 三处 serve 缝(mux TAG_CTRL / 非 mux serve_pooled / 中继裸 serve)同链同序 ✓;直驱占位替换 ✓;守卫臂保留 ✓
- 流式:批 ≤256 KiB(在 4 MiB 预算内)✓;单条越帽不可拆按原样成批,上游捕获帽(~1.1 MiB)远低于 16 MiB 帧帽 ✓;装配收尾异常 CtrlError 帧收尾无 DataEnd ✓;空仓良构流零批 ✓
- push:thumbs 物化先于 upsert ✓;files 序 store 边界规范化 ✓;变更才广播事件 ✓
- digest:空 store max=0、fold=0(加法折叠空集)确定性 ✓
- shutdown flush 已接线(ctrl reset 后、删启动锁前)✓

---

# Fix Round 1(评审 Important,controller Ruling 绑定)

**Status: 完成** · 提交:`30c18bf` fix(v4p2): fetch 流契约改长度前缀帧序(重组面切批)+ 压制片孤儿清

## 改了什么

1. **serve.rs fetch 泵改长度前缀帧序**(Ruling §1,替代「每 DataChunk 恰一批」旧约):
   - 每批一帧 `[u32 LE len][批编码]` 入通道;transport 泵按 `STREAM_CHUNK_CAP` 拆帧不再破批(拼接无损还原帧序列),发起端重组至 DataEnd 后按长度前缀切批解码。
   - 批打包目标改 `BATCH_TARGET_BYTES = 2 MiB`;**单条自身越界仍自成一批**(评审否决 ingest 闸方案——拒收 >256KiB 条目会把本地历史与同步历史劈叉,违 spec §4.1;§2 允许 1 MiB 文字)。单条最坏 ≈1 MiB 文字 + 256 KiB thumbs + meta ≈ 1.3 MiB,远低于 16 MiB CtrlResponse 帧帽。
   - 空仓 = 零帧(begin+end),不变。模块/函数注释同步改约。
2. **proto 注释改约**(Ruling §2,无 schema 变更,bytes 保持不透明):ctrl.proto fetch 契约行改为「fetch 流的 DataChunk 拼接字节 = [u32 LE len][ClipboardBatch] 帧序列;发起端重组至 DataEnd 后按长度前缀切批解码;泵可按 STREAM_CHUNK_CAP 拆帧,拆帧不破批」,并留 T5 评审 Ruling 改约缘由注。
3. **e2e 改重组消费 + tripwire**(Ruling §3):
   - `collect_batches` 重写:收齐全量 DataChunk 拼接字节至 DataEnd → 长度前缀切帧逐批解码(帧残缺/批不可解码即显形);原有小条目 fetch 用例全部走重组面。
   - 新增 ⑩ 大条目 tripwire:注入 3 条 ~700 KiB 文字(单条远超 256 KiB 拆帧帽,泵必拆帧;两条打包 ≤2 MiB、第三条落第二批 → 恰 ≥2 批),重组断言全仓 5 条(2 小 + 3 大)在场、大条目字节逐字节原样、条目不重复。
4. **压制片孤儿清**(Ruling §4):`apply_batch` 对 `upsert == false`(墓碑压制/时刻不更新)的条目,把本调用刚落的 thumbs blob 即撤——新增 `store.remove_thumb(&ThumbRef)`(safe_blob_name 守卫 + 尽力而为删文件;put_thumb 恒换新名,撤的必是本次新件,不伤已存条目)。注释留痕**余下半边为 store 级缓债**:upsert true 走 fold_entry 更新臂时既有条目保留旧 refs、本次新落 refs 被弃成孤儿,serve 侧无法区分「新插入」与「折叠弃 ref」,须 store 接口面承载,归 sync 波。

## 测试(命令 + 输出)

- `cargo test -p mtdss-daemon --test clipboard_serve_e2e`:**1 passed; 0 failed**(14.27s;tripwire 3×700KiB 经泵拆帧重组原样到达,≥2 批断言过)。
- `cargo test -p mtdss-daemon --lib clipboard`:**23 passed; 0 failed**(10.99s)。
- `cargo test -p mtdss-proto --test proto_roundtrip`:10 passed(注释改约零 schema 影响)。
- `cargo clippy -p mtdss-daemon --all-targets`:新增代码零告警(余量均为 T3/T4 既有)。
