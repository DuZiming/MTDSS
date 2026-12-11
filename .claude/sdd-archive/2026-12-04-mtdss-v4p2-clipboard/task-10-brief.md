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

