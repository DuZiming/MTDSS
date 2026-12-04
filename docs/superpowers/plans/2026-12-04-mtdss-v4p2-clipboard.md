# MTDSS V4-2 超级剪切板(PC 波)实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Windows 桌面端超级剪切板:本地优先历史 + 设备间 ctrl 面同步 + 两页 UI(当前叠卡/历史列表)+ 文件延迟渲染粘贴(含 Synshu→Explorer 转正)。

**Architecture:** daemon 新增 `clipboard` 子系统(store/merge/sync/serve)+ Windows 专属 `clipwin`(消息窗:捕获监听/延迟渲染/热键);同步走既有 CtrlPool(新 proto 变体:握手 digest、流式全量 fetch、增量 push);UI 新增独立 Tauri 窗口页(当前/历史两页)。

**Tech Stack:** Rust(proto/prost、quinn ctrl 面、tokio、windows-sys Win32 FFI)+ React/Tauri 2 + vitest。

**Spec:** `docs/superpowers/specs/2026-12-04-mtdss-v4p2-clipboard-design.md`(语义权威,本计划按它论证;执行者须读)

## Global Constraints

- proto 只增不改号:新请求变体编号 19/20/21,响应侧 19/21(fetch 复用流式帧 14/17/18);CTRL_VERSION 不升
- 数值(spec §1#8/#11/§2):历史 1000 条/90 天;墓碑 30 天;文字单条 ≤1 MiB(超出整条丢弃);文件条目 ≤64 文件;缩略图 ≤4 张、单张 ≤64 KB/256px;store 总额保险丝 32 MiB;写去抖 250ms
- 自动捕获默认 **OFF**,升级与新装一致,**无首启提示**(spec §1#12);OFF 只关本机捕获,接收/合并照常
- 拉取目标=origin_device(不可变),置顶只翻 last_device;无 peer-cache 回退(spec §1#10)
- Windows 专属面(clipwin/FFI)全部 `#[cfg(windows)]` 门;clipboard 纯逻辑面全平台编译,android/ios 依赖图零新增
- 既有测试全绿纪律:每任务后 `cargo test -p mtdss-daemon -p mtdss-proto` + ui `npm test`;proto 增量进 `proto/tests/proto_roundtrip.rs`
- daemon 侧系统通知沿用 `notify::notify_one`(测试进程自动门已存在)

## Review Focus

1. **文件粘贴时源端离线/拉取失败**:延迟渲染必须落空+toast,不得挂死渲染或交出半文件 → Task 10 Step 1 渲染决策纯函数测试 + Task 10 失败路径测试
2. **系统剪切板高频变更**(密码管理器清空、连续复制):seq 去重 + 250ms 去抖,不逐条刷盘/推送 → Task 3 Step 1 去抖合并测试、Task 9 Step 3 同 seq 丢弃测试
3. **Explorer 万文件 CF_HDROP**:收录前 64 且截断可见,不卡捕获线程 → Task 8 Step 1 边界测试(64/65/1MiB/1MiB+1)
4. **重启 + 对账幂等**:同 id 多源合并单条、重复对账不产生重复/复活 → Task 6 Step 4 双 daemon e2e(两次对账断言)
5. **窗口开着时 push 到达**:列表前置新条目,不重置滚动/选中 → Task 14 Step 2 前置合并纯函数测试

---

### Task 1: proto 剪切板消息组(只增不改号)

**Files:**
- Modify: `proto/proto/ctrl.proto`(请求 oneof 加 19/20/21,响应 oneof 加 19/21)
- Test: `proto/tests/proto_roundtrip.rs`

**Interfaces:**
- Produces: `ClipboardDigest {}`、`ClipboardDigestResp {count, fold, max_last_copied_ms}`、`ClipboardFetch {}`、`ClipboardBatch {entries, tombstones}`、`ClipboardPush {entries, tombstones}`、`ClipboardPushResp {applied}`、`ClipboardEntry {id, is_files, text, chars, files, thumbs, total_size, origin_device, last_device, last_copied_ms, origin_ms}`、`ClipboardFile {path, name, size, mtime}`、`ClipboardTombstone {id, deleted_ms, deleted_by}`(字段号按此序 1 起;**fetch 流契约=T5 裁定(2026-12-04):DataChunk 拼接字节=[u32 LE len][ClipboardBatch] 帧序列,发起端重组至 DataEnd 后按长度前缀切批;批构造目标 ≤2MiB、超限单条独批;泵拆帧不破批**)

- [ ] **Step 1: 写失败测试**——proto_roundtrip.rs 加 `clipboard_roundtrip`:构造含文字条目+文件条目+墓碑的 ClipboardPush 编解码往返,断言字段逐位相等;ClipboardDigestResp 往返断言 count/fold/max_last_copied_ms
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-proto --test proto_roundtrip`,Expected: FAIL(类型未定义)
- [ ] **Step 3: ctrl.proto 加消息组**——注释块钉 V4-2 增量纪律与编号占号(19/20/21;fetch 响应=流式帧序复用 14/17/18,同 file_read_range 先例;旧端解未知变体=缺 body INTERNAL,发起端跳过)
- [ ] **Step 4: 跑测试确认通过**——`cargo test -p mtdss-proto`
- [ ] **Step 5: Commit**——`git add proto && git commit -m "feat(v4p2): proto 剪切板消息组(digest/fetch/push,只增不改号 19-21)"`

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

### Task 7: settings 开关 + IPC 方法面 + 契约 golden

**Files:**
- Modify: `crates/daemon/src/settings.rs`(Settings 加 `clipboard_capture: bool`,Default=false,serde default 前向兼容)、`crates/daemon/src/api.rs`(dispatch 表加 7 臂)、`crates/daemon/src/state.rs`(set_clipboard_capture 通知 clipwin 重挂/摘监听的通道缝,本任务先落通道类型)
- Test: `crates/daemon/tests/contract_golden.rs`(加 clipboard 契约)、settings 单测

**Interfaces:**
- Produces(api.rs 各 fn,JSON 契约钉死):
  - `clipboard.list {tab:"current"|"history", filter:"all"|"text"|"files", q:string, offset, limit}` → `{entries:[{id,kind:"text"|"files",text?(**预览帽 4KiB,char 边界安全,text_truncated? 为真时截断),chars,files:[{name,size}],total_size,origin_device,last_device,last_copied_ms,thumbs_n,truncated_total?}], total}`(tab=current=每 last_device 最新一条投影;truncated_total=截断可见面,未截断缺省;**T7 评审裁定(T8 落地):全文经新增 `clipboard.get {id}` 臂按需拉取,展开行消费**)
  - `clipboard.thumb {id, index}` → `{jpeg_b64}`
  - `clipboard.confirm {id}` → `{ok:true}`(文字=写系统剪切板+置顶;文件=挂延迟渲染壳+置顶;置顶=upsert max-wins+broadcast)
  - `clipboard.delete {id}` → `{ok:true}`(墓碑+广播+清 clip-cache)
  - `clipboard.import {}` → `{entry_id|null}`(读现行系统剪切板手动入条;本任务 daemon 侧为「测试注入缝」形态,真读取 Task 9 clipwin 接线)
  - `clipboard.capture_get` → `{enabled}`;`clipboard.capture_set {enabled}` → `{ok}`(写 settings;变更沿通道通知 clipwin)
  - 事件 `event.clipboard_changed {ids:[…]}`(store 任何变更后广播)

- [ ] **Step 1: 写失败测试**——contract_golden.rs 钉 clipboard.list 空态与插条后两形态的 JSON 快照;settings 加载老 settings.json 不破+缺省 false;capture_set 落盘断言
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --test contract_golden`,Expected: FAIL
- [ ] **Step 3: 实现七臂+settings 字段+事件广播**
- [ ] **Step 4: 跑测试确认通过**——`cargo test -p mtdss-daemon`,Expected: PASS 全绿
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): clipboard IPC 七臂+capture 开关(settings 默认 OFF)+契约 golden"`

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

### Task 9: clipwin.rs(Windows 消息窗:监听/防回声/热键)

**Files:**
- Create: `crates/daemon/src/clipwin.rs`(cfg(windows);lib.rs `#[cfg(windows)] mod clipwin;`)
- Modify: `crates/daemon/Cargo.toml`(windows-sys 加 features `Win32_System_DataExchange`、`Win32_System_Memory`、`Win32_System_Ole`;HDROP 解析用既有 Win32_UI_Shell 于 windows 0.62 crate 或 windows-sys 对应面,与 ipc_bridge.rs:886-1005 同源 API)
- Test: `crates/daemon/src/clipwin.rs` 内 #[cfg(all(test,windows))]

**Interfaces:**
- Consumes: Task 8 build_*、Task 7 capture 通道
- Produces:
  - `pub(crate) enum ClipCmd { Listen{on:bool}, SetText(String), SetDeferred{entry: ClipEntry}, CaptureNow }`、`pub(crate) fn start(state: &Arc<DaemonState>) -> mpsc::Sender<ClipCmd>`(专属线程+message-only 窗口+泵,托盘线程同款 `MsgWaitForMultipleObjectsEx` 模式)
  - 监听:`AddClipboardFormatListener`;WM_CLIPBOARDUPDATE→`GetClipboardSequenceNumber` 与上次比对去重→自写 seq 表命中则忽略(防回声)→读 CF_UNICODETEXT/CF_HDROP→build_*→store.upsert+`broadcast_mutation`+IPC 事件;Listen{on} 按 capture 开关挂/摘
  - 热键:`RegisterHotKey(hwnd, 1, MOD_ALT|MOD_SHIFT, 'V')`→WM_HOTKEY→`crate::uilaunch` 以 `--clipboard-page` 拉 ui(镜像 --update-page 流,Task 11 接收端)
  - 测试缝:`pub(crate) fn should_capture(last_seq: u32, seen: u32, self_writes: &HashSet<u32>) -> bool` 等判定纯函数抽离供测;FFI 体保持薄

- [ ] **Step 1: 写失败测试**——should_capture:同 seq 丢、自写 seq 丢、新 seq 收;HDROP 路径表解析纯函数(内存构造 DOUBLE_NULL_TERMINATED 宽串表)往返
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --lib clipwin`,Expected: FAIL
- [ ] **Step 3: 实现 clipwin.rs**——所有阻塞 FFI 只在泵线程;与 daemon 异步面经 mpsc 桥;`clipboard.import` 接 CaptureNow 真读取
- [ ] **Step 4: 跑测试确认通过**——同 Step 2,Expected: PASS;`cargo check -p mtdss-daemon --target aarch64-linux-android` 或既有 android 门确认依赖图零增(按仓库既有跨检命令)
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): clipwin 消息窗(监听/seq 防回声/Alt+Shift+V 热键/延迟渲染壳挂载点)"`

### Task 10: 延迟渲染拉取链(WM_RENDERFORMAT→下载→HDROP)

**Files:**
- Modify: `crates/daemon/src/clipwin.rs`(WM_RENDERFORMAT 臂)、`crates/daemon/src/clipboard/render.rs`(新:决策纯核心)
- Test: `crates/daemon/src/clipboard/render.rs` 内 #[cfg(test)] + `crates/daemon/tests/clipboard_render_e2e.rs`(新)

**Interfaces:**
- Consumes: `Jobs::start_download(state, &device, paths, &dir, policy, cut, &[]) -> Result<String>`(api.rs:1356 同调用面)+ `state.jobs().wait(&id)`(transfer_wait 同面)
- Produces:
  - `pub(crate) enum RenderPlan { Local{paths:Vec<PathBuf>}, Pull{device:String, paths:Vec<PathBuf>, dest_dir:PathBuf}, Fail{reason:String} }`、`pub(crate) fn render_plan(entry: &ClipEntry, self_device: &str, cache_root: &Path) -> RenderPlan`(origin_device==self→Local;远端→Pull 到 `{home}/clip-cache/<entry_id>/`;源离线(目录快照)→Fail)
  - WM_RENDERFORMAT:按 plan 执行;Pull 走 start_download+wait(**渲染看门狗 10 分钟**超时→Fail);Fail=渲染空 HDROP+`notify_one("超级剪切板","粘贴拉取失败:<原因>")`;成功=HDROP 指向本机路径(cache 或原路径)
  - `clipboard.note_copy {device, paths}`(api.rs 加臂):build_files_entry(origin_device=device,远端缩略图 remote_thumbs)+SetDeferred 挂壳+upsert+broadcast

- [ ] **Step 1: 写失败测试**——render.rs:本机条目→Local;远端→Pull 且 dest=clip-cache/<id>;离线快照→Fail(Review Focus 1 决策面)
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --lib clipboard::render`,Expected: FAIL
- [ ] **Step 3: 实现 render.rs + WM_RENDERFORMAT 臂 + note_copy 臂**(SetClipboardData(CF_HDROP,NULL) 挂壳在 SetDeferred;OWNER 保持 daemon 消息窗)
- [ ] **Step 4: e2e**——clipboard_render_e2e.rs:双 daemon,A 放测试文件,B note_copy 模拟壳后直调渲染决策+拉取函数(不起 Explorer),断言 clip-cache 落盘文件字节相等;A 离线臂断言 Fail 原因文案
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 文件延迟渲染拉取链(origin_device 指向/看门狗/失败 toast)+note_copy 挂壳"`

### Task 11: UI 窗口壳(多页入口+独立窗+热键路由+侧栏按钮)

**Files:**
- Create: `ui/clipboard.html`、`ui/src/clipboard/main.tsx`、`ui/src/clipboard/ClipboardWindow.tsx`(本任务先空壳页:标题栏+两页签占位)
- Modify: `ui/vite.config.ts`(rollupOptions.input 加 clipboard)、`ui/src-tauri/src/ipc_bridge.rs`(加 `open_clipboard_window` 命令,WebviewWindowBuilder 镜像 popout.rs:147,label="clipboard",420×640,单例复用置前)、`ui/src-tauri/src/lib.rs`(`--clipboard-page` 冷启动标记+single-instance 转发,镜像 OPEN_UPDATE_REQUESTED 全套)、`ui/src-tauri/src/main.rs` 或 invoke 注册处、`ui/src/components/Sidebar.tsx`(顶区加「超级剪切板」按钮→invoke)
- Test: `ui/src/lib/clipboardwire.test.ts`(新:RPC 包装与事件订阅的纯逻辑)

**Interfaces:**
- Produces: Tauri 命令 `open_clipboard_window()`(无参);事件 `daemon://clipboard_changed`(ipc_bridge 事件转发面沿既有 EventFrame→listen 映射);`ui/src/lib/clipboardwire.ts`:`listClipboard(tab,filter,q,offset,limit)`、`confirmEntry(id)`、`deleteEntry(id)`、`importClipboard()`、`getThumb(id,index)`、`onClipboardChanged(cb)`、`clipboardPageRequested(cb)`(listen `daemon://open-clipboard`,镜像 open-update);**`WireEntry` 类型钉死在本文件**(字段=Task 7 clipboard.list 返回 entries 元素:id/kind/text?/chars/files/total_size/origin_device/last_device/last_copied_ms/thumbs_n/truncated_total?)

- [ ] **Step 1: 写失败测试**——clipboardwire.test.ts:参数序列化(默认参填充)与事件去抖回调
- [ ] **Step 2: 跑测试确认失败**——`cd ui && npx vitest run src/lib/clipboardwire.test.ts`,Expected: FAIL
- [ ] **Step 3: 实现窗口壳四件**——vite 多页、命令、路由标记、侧栏按钮
- [ ] **Step 4: 跑测试确认通过**——同 Step 2 + `npm run build`(tsc 门),Expected: PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 超级剪切板窗口壳(vite 多页/独立窗/--clipboard-page 路由/侧栏入口)"`

### Task 12: 当前页(叠卡+滚轮翻面+确定)

**Files:**
- Create: `ui/src/clipboard/CurrentPage.tsx`、`ui/src/clipboard/EntryCard.tsx`(文字卡/文件卡)、`ui/src/lib/clipboardui.ts`
- Test: `ui/src/lib/clipboardui.test.ts`

**Interfaces:**
- Consumes: Task 11 wire 层
- Produces(clipboardui.ts 纯函数,UI 只渲染):
  - `currentCards(entries: WireEntry[]): WireEntry[]`(每 last_device 取 last_copied_ms 最新一条,整体按其降序)
  - `relTime(ms: number, now: number): string`("刚刚/N 分钟前/昨天 HH:mm/…"五档)
  - `entrySubtitle(e: WireEntry): string`("文字 · N 字"/"N 个文件 · 大小",含截断"已收录 64/共 N")
- UI 行为:滚轮翻卡仅改本地索引;「确 定」→confirmEntry→toast「已置顶」;文件卡确定文案同钮(spec §5 语义,移动端才分叉保存——PC 统一「确定」);卡片缩略图懒取 getThumb;**空态**(无任何条目)=居中引导「在任意应用按 Ctrl+C,或点右上「导入系统剪切板」;开启自动捕获请点 ⚙」

- [ ] **Step 1: 写失败测试**——currentCards:3 设备各 2 条→3 张卡取各最新且按时间降序;无条目设备不出现;relTime 五档边界
- [ ] **Step 2: 跑测试确认失败**——`cd ui && npx vitest run src/lib/clipboardui.test.ts`,Expected: FAIL
- [ ] **Step 3: 实现 CurrentPage/EntryCard/clipboardui**(叠卡后卡 12px 底边+一行小字;themes.css 变量消费,不新造色)
- [ ] **Step 4: 跑测试确认通过**——同 Step 2,Expected: PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 当前页叠卡(每终端最新/滚轮翻面/确定置顶)"`

### Task 13: 历史页(过滤+搜索+分组+展开+删除)

**Files:**
- Create: `ui/src/clipboard/HistoryPage.tsx`
- Modify: `ui/src/lib/clipboardui.ts`
- Test: `ui/src/lib/clipboardui.test.ts`(增)

**Interfaces:**
- Produces(clipboardui.ts 增):
  - `filterEntries(entries, filter:"all"|"text"|"files", q:string): WireEntry[]`(q 对 text 全文/files 名子串,大小写不敏感)
  - `groupByDay(entries, now): {label:"今天"|"昨天"|dateStr, entries: WireEntry[]}[]`(本地时区日界)
  - UI 行为:行点击展开(全文/文件清单+缩略图行);展开内 删除(灰)→deleteEntry、确定(主)→confirmEntry;✕ 悬停同删;滚动到底 `offset+=60` 续载(总 total 上限截断)

- [ ] **Step 1: 写失败测试**——filterEntries 三态+q 命中;groupByDay 今天/昨天/更早三组与跨午夜边界(注入固定 now)
- [ ] **Step 2: 跑测试确认失败**——同 Task 12 Step 2,Expected: FAIL
- [ ] **Step 3: 实现 HistoryPage**
- [ ] **Step 4: 跑测试确认通过**——`npx vitest run src/lib/clipboardui.test.ts`,Expected: PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 历史页(过滤/搜索/按天分组/行展开/删除/续载)"`

### Task 14: 事件实时刷新+⚙ 开关+导入钮+热键唤起接线

**Files:**
- Modify: `ui/src/clipboard/ClipboardWindow.tsx`、`ui/src/clipboard/CurrentPage.tsx`、`ui/src/clipboard/HistoryPage.tsx`、`ui/src/lib/clipboardwire.ts`
- Test: `ui/src/lib/clipboardui.test.ts`(增前置合并)

**Interfaces:**
- Produces: `mergeIncoming(oldList: WireEntry[], incoming: WireEntry[]): WireEntry[]`(按 id 去重前置,保序其余不动——Review Focus 5:UI 收 clipboard_changed 仅增量拉新条合并,不整表重置滚动/展开态);⚙ 弹出捕获开关(capture_get/set);「导入系统剪切板」钮(importClipboard);`clipboardPageRequested` 打开/置前窗口(热键→daemon→--clipboard-page→single-instance→事件)

- [ ] **Step 1: 写失败测试**——mergeIncoming:新条前置、既有条不动次序、同 id 更新原位
- [ ] **Step 2: 跑测试确认失败**——同 Task 12 Step 2,Expected: FAIL
- [ ] **Step 3: 实现四接线**(⚙ 与导入钮放窗口标题栏右侧,同 mockup)
- [ ] **Step 4: 跑测试确认通过**——`npx vitest run`,Expected: 全 PASS
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): 剪切板窗口实时刷新/捕获开关/导入钮/热键唤起"`

### Task 15: 版本 1.6.0 + 冒烟清单

**Files:**
- Modify: `ui/package.json`、`ui/src-tauri/tauri.conf.json`、`ui/src-tauri/Cargo.toml`(1.5.0→1.6.0;android `app/build.gradle.kts` 与 ios `project.yml` 按 `docs/release-checklist.md` 版本联动口径对齐)
- Create: `docs/smoke-v4p2.md`(镜像 smoke-v4p1.md 结构,验收线 9 项逐条展开成实机步骤:A/B 双 PC 直连+中继各一轮)

- [ ] **Step 1: 四/五处版本文件翻 1.6.0**
- [ ] **Step 2: 写 smoke-v4p2.md**——含验收线 1-9 对应操作与预期、Alt+Shift+V 热键、Explorer 粘贴等待体感记录栏
- [ ] **Step 3: Commit**——`git commit -m "chore(v4p2): 版本 1.6.0 + 冒烟清单 smoke-v4p2"`

### Task 16: 全量回归收口

- [ ] **Step 1: Rust 全量**——`cargo test --workspace`(含 proto/daemon/core 新旧全部测试面)
- [ ] **Step 2: UI**——`cd ui && npm test && npm run build`
- [ ] **Step 3: 静态面**——`cargo clippy --workspace` + `cargo fmt --check`(按仓库既有 lint 纪律;若有既存告警不改面)
- [ ] **Step 4: 跨平台编译门**——android/ios 目标 check 零新依赖进图(既有 CI 面同款;cfg 门下 clipboard 纯逻辑编译通过)
- [ ] **Step 5: Commit(若有修补)+ 推分支开 PR**——PR 描述引 spec 与 smoke 清单;CI 六绿后交用户实机(冒烟过 spec §8 验收线)

---

## 执行注

- Task 3 与 Task 4 循环引用处理:store 的轮换调 merge::rotate——实现次序允许 Task 3 先以最小桩通过、Task 4 落地后 store 测试自动升级为真合并语义(Task 4 Step 1 测试里含一条「经 store.upsert 的双源合并」回归)
- Task 9 的 FFI 面在 CI 无桌面会话风险:所有真 Win32 调用只在泵线程,测试只测抽离纯函数(托盘/notify 同先例);实机验证归 Task 15 冒烟
- 双 daemon e2e 模板抄 `crates/daemon/tests/ctrl_e2e.rs:314` 起的 spawn_test_server 用法
- UI 窗口先例抄 `ui/src-tauri/src/popout.rs`(WebviewWindowBuilder)与 `lib.rs` 的 OPEN_UPDATE_REQUESTED/--update-page 全套
