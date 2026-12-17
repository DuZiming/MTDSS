# V4-3 Linux/macOS 图形端 设计稿(2026-12-14)

- 波:V4-3(伞形 spec `2026-11-18-mtdss-v4-design.md` §5);**版本 1.7.0**
- 裁定来源:伞形 §2/§9 + 本波 brainstorm(2026-12-14)用户三裁定(§1)+ 记录人裁量(§14)
- 关联:V4-1 预览器(`/f /thumb /jpeg` 回环 + previewer.js 五端同源)、V4-2 剪切板(引擎中立核)、v4p2m 移动波(前台捕获先例)

---

## 0. 定位与意图

V4 收官前平台补全:Linux/macOS 今天只有无头 CLI tar,图形端(登录/互见/浏览/收发/任务/快捷目录/预览/剪切板)缺位。本波把现有 React+Tauri 桌面端落到 Linux(webkit2gtk)与 macOS(WKWebView),**功能面对齐 Windows 现状,并挂载 V4-1 预览器与 V4-2 剪切板**,为 V4-4 公开上线补齐五端拼图。引擎(core/proto/传输)零改动——daemon 本就在 Linux CI 全量编译测试通过。

## 1. 本波裁定(用户,2026-12-14)

| # | 裁定 | 备选与否决理由 |
|---|---|---|
| 1 | 剪切板挂载深度 = **B 全量对齐**:文字自动捕获+自动回写(沿 R1 双开关/边沿触发/本地豁免语义)+ 文件条目全量(跨端可见、复制入系统剪切板、粘贴进原生文件管理器) | A(文字双向+文件仅可见)不足以「对齐」;C(只读)二等端 |
| 2 | Linux 文件粘贴 = **FUSE 按需挂载**:复制即挂隐藏目录+URIs 入板,粘贴读时流式拉取,零预下载 | 预下载破坏「不能复制的时候就下载」钦定;缺席不满足裁定 1;FUSE 复用预览已验证的远端 Range 读原语 |
| 3 | 冒烟环境 = **Ubuntu 24.04 + GNOME,会话=X11**;macOS 落 **Mac mini**(macOS 26.3) | GNOME 46 无 data-control,Wayland 会话自动捕获做不干净;X11 会话走 XFixes 事件,验收线干净。Wayland 降为尽力档(§6.3) |

## 2. 现状基线与差距(2026-12-14 侦察结论)

**前端(ui/,React/TS)——几乎零移植成本**
- 无任何宿主平台分支;`\\设备名\路径` 地址语法按**对端设备平台**自适应,POSIX 设备早已正确解析(`lib/address.ts`);`platform === "android"/"ios"` 移动布局分支与桌面无关
- 主题=固定 light/dark 两套 localStorage 切换,无系统跟随(本波不动);F4/Ctrl+L/Del 均普通按键事件
- vitest 全套纯 TS+mock,天然跨平台

**Tauri 壳(ui/src-tauri)——Win32 集中两处**
- `clipboard_files`/`copy_text` 两命令:`cfg(not(windows))` 现为占位 stub(`ipc_bridge.rs`)
- `dropresolve.rs`:UIA/Explorer 拖出落点解析,全 Windows;非 Windows 返回 Unresolvable(→ 既有 toast 引导)
- 其余(单实例、主窗/popout/clipboard/transfer 窗创建、daemon 泵、nonce 弹窗 URL)全是跨平台 tauri API;`spawn_daemon` 的 CREATE_NO_WINDOW 已门控
- `tauri.conf.json`:bundle 只有 NSIS;resources 为 `mtdss.exe/mtdssd.exe/heif 三 DLL` 字面路径;windows/hooks.nsh 专属

