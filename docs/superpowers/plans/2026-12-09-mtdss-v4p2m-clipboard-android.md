# V4-2m 超级剪切板移动端(安卓先行)实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 安卓端超级剪切板全链:应用内悬浮球入口 + 两页剪切板(当前翻卡/历史)+ 文字捕获 + 同步写回 + 卡片主钮矩阵(文字/位图/文件)。

**Architecture:** 引擎面零 proto 改动,新增一个 IPC-only RPC(`clipboard.capture_text`);安卓 App 作既有 IPC 客户端消费已存在的 clipboard.* RPC;悬浮球为 Compose 壳内 overlay(不申请系统权限);剪贴板读写全部走平台 API(ClipboardManager / MediaStore / FileProvider),前台约束。

**Tech Stack:** Kotlin + Compose(既有壳);Rust daemon(共享工作区,安卓经 libmtdssd 内嵌);JVM 单测 + cargo 测试双面。

**Spec:** `docs/superpowers/specs/2026-12-09-mtdss-v4p2m-clipboard-mobile.md`(裁定记录 §0 为最高依据)

## Global Constraints

- 入口=**应用内悬浮球**,不申请 `SYSTEM_ALERT_WINDOW`(spec §0#1)
- 悬浮球菜单=工具集合,剪切板是第一个工具位,**底栏四标签不动**(§0#2)
- 卡片主钮矩阵(§0#4):文字=「确定」写系统剪贴板(**必做**);位图=「复制」尽力+「保存到相册」,剪贴板写图受阻则**降级只留保存**;文件=「保存」走既有 download 落收件箱
- 捕获=前台读系统剪贴板,**仅文字 v1**(§0#5);同步写回=前台期间自动写(§0#6),文件不写(toast 指引)
- echo 抑制:同步写入的条目 id 记表,前台读同 id 跳过(spec §3)
- 引擎零 proto 改动;旧移动端(1.4.x)收 push=缺 body 跳过(既有)
- 历史帽 200 条随引擎生效,移动端不另设帽

## Review Focus

1. **echo 回环**:同步写回刚写入 → 用户切走又切回 → 前台读捕获同 id 必须跳过(否则每次切回产生重复入库)→ Task 7 钉
2. **空/非文字剪贴板**:前台读遇到 URI-only/空剪贴板/超帽(>1MiB)必须静默跳过,不崩不弹错 → Task 7 钉
3. **位图写剪贴板 MIUI 兼容**:ClipData URI+FileProvider 在目标 App 不认时静默降级(只留保存钮),不假成功 → Task 6 钉(能力探测)
4. **捕获 RPC 幂等**:同文本重复 capture_text(每次 onResume)→ 同 id 折叠单条、last_copied 不翻(与桌面 capture 同口径)→ Task 1 钉
5. **同步写回的 kind 分叉**:文件条目到达**不得**触碰系统剪贴板(写脏用户现行剪贴板);位图降级时不写+toast → Task 8 钉

---

### Task 1: daemon RPC `clipboard.capture_text`

**Files:**
- Modify: `crates/daemon/src/api.rs`(路由臂 + 处理函数)
- Test: `crates/daemon/tests/clipboard_api_e2e.rs`

**Interfaces:**
- Produces: RPC `clipboard.capture_text {text}` → `{ok:true}`(Kotlin Task 2 消费;引擎入库链 = text_entry_id + TEXT_CAPTURE_CAP 帽 + upsert + clip_notify_changed)

- [ ] **Step 1: 失败测试(e2e)**

`clipboard_api_e2e.rs` 追加 `capture_text_ingests_and_broadcasts`:注入无关旧条 → call `clipboard.capture_text {"text":"移动端捕获"}` → `{ok:true}` → `clipboard.list {tab:"current"}` 顶部出现该条(id=sha256(text) 口径,kind=text);`event.clipboard_changed` ids=[该 id];**幂等**:同 text 再 capture 一次 → 条目数不变、事件照发(镜像桌面 capture 语义);空串 → `-32602`;超 1MiB → 业务错(帽口径)。

- [ ] **Step 2: 跑测试确认红**

Run: `cargo test -p mtdss-daemon --test clipboard_api_e2e -- capture_text`
Expected: FAIL(方法不存在,code -32601)

- [ ] **Step 3: 实现(api.rs)**

路由臂 + 处理函数:need_str(text)→ 帽检(`crate::clipboard::TEXT_CAPTURE_CAP`,超帽业务错)→ `build_text_entry` 形(镜像 clipwin 捕获装配:id/chars/text)→ `store.upsert` → `clip_notify_changed(state, &id, ClipChangeOrigin::LocalCapture)`。注意**不带 windows 依赖**(纯 store/通知面,任何平台可跑)。

- [ ] **Step 4: 跑测试确认绿 + 全量回归**

Run: `cargo test -p mtdss-daemon --test clipboard_api_e2e` → 全绿;`cargo clippy -p mtdss-daemon --all-targets` → 0 警告;WSL check(见记忆:MSYS_NO_PATHCONV=1 wsl …cargo check)。

- [ ] **Step 5: Commit**

`feat(v4p2m): clipboard.capture_text RPC(移动端前台捕获入库面)`

### Task 2: Kotlin 契约面(模型/解析/客户端方法 + capture_text golden)

**Files:**
- Modify: `android/app/src/main/java/com/mtdss/android/ipc/Contract.kt`(Ops 常量)
- Create: `android/app/src/main/java/com/mtdss/android/clipboard/ClipboardModels.kt`(模型 + JVal 解析)
- Modify: `android/app/src/main/java/com/mtdss/android/ipc/IpcClient.kt`(八方法)
- Create: `crates/ipc/contract/clipboard.capture_text.req.json` / `.resp.json`
- Modify: `android/app/src/test/java/com/mtdss/android/ipc/ContractGoldenTest.kt`(notPortedForms + capture_text)
- Test: `android/app/src/test/java/com/mtdss/android/clipboard/ClipboardModelsTest.kt`

**Interfaces:**
- Consumes: Task 1 的 RPC 名;既有 `IpcClient.call(Op, JVal.Obj, parse)`
- Produces(后续任务全依赖):

```kotlin
// ClipboardModels.kt
sealed interface ClipKind { val label: String }  // Text(chars) / Files(count) / Image
data class ClipFile(val name: String, val size: Long, val path: String?, val isDir: Boolean)
data class ClipEntry(
    val id: String, val kind: ClipKind, val text: String?, val textTruncated: Boolean,
    val files: List<ClipFile>, val totalSize: Long, val truncatedTotal: Int?,
    val originDevice: String, val lastCopiedMs: Long, val thumbsN: Int,
)
data class ClipPage(val entries: List<ClipEntry>, val total: Long)
// IpcClient.kt
suspend fun clipList(tab: String, filter: String, q: String, offset: Long, limit: Long): Result<ClipPage>
suspend fun clipGet(id: String): Result<String>            // 全文(text)
suspend fun clipThumb(id: String, index: Int): Result<ByteArray?>  // jpeg 原样;缺席 null
suspend fun clipDelete(id: String): Result<Unit>
suspend fun clipMakeNewest(id: String): Result<Unit>
suspend fun clipSyncGet(): Result<Boolean>
suspend fun clipSyncSet(enabled: Boolean): Result<Unit>
suspend fun clipCaptureText(text: String): Result<Unit>
```

- [ ] **Step 1: 失败测试(解析矩阵)**

`ClipboardModelsTest.kt`:golden JSON 样本(文字/文件含 path+is_dir/位图/截断)→ parse 断言逐字段;畸形缺键容错口径(与 Contract.kt 既有 parse 同风格:缺席=默认)。

- [ ] **Step 2: 红确认** `./gradlew :app:testDebugUnitTest --tests '*ClipboardModelsTest'`(红:文件不存在)

- [ ] **Step 3: 实现**(模型/解析/八方法;`clipThumb` 走既有二进制 RPC 面先例——查 `previewOpen` 同款 Base64/字节通道,与 PC clipboardwire.ts 的 jpeg_b64 对齐)

- [ ] **Step 4: golden 双件 + Kotlin 契约登记**

`clipboard.capture_text.req.json`(`{"jsonrpc":"2.0","id":1,"method":"clipboard.capture_text","params":{"text":"契约样本"}}` 键序与既有 golden 同炉)+ resp `{"ok":true}`;ContractGoldenTest notPortedForms 加 `"clipboard.capture_text"`。

- [ ] **Step 5: 绿确认** gradlew JVM 全绿 + `cargo test -p mtdss-daemon --test contract_golden`(孤儿防护过)

- [ ] **Step 6: Commit** `feat(v4p2m): Kotlin 剪切板契约面(模型/解析/八 RPC 方法/capture_text golden)`

### Task 3: 悬浮球(工具集合入口)

**Files:**
- Create: `android/app/src/main/java/com/mtdss/android/ui/tools/FloatingToolBall.kt`
- Create: `android/app/src/main/java/com/mtdss/android/ui/tools/BallGeometry.kt`(纯函数)
- Modify: `android/app/src/main/java/com/mtdss/android/ui/tabs/AppTabView.kt`(壳内挂载)
- Test: `android/app/src/test/java/com/mtdss/android/ui/tools/BallGeometryTest.kt`

**Interfaces:**
- Produces: `@Composable FloatingToolBall(menu: List<ToolSpec>, onTool: (ToolSpec) -> Unit, enabled: Boolean)`;`data class ToolSpec(val key: String, @DrawableRes val glyph: Int, val label: String)`;`BallGeometry.snapEdge(x: Float, w: Float): Float`(吸边)与 `hitMenu(cx, cy, tapX, tapY): Int?`(扇形命中)纯函数

- [ ] **Step 1: 失败测试** BallGeometry:snapEdge(边界两侧吸附/拖到中线归属)、hitMenu(环形区命中/中心不命中)
- [ ] **Step 2: 红** — gradlew 该测试类
- [ ] **Step 3: 实现** — 半透明圆点(~48dp)拖动(pointerInput detectDragGestures)+ 松手 snapEdge + 点击展开环形菜单(Crossfade/AnimatedVisibility)+ 菜单项点击回调并收起;位置 SharedPreferences 持久(`tools_ball_pos`);`enabled=false` 整体隐藏(设置开关,Task 8 接线)
- [ ] **Step 4: AppTabView 挂载** — Box 顶层叠加(在 CapsuleNavBar 同 Box);菜单项首枚=「剪切板」(key `"clipboard"`)回调 → 由 Task 4 接导航;输入法弹起避让(`imePadding` 或键盘可见时隐藏,实机定,默认 imePadding)
- [ ] **Step 5: 绿 + 手动构建** `./gradlew :app:assembleDebug` 过
- [ ] **Step 6: Commit** `feat(v4p2m): 应用内悬浮球工具入口(拖动/吸边/环形菜单/位置持久)`

### Task 4: 剪切板页骨架 + 当前页(翻卡)

**Files:**
- Create: `android/app/src/main/java/com/mtdss/android/ui/clipboard/ClipboardScreen.kt`
- Create: `android/app/src/main/java/com/mtdss/android/ui/clipboard/ClipboardViewModel.kt`
- Create: `android/app/src/main/java/com/mtdss/android/ui/clipboard/ClipCards.kt`(卡面)
- Modify: `android/app/src/main/java/com/mtdss/android/ui/tabs/AppTabView.kt`(球回调开页)

**Interfaces:**
- Consumes: Task 2 全部方法;Task 3 `onTool("clipboard")`
- Produces: `@Composable ClipboardScreen(onClose: () -> Unit)`;VM 暴露 `StateFlow<ClipUi>`(entries/devices/flip/loading);`ClipUi` 内含 `fun topCard(): ClipEntry?`

- [ ] **Step 1: VM 测试(JVM)** — 用假 IpcClient(既有 fake 先例:`FakeDaemon`/接口注入,查 BrowseViewModel 测试同款):list("current") → currentCards 投影(每 last_device 最新一张,按 last_copied 排序——镜像 PC clipboardui.currentCards 纯函数,写在 `clipboard/ClipProject.kt` 并单测:**单设备/多设备/置顶后成员不变**)、翻面 wrap、翻面不改写剪贴板
- [ ] **Step 2: 红 → 实现 VM + 投影纯函数 → 绿**
- [ ] **Step 3: UI** — 顶栏(‹ + 标题 + ⚙ 设置位留 Task 8)+ 页签(当前/历史,历史位 Task 5 填);当前页:方形卡(pager 竖向 `VerticalPager` 或自管 offset+fling,循环 wrap)+ 上滑翻面;卡面=设备行(点色/名/时间)+ kind chip + 正文三分支(文字 6 行预览/文件摘要+四缩略格/位图居中 `clipThumb(id,0)` AsyncImage contain)
- [ ] **Step 4: 构建过 + Commit** `feat(v4p2m): 剪切板页骨架+当前页翻卡(投影纯函数+VM+UI)`

### Task 5: 历史页

**Files:**
- Create: `android/app/src/main/java/com/mtdss/android/ui/clipboard/ClipHistory.kt`
- Modify: `ClipboardViewModel.kt`(历史态:过滤/q/分页续载)

- [ ] **Step 1: VM 测试** — 过滤(all/text/files/image)+ q 子串 + 分页(offset 续载拼接、total 口径)+ 按天分组纯函数(今天/昨天/yyyy-MM-dd,`ClipProject.kt`)
- [ ] **Step 2: 红 → 实现 → 绿**
- [ ] **Step 3: UI** — 过滤 chips + 搜索框 + 分组粘头 LazyColumn + 行(kind 图标/摘要/设备时间)+ 展开(文字全文 `clipGet` 缓存/文件清单+缩略/位图渲染)+ 左滑删除(`clipDelete`,SwipeToDismissBox 先例查传输行)+ 上滑续载
- [ ] **Step 4: 构建过 + Commit** `feat(v4p2m): 剪切板历史页(过滤/搜索/分组/展开/左滑删/续载)`

### Task 6: 卡片主钮矩阵(写剪贴板/相册/落盘)

**Files:**
- Create: `android/app/src/main/java/com/mtdss/android/clipboard/ClipActions.kt`
- Create: `android/app/src/main/java/com/mtdss/android/clipboard/ClipboardWriter.kt`
- Modify: `AndroidManifest.xml`(FileProvider 声明,若工程未备)+ `res/xml/clip_share_paths.xml`
- Test: `android/app/src/test/java/com/mtdss/android/clipboard/ClipActionsTest.kt`

**Interfaces:**
- Produces: `ClipActions`(纯决策:`mainButtons(kind, canCopyImage): List<ClipButton>`);`ClipboardWriter`(平台面):

```kotlin
object ClipboardWriter {
    fun writeText(context: Context, text: String): Boolean
    suspend fun writeImage(context: Context, jpeg: ByteArray): Boolean  // 失败=降级面
    fun saveToGallery(context: Context, jpeg: ByteArray): Result<Uri>   // MediaStore
}
```

- [ ] **Step 1: 失败测试** — ClipActions 决策矩阵:文字→[确定];位图 canCopyImage=true→[复制,保存]、false→[保存];文件→[保存]
- [ ] **Step 2: 红 → 决策实现 → 绿**
- [ ] **Step 3: ClipboardWriter** — writeText=`ClipboardManager.setPrimaryClip`;writeImage=解码 jpeg→临时文件(cache/clip)+FileProvider URI→`ClipData.newUri`;saveToGallery=MediaStore `RELATIVE_PATH=Pictures/Synshu`(先例:收件箱 MediaStore 写入)
- [ ] **Step 4: 接线卡面** — 文字「确定」→writeText+toast;位图「复制」→`clipThumb`→writeImage,失败 toast 并按降级口径只留保存;「保存」→saveToGallery+toast;文件「保存」→`transfer.start {kind:download, files, to:源设备, dir:"inbox"}`(镜像 PC 下载到收件箱口径;进度=传输列表既有行,卡面只显「已开始」toast)
- [ ] **Step 5: 构建过 + Commit** `feat(v4p2m): 卡片主钮矩阵(文字写板/位图复制+相册/文件落盘)`

### Task 7: 前台捕获(仅文字)+ echo 抑制

**Files:**
- Create: `android/app/src/main/java/com/mtdss/android/clipboard/ForegroundCapture.kt`
- Modify: `android/app/src/main/java/com/mtdss/android/ui/AppNav.kt`(生命周期钩子)
- Test: `android/app/src/test/java/com/mtdss/android/clipboard/ForegroundCaptureTest.kt`

**Interfaces:**
- Produces: `ForegroundCapture`(`DefaultLifecycleObserver`):`onResume → readOnce()`;内部 `CaptureGate`(纯函数对象,单测面):`fun shouldCapture(current: String?, lastId: String?, echoIds: Set<String>, idOf: (String)->String, cap: Int): String?`(null=跳过)与 `fun noteEcho(id)`/`fun trim()`(echo 表 ≤32 条环形)

- [ ] **Step 1: 失败测试** — CaptureGate:同 id 幂等跳过;echo 命中跳过;空/超帽(>1MiB 字节)→null;新文本→透传
- [ ] **Step 2: 红 → 纯函数实现 → 绿**
- [ ] **Step 3: 平台接线** — onResume:读 primaryClip(text coerce;URI-only → null)→ gate → `clipCaptureText`(fire-and-forget,失败静默);AppNav 挂 observer(登录态才读)
- [ ] **Step 4: 构建过 + Commit** `feat(v4p2m): 前台文字捕获+echo 抑制门(onResume 读一次)`

### Task 8: 同步写回(前台自动写系统剪贴板)+ 设置开关

**Files:**
- Create: `android/app/src/main/java/com/mtdss/android/clipboard/SyncToSystem.kt`
- Modify: `ClipboardScreen.kt`(⚙ 设置面)、`ClipboardViewModel.kt`
- Test: `android/app/src/test/java/com/mtdss/android/clipboard/SyncToSystemTest.kt`

**Interfaces:**
- Consumes: Task 6 `ClipboardWriter`;Task 7 `CaptureGate.noteEcho`;事件 `EVENT_CLIPBOARD_CHANGED`(Contract 已有)
- Produces: `SyncToSystem.apply(entry: ClipEntry, foreground: Boolean, canCopyImage: Boolean): Action`(纯决策:文字→WriteText;位图→WriteImage 尽力/降级 Toast;文件→ToastOnly;非前台→None)

- [ ] **Step 1: 失败测试** — 决策矩阵(前台/后台 × 三 kind × 位图降级)
- [ ] **Step 2: 红 → 决策 → 绿**
- [ ] **Step 3: 接线** — VM 订阅 clipboard_changed → 拉 current 首条 → SyncToSystem 分派;写成功 `noteEcho(id)`;⚙ 设置面:`clipSyncGet/Set` 开关(镜像 PC「自动同步到系统剪切板」文案)+ 悬浮球显隐开关(写 SharedPreferences,喂 Task 3 `enabled`)
- [ ] **Step 4: 构建过 + Commit** `feat(v4p2m): 同步写回(前台自动写系统剪贴板)+设置开关`

### Task 9: 引擎随包 + 工程面收口

**Files:**
- Modify: `android/app/build.gradle.kts`(若 versionCode/Name 需翻)
- 引擎重编:`cargo ndk -t arm64-v8a -P 29 -- build -p mtdss-daemon --release`(记忆口径,大写 -P)+ jniLibs 换血

- [ ] **Step 1: 引擎重编入包**(含 Task 1 RPC + proto 19-21 消息面;对 1.4.x 旧端互通零干扰由既有缺 body 跳过保障)
- [ ] **Step 2: assembleDebug + gradlew 全测**;冒烟自检清单落 `docs/smoke-v4p2m.md`(按 spec §7 七条验收线展开,双机 PC+MIX3)
- [ ] **Step 3: Commit** `chore(v4p2m): 引擎随包+冒烟清单`

### Task 10: 实机场(MIX3)

- [ ] 装 debug 包 → 跑 smoke-v4p2m 七条验收线(PC 对端用最新 R5c 包);发现即修(预期返工轮:悬浮球手感/键盘避让/位图写板 MIUI 兼容/FileProvider 目标 App 兼容)
- [ ] 用户验收后:iOS 同形跟进波另开(spec §0#7;本波不涉)

---

## 执行方式

上一波(V4-2 PC)用户已选 subagent-driven;本波同法执行(默认沿用,用户可改)。
