# Task 15 报告:版本 1.6.0 + 冒烟清单(+ carried UI fix)

日期:2026-12-05 | 分支:v4p2(worktree)| 基线:2851df2

## 结论

全部完成。两个 commit,测试/构建/检查全绿。

## Commits

1. **b03ec1c** `fix(v4p2): 窗口 focus+30s 空闲驱动 refreshKey——远端删除有界收敛`
   - `ui/src/clipboard/ClipboardWindow.tsx`(+41/-3):
     - 新增 `refreshKey` state + `REFRESH_IDLE_MS = 30000` 常量
     - 驱动 effect 三路:`window focus`(后台→前台)、`visibilitychange` 回到
       visible(hidden→visible 计一次)、30s 恒定档 `setInterval`(tick 内查
       `document.visibilityState === "visible"`,不可见不翻;不重置计时=稳态节拍,
       按任务指令)
     - `refreshKey` 传给 **两个**页面(CurrentPage/HistoryPage 均已有 refreshKey
       prop → `useEffect([reload, refreshKey])` 整拉路径,Task 12/13 既有)
     - 卸载全清:两个 listener + interval
     - 无 event-id 混合方案(按控制器裁定排除)
     - 模块头注释与渲染点注释同步更新(Task 15 语义:daemon 无删除事件,增量
       mergeIncoming 只进不删,本节拍=唯一收敛兜底)
2. **8be9f2e** `chore(v4p2): 版本 1.6.0 + 冒烟清单 smoke-v4p2`(15 files,+317/-29)

## Part B:版本联动口径(实际执行,与任务指令差异说明)

`docs/release-checklist.md` **没有**「版本联动口径」章节(全文件核实)。权威口径取
既有纪律:`docs/runbook-1.1.0.md:267` 扫描清单 + v3p6/v4p1 plan 既有执行
(「四处版本文件+lock×2+golden REGEN+Kotlin 断言×5+android versionCode」)——
**全平台一起动**。据此 bump 面(全 1.5.0→1.6.0):

| 面 | 文件 | 备注 |
|---|---|---|
| 四处版本文件 | 根 `Cargo.toml`、`ui/package.json`、`ui/src-tauri/tauri.conf.json`、`ui/src-tauri/Cargo.toml` | release.yml 四方一致性闸全过(1.6.0) |
| Cargo.lock ×2 | 根 + `ui/src-tauri/`(各自 `cargo check` 再生) | 根 9 行(工作区成员);ui 包条目 1.6.0 |
| golden | `crates/ipc/contract/hello.resp.json` | **REGEN=1 正规再生**(非手改),普通模式复跑零漂绿(仅 version 行) |
| Kotlin 断言 ×5 | `IpcClientTest.kt`×4 + `ContractGoldenTest.kt`×1 | |
| Swift 断言 ×3 | `IpcClientTests.swift`×2 + `ContractGoldenTests.swift`×1 | |
| android | `app/build.gradle.kts` versionCode **7→8** + versionName | 沿既有 vc 递增模式 |
| ios | `app/project.yml` MARKETING_VERSION | Info.plist 两侧引用该 build setting,无独立串 |
| npm lock | `ui/package-lock.json` ×2 处 | |

- `[patch]` 段:`ui/src-tauri/Cargo.toml` 无此段 → 无事可做
- 任务指令只列三处 UI 文件 + android/ios「IF checklist 说全平台一起」——checklist
  没说(没该节),按 runbook 既有口径全平台一起动(根 Cargo.toml=daemon 版本必须
  同步,否则 golden/CI 版本断言全红)。全仓 grep 复核:**活代码/配置零 1.5.0 残留**
  (docs 历史手册的 1.5.0 为史实记录,有意不动)。

## Part C:docs/smoke-v4p2.md(新建,镜像 smoke-v4p1 结构)

- 头注配套 spec §2-§5/§8 + plan T15;风格、前置 blockquote、§0 能力边界表(T1-T16
  逐行+非目标 ⏸)、§1 环境表+**观察口径指纹表**(daemon tracing 22 条实录:
  捕获入库/确认写臂/监听挂摘/延迟渲染拉取开始/渲染空表/看门狗/对账一致/旧端解除/
  轮换退役/墓碑清扫/热键注册失败等,均 grep 自 crates/daemon/clipwin.rs 与
  clipboard/{sync,render,store,capture}.rs 实际行文)、§2 清单、§3 排查速查、
  §4 记录格式——五段结构同 v4p1