**daemon(crates/daemon)——全 cfg 门,缺的是 unix 正身**
- Linux CI 已全量编译+测试+clippy 通过;IPC 走 Unix domain socket(移动端同款)
- Windows 专属:`clipwin.rs`(系统剪贴板全集成:事件捕获/热键/键盘钩子/延迟渲染/写回)、`tray.rs` 装配(纯函数已跨平台)、`update.rs` 整模块(NSIS 向)、自启注册表(`api.rs:2900`,值指向 mtdssd 自身 exe)、AUMID、`thumb_win.rs`(Shell COM)
- **unix 已就绪**:缩略图后端 `preview/thumb.rs`(image crate jpeg/png/gif/bmp/webp + ffmpeg 海报帧)、回环预览服务器全跨平台(axum 127.0.0.1 随机端口 + token,raw Range/thumb/jpeg/HLS)、notify DBus(_linux_)
- **V4-2 剪切板引擎中立核**(Linux 上已编译+测试):model/merge/store(blob+旋转)/serve(digest/push/fetch)/sync(连接对账+增量广播)/echo/捕获纯核/render 纯核/autosync/paste_target 纯缝。Windows 层只叠在 `clipwin.rs` + paste_target FFI + Shell-COM 缩略图缝上

**CI/release——unix 图形面为零**
- ci.yml `ui` job 仅 windows-runner;test job 已在 ubuntu+windows 跑 workspace 全量
- release.yml linux/macos job 只产 CLI tar(不注更新 env,fail-closed);`mtdss-sign manifest` 已带 `--platform`(platforms map),唯 URL 硬编码 `/win/` 段(`main.rs:189`)要参数化

## 3. 方案取舍(Approaches)

**剪切板系统层归属**
- A. 系统层进 UI 进程(mobile 式:UI 拥有系统集成,RPC 打 daemon store)——否:与 Windows 架构失配,托盘常驻/自启/「UI 关了剪贴板还活着」的产品语义撕裂,一套引擎两套分层
- B. macOS UI 进程 + Linux daemon 混合——否:两套分层,行为面漂移
- **选定 C:daemon 全平台统一系统层**(Windows 架构平移):常驻+托盘+系统剪贴板集成全在 daemon。代价 = macOS daemon 需挂 AppKit runloop(NSStatusItem/NSPasteboard/文件承诺);此假设有实机风险,以**尖刺任务 T0**先验证(§4),不通则仅「托盘+文件承诺」退 UI 进程,捕获/写回/引擎不动

**Linux 文件粘贴**(用户裁定 FUSE):预下载(破钦定)/缺席(不满足裁定 1)/FUSE(选定,读时流式)——FUSE 的按需 Range 读与预览回环同原语,架构上是「回环服务器的第四个消费者」。

