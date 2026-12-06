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

