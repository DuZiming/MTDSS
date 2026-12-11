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