**更新**:unix 不做自动安装(NSIS 无同构物,dmg/AppImage 安装器钩子=反目标),B 档=检查+提示+跳下载页(伞形裁定 #2)。

## 4. 架构与尖刺(T0)

- **T0 尖刺(计划第一任务,Mac mini + testvm 各半日)**:
  1. 无 bundle 的 Rust 进程(mtdssd 形态)在 macOS GUI 会话:建 NSStatusItem 托盘(菜单可点)、NSPasteboard changeCount 轮询读文字、**写文件承诺后 Finder 粘贴落地真文件**(NSFilePromiseProvider/NSFilePromiseItem 路线,含进度与失败分支)、**投递一条系统通知**(mac-notification-sys 从无 bundle 进程的可达性;若不可,验证 mtdssd 置于 .app 内时以 Synshu bundle 身份投递)
  2. testvm(Ubuntu 24.04 X11):fuser 挂 `~/.mtdss` 下目录、Nautilus 经 file:// URIs 粘贴流式读、`fusermount3 -u` 卸载与崩溃残留自愈
  - 判据全过 → 按 §6 实施;承诺面不过 → macOS 文件「复制」退化为「下载落收件箱后真文件入板」(结构不变,语义降级,用户过目后定);托盘不过 → 托盘退 UI 进程(tauri v2 原生 tray API),其余不动;通知不过 → 通知职责移 UI 进程(UI 不在=静默,用户过目后定)
- **T0 尖刺结果(2026-12-14,实机 Mac mini;报告与证据 artifacts/spike-v4p3/)**:
  - 托盘 **✓**(NSStatusItem 渲染+合成点击开菜单+菜单项 action 触发,全链)→ T3 主线;
  - changeCount 轮询 **✓**(500ms 档外部写入即时捕获)→ T10 主线;
  - 文件承诺 **✗**(板类型正确但跨进程解析超时,Finder 不消费)→ **采用退路(待用户过目后定):下载落收件箱后真文件 URL 入板**;重要实现坑:writeObjects 前必须 clearContents,否则静默失败;
  - 通知 **✓ 两级**:裸进程借 Finder 身份可呈现;置 .app 骨架内以自身 bundle id 呈现(「Synshu Spike」)→ T10 走 .app 形态(装机内 mtdssd 天然满足);坑:getBundleIdentifier/送达回调均在主线程 dispatch_sync,runloop 回调内直调=死锁,须后台线程+asynchronous(true);首启授权弹窗需用户在场;
  - FUSE(testvm 未就绪,WSL2 预验证):挂载/3s 流式读/x11 剪贴板 URI list/干净卸载/kill -9 自愈(-u -z 后轮询挂载表 ~1s 清空再挂)全 ✓;Nautilus 真粘贴 PENDING-USER(linux-for-user/ 交付物,`run-spike.sh` 一键,T7 开工前回填)。
- daemon 线程模型:macOS 专属线程跑 AppKit runloop(NSApp),与既有 tokio 主运行时经通道互通(Windows tray 线程同款样板);Linux X11 连接在专属线程(XFixes 事件 + XGrabKey)
- **proto/引擎契约零改**;golden 仅随版本 bump 例行 REGEN

## 5. 平台差异清单逐项方案(伞形 §10 要求)

| 面 | Windows(现状) | Linux 方案 | macOS 方案 |
|---|---|---|---|
| 托盘 | win32 泵+注册表深浅探测 | SNI(tray-icon/libayatana;Ubuntu 自带 AppIndicator 扩展);资产恒白色版(顶栏恒深,不探测);原生 GNOME 无扩展=托盘缺席,主窗兜底 | NSStatusItem 菜单栏;template 单色图标优先,crate 不支持则白/深资产二选一探测(AppleInterfaceStyle) |
| 托盘菜单 | 全项(打开/登录登出/设置子菜单[自启/更新三档/剪切板双开关]/检查更新/退出) | 同一套(菜单结构纯函数复用;更新三档=「自动检查」+提示,B 档无安装项) | 同 Linux |
| 自启 | HKCU Run → mtdssd | `~/.config/autostart/synshu-daemon.desktop` → **抽出至稳定路径的 mtdssd**:AppImage 内 mtdssd 挂载点(/tmp/.mount_*)跨会话失效,首启/开自启时抽取到 `~/.local/opt/synshu/mtdssd`(版本变更重抽),.desktop 指向该路径;启动时校验路径有效,失效=清条目+提示 | `~/Library/LaunchAgents/top.mtdss.synshu.plist` → .app 内 mtdssd(.app 路径稳定);同校验语义 |
| 全局热键 | RegisterHotKey Alt+Shift+V | X11=XGrabKey;**Wayland 无全局热键**(托盘/主窗入口兜底,明确降级) | Carbon RegisterEventHotKey(同 Alt+Shift+V) |
| 通知 | AUMID+notify-rust | notify-rust DBus(GNOME 原生) | notify-rust(mac-notification-sys 后端) |
| 深浅色 | 前端手动两主题+托盘探测 | 前端手动两主题不动;托盘资产恒白(见上) | 前端手动两主题不动;窗口 chrome 随系统 |
| 路径/落点 | 文档\MTDSS | `{home}/inbox`(现状 lib.rs 已如此) | 同 Linux |
| 安装/卸载 | NSIS+hooks.nsh(装后拉起/预装击杀) | AppImage 免安装(下载→chmod+跑);无卸载面 | dmg 拖 Applications;卸载=删 .app+LaunchAgent 清扫 |
| 首开引导 | SmartScreen 话术 | 无(直接运行) | quarantine 引导话术(右键打开/xattr,官网 FAQ,伞形风险项) |
| 拖出 | UIA 落点解析+定向下载 | **不支持**,既有 toast「请拖到桌面或使用下载到本机」 | 基线同左;Finder 承诺拖=可选强化不进验收线 |
| 弹窗置前 | topmost 闪置 800ms(SetForegroundWindow 权限绕法) | 原生 present/activate | 原生 activate(NSApp) |
| 收件目录默认 | 文档\MTDSS 可改 | `~/inbox`(沿 CLI 现状) | `~/inbox` |

## 6. 剪切板挂载(本波最大面)

### 6.1 引擎零改面(直接复用)
store/blob/旋转/保险丝、digest 连接对账、增量广播、echo 抑制、墓碑删除、新终端进场补齐、保留上限 200、autosync(边沿触发+两个自动写来源+本地捕获豁免)、capture 纯核、render 纯核、`make_newest`/`copy` 动作语义、双开关 settings、thumbs 渲染通道(JPEG)——全部照旧。**proto 零改**。

### 6.2 macOS 层(NSPasteboard)
- 捕获:changeCount 轮询(500ms 档)+ 16 深自写回声表照搬;读取序:文件 URL 数组(public.file-url)→ 图片(PNG/TIFF→PNG 归一入 blob)→ 文字;与 Windows CF_HDROP→DIB→TEXT 三序同构
- 写回(autosync 边沿/copy 动作):文字=SetString;图片=PNG;文件见下
- **文件复制与粘贴**:
  - 本机来源条目:真文件 URL 数组即刻入板(等价 Windows 本机→真 HDROP)
  - 远端来源条目:**文件承诺入板**(NSFilePromiseProvider 系);Finder 粘贴时回调逐文件流式落盘(复用远端 Range 读),Finder 原生进度/失败呈现;源离线=承诺失败(Finder 报错,与我们「离线提示即止」语义一致,复制时在线门同 Windows)
  - 冲突/重名/覆盖=Finder 原生对话;**Windows 传输小窗/粘贴探测/paste_complete 链不移植**(Windows 专属机制,Finder 原生承担其全部职责)
- 热键 Alt+Shift+V 开剪切板窗(Carbon)

### 6.3 Linux 层(X11 验收 / Wayland 尽力)
- X11(验收路径):XFixes selection 事件捕获(去抖+回声表)+ 现有读取序(HDROP 对应 = text/uri-list + x-special/gnome-copied-files;**只认 copy,首行 cut 拒收**);图片=image/png 等→PNG 归一;写回=持 selection(set_text/URI list);热键 XGrabKey
- Wayland(尽力档,不进验收线):优先 ext-data-control/wlr-data-control(KDE/GNOME47+ 可用;GNOME 46 无)→ 否则 XWayland 桥(XFixes 走 mutter 双向桥,大位图性能边界记录)→ 均不可用=自动捕获降级为「导入当前系统剪切板」手动钮+明确提示;热键缺席=托盘/主窗入口
- 文件粘贴=FUSE(§6.4);冲突/进度=文件管理器原生

### 6.4 FUSE 子系统(fuser)
- 挂载:单一挂载点 `~/.mtdss/clipfuse/`,内按条目 id 分目录、条目内按文件名布局(嵌套目录按条目结构);复制远端文件条目时确保挂载活着→URIs(file://)入板
- 读路径:`lookup/open/read` 按需向源端发起 Range 读(**与回环预览服务器同原语的第四消费者**,engine 内部函数级复用);size/mtime 取条目元数据;并发读=文件管理器并行缓冲(引擎已支持并发 Range)
- 生命周期:daemon 启动惰性挂载(首次需要时)、退出 lazy unmount(fusermount3 -u);崩溃残留=下次启动 mtab 检测+`-u -z` 强卸自愈;墓碑/条目轮出=目录内文件即刻消失
- 失败语义:源离线/读取超时=EIO(文件管理器报错,诚实失败);复制时源离线=文件不入板+toast(文字照常)
  - (终审裁定②注记)「复制时源离线」门=RPC 位 unix 独有(clipboard.copy:文件条目+远端 origin+源设备按目录快照离线→业务错,Windows/macOS 臂不设门);残余窗=复制时在线→粘贴时离线,滞后到粘贴面有界 EIO——零预下载流式设计的诚实失败,不预下载。
- 退路门:启动探测 `/dev/fuse`+`fusermount3`;缺席=文件复制/粘贴整面禁用+明确提示,**不降级预下载**(钦定不破);文字/图片/查看全不受影响
- 只支持 copy 语义(不支持 cut 后删源)

### 6.5 语义沿袭与不变项
- 「复制」=只写系统剪切板零置顶;「设为最新」=纯换序;自动捕获默认 ON/自动同步默认 OFF;OFF 模式接收与窗口内容照常(伞形 #15)
- 移动端(v4p2m)互操作:文字/文件条目/位图跨端一致照旧;移动端捕获的条目在 Linux/Mac 复制粘贴同链
- Windows↔unix 位图:blob 层归一 PNG,Windows 写板时现合成 DIB(既有装配器),unix 写板=PNG 原样
- **UI 侧系统剪切板两桥命令的 unix 正身**:`clipboard_files`(空内部剪贴板 Ctrl+V 粘贴上传)与 `copy_text` 走 **daemon RPC**(§3 单点系统层的自然推论——两端捕获层已有文件 URL/文字读取,UI 不再自建 X11/NSPasteboard 第二连接);`cfg(not(windows))` 占位 stub 退役
- **CLI tar daemon 行为不变**:无 `--tray` 即无任何系统层(与 Windows 同构门);tar 版面本波零改

## 7. 预览挂载
- 已就绪:回环服务器跨平台、unix 缩略图后端(image+ffmpeg)、previewer.js 五端同源(**WKWebView 渲染文档=iOS 已验证先例**)、popout nonce URL、平铺/缩略图/封面链路照旧
- webkit2gtk 视频依赖系统 gstreamer H.264 插件(伞形风险项):AppImage 不捆 gst;Ubuntu 24.04 需 `gst-plugins-{base,good,bad}`+libav/restricted;缺插件=降级提示文案(播放前探测,引导装插件,不阻塞其他格式)
- HEIC:unix 缩略图不做(回退图标);macOS WKWebView `<img>` 原生可看 HEIC(直读原档),边界记录不返工
- iOS 上已知的 WKWebView 约束(自管 scheme/同源)不适用——桌面走回环 http(与 Windows 同形,CSP 已含 `http://127.0.0.1:*`);tauri v2 unix IPC/资产 origin 与 CSP 差异面归计划核

## 8. 更新 B 档
- daemon:`update.rs` 增 unix 路径=**check-only**(同一 manifest 拉取+ed25519 验签+版本比对;platform key `linux-x86_64`/`macos-aarch64`;无下载/无安装/无标记);`api.rs` 的 `UNSUPPORTED_PLATFORM` shim 退役换真身;托盘「检查更新」三分支照旧(有新版→通知+拉起;无更新;失败)
- 提示与跳转:UI toast/设置页「发现新版本 X」→ 一键开下载页段(tauri-plugin-opener)
- 构建注入:AppImage/dmg 沿 Windows 双 env 纪律(`MTDSS_UPDATE_URL=https://www.mtdss.top/dl/synshu` + `MTDSS_UPDATE_PUBKEY`),产物 grep 双串验证
- 工具面:`mtdss-sign manifest` URL 段参数化(修 `/win/` 硬编码);VPS 布局增 `/dl/synshu/{linux,macos}/<ver>/`(manifest+包),下载页补两平台链接
- **CLI tar 维持 fail-closed 现状**(不注 env,继续并行发布)

## 9. 打包、图标与 CI
- tauri bundle:Linux=**AppImage**(CI ubuntu runner,系统依赖 webkit2gtk-4.1/libayatana/gst 运行库声明);macOS=**arm64 dmg**(runner macos-latest/arm64 原生);deb/rpm 不做(伞形非目标);resources=各自平台 mtdssd(`find_daemon_bin` 按「当前 exe 同目录」已天然成立:AppImage 内/Contents/MacOS)
- tauri.conf 平台拆分:nsis+exe/DLL resources(Win)vs mtdssd+icns/png(unix)——用 `tauri build --config` overlay 或平台条件 resources,方案归计划;图标集由 brand 资产再生成(`tauri icon`)
- ci.yml:ui job **扩 ubuntu-runner**(npm ci+vitest+build+src-tauri cargo check,装 webkit2gtk-4.1-dev 等);macOS 侧 src-tauri cargo check 并入既有 ios job(macos-26 runner)顺带;AppImage/dmg 完整打包只进 release.yml
- release.yml:新增 build-ui-linux/build-ui-macos 出 AppImage/dmg + 各自平台 manifest 签名上传 + GH Release 附产物
- 版本 bump 1.7.0:沿既有四处版本文件+Cargo.lock×2+golden REGEN+移动端断言联动清单

## 10. 冒烟矩阵(docs/smoke-v4p3.md 归波内)
- **linux-testvm**:Ubuntu 24.04 LTS x86_64、GNOME **X11 会话**(GDM 选「GNOME on Xorg」);预装 libwebkit2gtk-4.1 运行库、gstreamer 插件、ffmpeg、fuse3
- **Mac mini**:macOS 26.3 arm64,构建+冒烟同机(GUI 会话);TestFlight 链不动
- **Windows 生产对端**(A/B 机):混跑矩阵——Linux/Mac ↔ Windows 双向收发 md5、快捷目录跨端、预览互看、剪切板互拷
- **移动端**:MIX3/iPhone 作预览源(相册→Linux/Mac 平铺缩略图)+ 剪切板跨端条目互拷
- 回归:Windows 全套不回归(cfg 门+CI 全矩阵);CLI tar 回归(登录/收发/续传不破)

## 11. 验收线
**两端共同面**:登录(邮箱码+踢选+扫码 PC 侧)/设备互见/浏览/双向收发 md5/任务抽屉/快捷目录(树+着陆+SWR)/删除回收站/检查更新(B 档三分支)/托盘菜单全项/自启开关联动/两主题/通知/AppImage 或 dmg 装机即用
**预览**:图片渐进+缩放、视频拖进度(Mac=WKWebView;Linux 需 gst,缺插件=降级提示走通)、PDF 翻页续载、docx 打开、平铺缩略图(本机+手机相册源)
**剪切板(对齐 Windows)**:
1. 文字:Windows 复制→Linux/Mac 当前卡秒见;Linux/Mac 复制→Windows 秒见;自动捕获双开关联动托盘
2. 文件捕获:Nautilus/Finder 复制本机文件→入板跨端可见(缩略图)
3. 远端文件粘贴:**Mac 复制→Finder 粘贴零下载落地**(承诺+Finder 原生进度);**Linux 复制→Nautilus 粘贴经 FUSE 流式落地**(零预下载);多次粘贴不重复下载
4. 位图:Windows 截图→Linux/Mac 卡面渲染;反向 PNG→Windows 落板
5. 墓碑删除跨端一致;新终端进场补齐;「复制/设为最新」语义与 Windows 逐一对齐
6. 退路门:FUSE 不可用环境(模拟)=文件面禁用+提示,其余照常

## 12. 非目标
沿伞形(deb/rpm、macOS Intel、签名公证、unix 自动安装更新、网页门户)+ 本波新增:Wayland 一等公民(X11 验收+Wayland 尽力)、macOS Finder 承诺拖出(可选不进验收)、Linux OS 级拖出、HEIC unix 缩略图、CLI tar 更新通道、GNOME 以外桌面矩阵(KDE 记录不验收)、原生 GNOME(无 AppIndicator 扩展)托盘支持、Windows 行为变更(本波 Windows 面只接受 cfg 门内新增与零回归)。

## 13. 风险表
| # | 风险 | 缓解 |
|---|---|---|
| 1 | 无 bundle daemon 挂 AppKit(托盘/承诺)实机不通 | T0 尖刺先行;退路=托盘/承诺退 UI 进程,其余不动 |
| 2 | NSFilePromiseProvider **粘贴**(非拖拽)路径 Finder 兼容性 | T0 尖刺判据含;退路=Mac 文件复制降级「下载落收件箱后真文件入板」(过用户再定) |
| 3 | FUSE:fusermount3 缺席/权限、源离线读挂起、Nautilus 并行读压力 | 退路门+EIO 超时+testvm 实测;CI 用 /dev/fuse 可用性探测跳过 |
| 4 | webkit2gtk gstreamer H.264 依赖系统插件 | 播放前探测+降级提示+冒烟预装清单;不做转码 |
| 5 | XWayland 剪贴板桥语义(写入所有权/大位图性能) | Wayland 非验收路径,边界记录;X11 验收 |
| 6 | tray-icon/libayatana 在 GNOME(AppIndicator 扩展)表现 | Ubuntu 24.04 自带扩展;缺席=主窗兜底已定 |
| 7 | tauri v2 unix IPC/资产 origin 与 CSP 差异 | 计划内核对;CSP 已含回环源 |
| 8 | CI AppImage/dmg 构建系统依赖与时长 | release-only 打包;rust-cache 复用;海外 runner 直连 |
| 9 | macOS runner 与 Mac mini 双构建漂移 | dmg 以 CI 为准,Mac mini 本地构建仅冒烟用 |
| 10 | 无 bundle daemon 的 macOS 通知投递(mac-notification-sys 需 bundle 身份) | T0 判据含;退路=.app 内 mtdssd 以 Synshu bundle 身份投递 → 再退=通知移 UI 进程(UI 不在=静默) |
| 11 | webkit2gtk-4.1 非裸装必备,AppImage 双击启动即死且无诊断面(UI 进程起不来,探测无处安放) | 「装机即用」口径=依赖清单:下载页/FAQ/manual 给一条 apt install 命令(libwebkit2gtk-4.1-0 + gstreamer 插件 + fuse3);冒烟环境按清单预装 |

## 14. 记录人裁量清单(用户未见逐条批准,交审时一并过目)
1. 系统层归属=daemon 全平台统一(§3 选定 C),T0 尖刺兜底
2. FUSE 退路=文件面禁用+提示,不降级预下载;只支持 copy 语义
3. Windows 传输小窗/键盘钩子/paste_complete 链不移植(原生文件管理器承担);transfer 窗代码保持 Windows 门内
4. 位图跨端 blob 归一 PNG(Windows DIB 合成既有装配器不动)
5. Linux 托盘资产恒白色版(顶栏恒深不探测);macOS template 单色优先
6. AppImage/自启路径失效=启动校验+清条目+提示(AppImage 移动场景)
7. macOS 热键=Carbon;Linux Wayland 热键缺席=入口兜底并明示
8. HEIC:unix 缩略图回退图标;macOS 预览靠 WKWebView 原生(不返工)
9. 自动捕获轮询档:macOS changeCount 500ms、Linux X11 事件驱动、Wayland 尽力(§6.3)
10. CLI tar 继续并行发布、更新维持 fail-closed;manual-linux.md 补 GUI 版指引段
11. 前端手动两主题不接系统跟随(沿现状)
12. 版本 1.7.0;proto 零改
13. Linux 自启=抽取 mtdssd 至 `~/.local/opt/synshu/` 稳定路径(AppImage 挂载点跨会话失效);登录不开窗,对齐 Windows「Run 键→mtdssd」语义
14. UI 两桥命令(`clipboard_files`/`copy_text`)unix 正身走 daemon RPC(系统层单点);CLI tar daemon 行为不变(无 --tray 无系统层)
15. macOS 通知退路梯:.app 内 bundle 身份投递 → 通知移 UI 进程(UI 不在=静默);T0 判据先行
16. 「装机即用」口径=依赖清单+引导文案(一条 apt 命令),不做首启探测(UI 起不来时无处安放)

## 15. 留给实施计划的面
任务切分(建议:尖刺→壳/打包→托盘/自启/通知→更新 B 档→预览挂载验证→Linux 剪贴板+FUSE→macOS 剪贴板→CI/release→smoke 文档);测试面(X11 用例=Xvfb CI 可行性、FUSE 单测策略、AppKit 面=macOS runner 编译门+实机冒烟);tauri.conf 平台拆分具体机制;图标再生成;CSP/origin 核对清单;版本 bump 全清单;manual-linux.md/下载页文案。
