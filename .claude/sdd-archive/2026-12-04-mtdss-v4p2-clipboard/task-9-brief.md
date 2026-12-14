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