- **验收线九条逐一展开**(双 PC 实操步骤+预期+日志主证):§A=线1(文字主链,
  **直连+中继各一轮**;含真机验证点①SetText→记事本可粘)、§B=线2(文件卡→确定→
  Explorer 粘贴;含**真机验证点②**:`延迟渲染拉取开始(下载作业已建)` 行只在
  WM_RENDERFORMAT 到达后发=投递面直接主证)、§C=线2b(多跳 origin 不可变+>64
  截断「已收录 64/共 N」)、§D=线3(in-Synshu Ctrl+C 转正)、§E=线4(离线补齐+
  新设备全量)、§F=线5(**跨端删除:在线即时+离线/空闲窗 30s 有界收敛=T15 fix
  消费**;轮换=自动化锚+观察注记)、§G=线6(**G1 首启默认 OFF 无提示须最先验**
  ——前置节明确排序;G2 OFF 远端照进/G3 导入钮/G4 ⚙ 翻转持久)、§H=线7(置顶
  不重复+**恰 1 MiB 收/1 MiB+1 丢**边界,构造法给出)、§I=线8(移动端 1.5.x 干扰
  面,可选降级记档)、§J=线9(自动化归档位)、§K=Alt+Shift+V **四场景**(热/主窗
  缺席自听/冷启拉起)+Esc 两段式
- **Explorer 粘贴等待体感记录栏**(§B3):三档(远端小图组/≥100MB 大文件/中继轮)
  直连+中继,§4 留必填空栏
- 前置节:双 PC 同账号、daemon+UI 运行、`--log-file`+`RUST_LOG=debug`、
  `MTDSS_TEST_*` 泄漏警告、素材清单(含 1 MiB 边界件/70 文件组)、差网场
- headline 判级:A1+B2+F1

## 验证(全绿)

- `npm test`(ui):**821/821** ✓
- `npm run build`(vite+tsc):✓(chunk 大小警告=既有)
- `cargo check -p mtdss-daemon`:✓(unused_imports warn=既有,非本次引入;未改任何 Rust)
- `cargo check --manifest-path ui/src-tauri/Cargo.toml`:✓(=CI ui job 同命令)
- golden:`REGEN=1` 再生→普通模式复跑 **零漂绿**(19.46s,仅 hello.resp.json version 行)
- 全仓 1.5.0 残留 grep:零(活代码面)

## 遗留/关注点

- `ui/previewer/src/pdf-worker-vendor.mjs` 存在**先于本任务**的未暂存改动(内容为空
  diff,LF/CRLF 行尾噪声)——未触碰、未纳入提交,留现场原样。
- Kotlin/Swift 断言与 gradle/project.yml 的 bump 在本机**未跑** gradlew/swift 测试
  (无 Android SDK/Mac 环境;沿既有 CI 面覆盖,断言改法与 v4p1 T26 逐字同型,均为
  字符串替换,CI 对应 job 会核对)。
- smoke §F2 轮换为自动化锚+实机注记(1000 条实机构造成本高,spec 线5 自标「测试锚」);
  §I 依赖可选的 1.5.x 移动端,缺席即降级记档——手册已写明降级口径。
- 任务指令与实际的两处偏差已在上文说明:①checklist 无版本联动节(按 runbook 口径);
  ②四处版本文件含根 Cargo.toml(指令未列但纪律必含)。

## 自查清单

- [x] refreshKey 三路驱动(focus/visibility/30s-visible-cadence),卸载全清,无混合方案
- [x] 版本文件一致(四方 1.6.0;零残留);checklist 口径核实并按既有纪律执行、已记录
- [x] smoke-v4p2.md 覆盖验收线 9 条+热键四场景+体感记录栏+真机验证点①②+OFF 组/
      导入钮/1MiB 边界/>64 截断/移动端干扰,结构同 v4p1
- [x] npm test + build + cargo check×2 + golden REGEN/复跑 全绿
