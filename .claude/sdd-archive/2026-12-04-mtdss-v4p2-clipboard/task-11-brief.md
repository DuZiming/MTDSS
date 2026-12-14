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

