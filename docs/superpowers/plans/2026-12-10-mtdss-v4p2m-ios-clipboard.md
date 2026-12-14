# V4-2m-iOS 超级剪切板(SwiftUI)实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task.

**Goal:** iOS 端超级剪切板全链(SwiftUI):悬浮球入口 + 两页剪切板 + 卡片主钮矩阵 + 前台捕获 + 同步写回 + TestFlight。

**Architecture:** 引擎面零改动(内嵌 mtdssd 已含全部 V4-2m Rust 代码);Swift IPC 客户端消费既有 clipboard.* RPC + capture_text;UI 为 SwiftUI;剪贴板读写走 UIPasteboard(读:scenePhase active + 系统弹「允许粘贴」;写:前台直写);相册走 PHPhotoLibrary。安卓波(fef5f54..dfefa99)为参考实现。

**Tech Stack:** Swift 6 / SwiftUI;内嵌 libmtdssd(Rust);xcodebuild via Mac mini SSH。

**Spec:** `docs/superpowers/specs/2026-12-09-mtdss-v4p2m-clipboard-mobile.md`(§0 七裁定为最高依据;安卓波 R6-R6l 现场迭代视为 spec 增补)

## Global Constraints

- 入口=应用内悬浮球(可拖动/吸边/点击展开**居中环形**工具盘;菜单开=球原位隐身)
- 剪切板页=完整两页:当前(方形卡叠堆/上滑翻面/循环)+ 历史(过滤/搜索/按天分组可折叠/展开/删除)
- 卡片主钮矩阵:文字=「复制」写 UIPasteboard.general.string;位图=「复制」(UIPasteboard setImage)+「保存到相册」(PHPhotoLibrary);文件=「保存」下载到收件箱
- 前台捕获=scenePhase .active 读一次 UIPasteboard(仅文字;iOS 16+ 系统弹「允许粘贴」)
- 同步写回=App 前台期间,远端复制自动写 UIPasteboard
- echo 抑制=写入后记条目 id,前台读同 id 跳过
- 左滑=定宽揭示删除钮停驻,点钮确认;展开态禁左滑;点他行收当前揭示
- 设置双开关进主设置页(自动发送=捕获;自动接收=同步写回)
- 最新卡 NEW 标识(点变 accent + NEW 跟随设备名,PC 同位)
- TestFlight 上传凭据=MTDSS_ASC_PASSWORD(App 专用密码,用户 2026-12-10 授权)

## Review Focus

1. **UIPasteboard 竞态**:scenePhase .active 边缘读板可能返回旧值(系统焦点时序)——800ms 重试同款
2. **UIImage 内存**:位图条目 thumbs JPEG 解码为 UIImage 的内存面(大图 cap 1280px 已在引擎侧)
3. **PHPhotoLibrary 权限**:保存到相册需 .addOnly 权限请求(拒绝→toast 指路)
4. **scenePhase vs UIApplication**:foregroundActive 语义(扩展/分享期间不触发)
5. **TestFlight 上传**:altool 直传(App 专用密码;Xcode 26 CLI 形)

---

### Task 1: Swift 剪切板契约面(模型/解析/IPC 方法)

**Files:**
- Create: `ios/package/Sources/MTDSSKit/Clipboard/ClipboardModels.swift`
- Modify: `ios/package/Sources/MTDSSKit/Ipc/Contract.swift`(Ops 常量)
- Test: `ios/package/Tests/MTDSSKitTests/ClipboardModelsTests.swift`

**Interfaces:**
- Produces(后续任务依赖): ClipboardModels struct(ClipEntry/ClipFile/ClipPage/ClipKind);IpcClient extension 八方法(clipList/clipGet/clipThumb/clipDelete/clipMakeNewest/clipSyncGet/clipSyncSet/clipCaptureText);textEntryId(sha256 UTF-8 hex)

