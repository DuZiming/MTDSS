# Task 14 Report: 事件实时刷新+⚙ 开关+导入钮+热键唤起接线

**Status**: complete · **Commit**: `2851df2` (`feat(v4p2): 剪切板窗口实时刷新/捕获开关/导入钮/热键唤起`,6 files,+550/−29) · **Branch**: v4p2

## TDD 面

- **Step 1-2(红)**: `mergeIncoming` 8 例先写进 `clipboardui.test.ts`,`npx vitest run src/lib/clipboardui.test.ts` → **8 failed**(函数未导出)。
- **Step 4(绿)**: 实现后同命令 **36/36 PASS**;`npm test` → **69 files / 821 tests 全绿**;`npm run build` 绿(tsc+vite+wasm,clipboard 入口产出);`npx tsc --noEmit` 干净。

## 1. mergeIncoming(clipboardui.ts,纯函数)

`mergeIncoming(oldList, incoming): WireEntry[]` — 新 id 按入流序**前置**;既有 id **原位更新**(位置取旧表,整对象置换为入流条,旧条对象不被覆写);入流缺席的旧条**保序不动**;返回新数组,两入参与其元素零改写。入流内重复 id(防御)去重前置一次:位置首见、字段末见胜。8 例单测钉死:前置序/原位更新/缺席保序/纯度/空入流/空旧表/双空/入流重复。缺席≠已删(首页增量覆盖不到深处分页)——远端墓碑可见化走既有整拉路,注释与钉面注明。

## 2. 实时刷新(ClipboardWindow → mergeTick → 两页)

- 窗订阅 `onClipboardChanged` → **ClipChangedCoalescer**(尾沿去抖)翻 `mergeTick`;连发(批量记条/对端 push)收敛为一轮拉取。**窗长裁定**:用 wire 侧 `CLIP_CHANGED_QUIET_MS`(120ms,带单测的专用合并器)而非任务文本的 ~500ms——「连发=一轮」意图一致、上界延迟更低(实时性优先),模块注已记,调窗长只动该常量。
- 两页签互斥渲染,只活动页收 `mergeTick`(换签重挂自整拉,无陈旧态)。页面以挂载时刻节拍为判位初值(不追旧拍)。
- **当前页**: 拉 `listClipboard("current")` → `mergeIncoming` 并入 → `currentCards` 同一管道复原投影(useMemo);翻面索引不动(新卡前置=最新在顶);devices 快照顺带刷(失败不覆盖既有);失败静默保旧。
- **历史页**: 以**当前 q** 拉首页 `mergeIncoming` 并入——不整拉、不回顶、不收展开(expandedId 按 id);total 重读自拉取页(footer 计数随真);头插楔子的解=新条前置立即可见,位置游标(原始页长)语义天然容忍头插(T13 注)。**与整拉/续载共闸**(busyRef/seqRef):在途时不消耗节拍也不发请求,在途落地后 effect 重跑照并,事件不丢;合并自身持闸挡续载;过期回应丢弃。setEntries 函数式,与删除/续载并发安全。

## 3. ⚙ 自动捕获开关(标题栏弹层)

点 ⚙ 弹小卡(absolute 右挂,menu 面)——「自动捕获」+ 内联复刻 `.settings-switch` 胶囊开关(壳不引 App.css,零字面色全走令牌)+ 题注「关闭时仅停本机自动捕获,接收不受影响」。开层 `captureGet` 读 daemon 权威值(默认**不预设**,读取中灰显);翻转乐观更新败回滚+层内错误行;busy 在途禁点。收层三路:外点(mousedown,⚙ 钮豁免防「先收后开」)/Esc(**两段式:先收弹层再按才关窗**)/再点 ⚙。

## 4. 「导入系统剪切板」钮(标题栏,常驻)

`importClipboard()` → daemon CaptureNow 泵线程读现行剪切板→入 store→**变更才**广播(同内容 hash 去重不发)→事件→合并器→mergeTick 回流上屏。**反馈启发式(文档面)**: 发钮后 2s 反馈窗内见事件=「已导入」(标题栏短驻小字 2.5s 自清,ok 绿/muted 灰/err 红);窗满未见=「剪切板无新内容」;RPC 失败=「导入失败」。窗内禁点防重入。CaptureNow 不问捕获开关(daemon 钉死「手动导入无视开关」)——无双重捕获面,Rust 侧已核(clipwin.rs dispatch_cmd / api.rs clipboard_import)。

## 5. 热键唤起(核,零新码)

全链在位逐一核实:daemon `clipwin.rs:358` 注册 Alt+Shift+V → `:890` spawn `ui.exe --clipboard-page` → `lib.rs:64/87` 取路由标记+单实例回调 emit `daemon://open-clipboard` → 主窗监听(App.tsx:914,T11)+ **剪切板窗自听在位未动**(ClipboardWindow 两段 useEffect,T12)→ capabilities default.json windows 含 "clipboard"。无缺口。

## 已知代价(注释在册,非缺陷)

- 远端删除不做活体摘除(mergeIncoming 缺席保序的固有面;本窗删除走本地摘行,远端墓碑经换签/换 q/确 定整拉可见化)。
- 远端确 定(条目翻新置顶)在已载列表中**原位**更新字段不挪位——无滚动跳位优先,下次整拉归位。
- 导入反馈 2s 窗内恰有无关 push 也会兑「已导入」(启发式,已文档化)。
- 历史页 q 非空时合并只并匹配 q 的新条(daemon 侧搜语义,正确面)。

## 工作树注

`ui/previewer/src/pdf-worker-vendor.mjs` 的 modified 是 `npm run build` 触发的 CRLF 幻影(`core.autocrlf=true`,内容零差,`git -c core.autocrlf=false diff` 空)——未入提交。
