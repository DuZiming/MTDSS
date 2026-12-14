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