- [ ] 模型+解析(金样 JSON 样本钉面;kind 三态 text/files/image;path/is_dir 可选;last_device 必收)
- [ ] IpcClient extension(参考既有 devices/list 扩展模式;JPEG thumb 走 jpeg_b64 base64)
- [ ] Swift 测试(解析矩阵+参数构造 canonical)
- [ ] Commit `feat(v4p2m-ios): Swift 剪切板契约面`

### Task 2: 悬浮球(SwiftUI overlay)

**Files:**
- Create: `ios/app/MTDSS/Tools/FloatingToolBall.swift`
- Modify: `ios/app/MTDSS/MTDSSApp.swift`(ZStack overlay)

- [ ] 球(Gesture Drag + snapEdge + UserDefaults 位置;半透明圆 48pt)
- [ ] 菜单开=球隐身+居中环形工具盘(scrim+中心核心+节点圆上均布;单工具正上方)
- [ ] Commit `feat(v4p2m-ios): 悬浮球工具入口`

### Task 3: 剪切板页骨架 + 当前页(叠堆翻卡)

**Files:**
- Create: `ios/app/MTDSS/Clipboard/ClipboardView.swift`(壳+页签)
- Create: `ios/app/MTDSS/Clipboard/CurrentStackView.swift`(叠堆)
- Create: `ios/app/MTDSS/Clipboard/ClipCard.swift`(卡面)

- [ ] currentCards 投影(每 originDevice 最新一张,R6g 语义)
- [ ] 叠堆(方形卡/上滑翻面循环/ghost 面/C 几何微旋;垂直居中)
- [ ] 卡面(设备行+NEW/类型 chip/正文三分支+icon-only 右下钮排)
- [ ] Commit `feat(v4p2m-ios): 剪切板页+当前叠堆`

### Task 4: 历史页

**Files:**
- Create: `ios/app/MTDSS/Clipboard/HistoryView.swift`

- [ ] 过滤 chips(客户端)/搜索去抖/按天分组**可折叠**/展开/续载/左滑揭示删除钮
- [ ] Commit `feat(v4p2m-ios): 历史页`

### Task 5: 卡片动作矩阵(写板/相册/下载)

**Files:**
- Create: `ios/app/MTDSS/Clipboard/ClipActions.swift`

- [ ] 文字=UIPasteboard.general.string / 位图=UIPasteboard setImage(解码 thumbs JPEG)+PHPhotoLibrary 保存 / 文件=transfer.start download 到 inbox
- [ ] Commit `feat(v4p2m-ios): 卡片动作矩阵`

### Task 6: 前台捕获 + echo 抑制

**Files:**
- Create: `ios/app/MTDSS/Clipboard/ForegroundCapture.swift`
- Modify: `ios/app/MTDSS/MTDSSApp.swift`(scenePhase 监听)

- [ ] scenePhase .active 读 UIPasteboard(仅文字/UTF-8 帽;800ms 重试;双闸 loggedIn+captureEnabled)
- [ ] echo 表+lastId 幂等(sha256 同域)
- [ ] Commit `feat(v4p2m-ios): 前台捕获+echo`

### Task 7: 同步写回 + 设置开关

**Files:**
- Create: `ios/app/MTDSS/Clipboard/SyncToSystem.swift`
- Modify: `ios/app/MTDSS/Settings/SettingsView.swift`(双 ToggleRow)

- [ ] clipboard_changed 事件 → 前台 → 写 UIPasteboard(文字必做/位图尽力/文件 toast)
- [ ] WriteBackGate 空16跳过;设置页双开关(RPC 权威读+翻转回填)
- [ ] Commit `feat(v4p2m-ios): 同步写回+设置`

### Task 8: TestFlight 构建+上传

**Files:**
- Modify: engine rebuild(Proto 新字段在 Rust 侧已就绪)
- Build: Mac mini SSH device-sign + upload

- [ ] engine rebuild + xcodebuild device-sign + altool upload(MTDSS_ASC_PASSWORD)
- [ ] Commit `chore(v4p2m-ios): TestFlight 构建`
