# V4-3 冒烟测试手册(Linux/macOS 桌面端:预览/剪切板/更新/托盘/自启/出包)

配套 `docs/superpowers/specs/2026-12-14-mtdss-v4p3-desktop-design.md`(§7 预览挂载 /
§8 更新 B 档 / §10 冒烟矩阵 / §11 验收线 / §13 风险表)与
`docs/superpowers/plans/2026-12-14-mtdss-v4p3-desktop.md`(Task 14 收官编制)的逐项展开;
手册风格沿 `docs/smoke-v4p2.md`。范围=**Linux 与 macOS 桌面端**(Windows 生产对端只作
混跑矩阵一臂,§F)。**T14 终版**:T6 立 §A/§C 实测;§B/§D/§E/§F/§G/§H/§I 按 spec §11
验收线充实——每行标实测锚(任务号+证据面);跨端/真桌面/真人行汇总在文末
**实机协助清单**(PENDING-USER 14 项;①-⑪⑬被正文引用,⑫/⑭=发布侧独立项)。

> 环境口径(spec §10):**linux-testvm**=Ubuntu 24.04 LTS x86_64 GNOME **X11 会话**;
> **Mac mini**=macOS 26.3 arm64(构建+冒烟同机);**Windows 生产对端**(A/B 机)=混跑
> 矩阵;**移动端**(MIX3/iPhone)=预览源+剪切板跨端。T6 阶段 testvm 未入列,实测以
> **WSLg(WSL2 Ubuntu 22.04,X11/WSLg 合成器)** 近似承担 Linux 机制面——发行版差异
> (24.04 gst 套件组合)归实机回填(协助①)。

## 前置(实机场前)

1. **构建产物**:Linux=AppImage(`Synshu_1.7.0_amd64.AppImage`),macOS=dmg
   (`Synshu_1.7.0_aarch64.dmg`,内 Synshu.app);CLI tar 两端
   (`mtdss-1.7.0-x86_64-linux.tar.gz` / `mtdss-1.7.0-aarch64-macos.tar.gz`)。
   **1.7.0 四端交付包已出**=`artifacts/v4p3-field/`(README+sha256 侧车;
   单源=release 派跑 run 49552697909,v4p3@4bebf50,见文末实测记录)。
2. **登录态**:实机可用 dev 信令服务器免邮件登录——`cargo build -p
   signaling-server -p mtdss-admin` 后 `signaling-server --dev-echo-code`(验证码随
   响应回显+不限速)+ `mtdss-admin --db <db> user add <email>` 预置账号;UI 登录走
   「高级选项」改 server 指向 dev 服务器(码自动回填)。T6 实测改用 daemon RPC 直登
   (`login.request_code` → `login.verify`,sock= `~/.mtdss/daemon.sock`),UI 收
   login 事件自动翻主面。
3. **素材清单**(Linux 侧 `~/preview-samples/`,Mac 侧同名目录):
   图片(png/jpg ≥1)、**H.264 mp4 ≥1**(`ffmpeg -f lavfi -i testsrc=size=640x360:rate=30
   -t 10 -c:v libx264 -pix_fmt yuv420p out.mp4` 足够;Windows 侧有现成样例勿用个人素材)、
   PDF ≥1、docx ≥1、txt/md ≥1。
4. **gst 两态预备(仅 Linux)**:webkit2gtk 视频解码依赖系统插件;缺件态=卸/不装
   `gstreamer1.0-plugins-bad`+`gstreamer1.0-libav`(H.264 软解 avdec_h264 在 libav),
   装件态=`sudo apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad
   gstreamer1.0-libav`(§A 同款一条命令)。
5. **Windows 生产对端**(§F 混跑):A/B 机 1.7.0 包在线同账号;移动端 1.5.x 在线。

> **T6 构建教训(T12/T14 直用)**:裸 `cargo build --release` 产物**白屏**("Could not
> connect to localhost")——Tauri v2 直编不吃 `custom-protocol` 特性,release 仍从
> devUrl 取页;必须 `cargo build --release --features tauri/custom-protocol`(tauri
> build CLI 自动带,直编不带)。另:WSLg 下 UI 需 `GDK_BACKEND=x11` 强制 XWayland
> (Wayland 后被告 xdotool 不可驱动);**弹窗 origin 按平台**(Windows=http://tauri.
> localhost,unix=tauri://localhost,popout.rs `POPOUT_PAGE_BASE` 已收口)。

## §A 装机即用与依赖清单(T6;spec §13#11)

「装机即用」口径=**依赖清单**:webkit2gtk-4.1 非裸装必备,AppImage 双击启动即死且无
诊断面(UI 进程起不来,探测无处安放)——下载页/FAQ/manual 给**一条 apt 命令**,冒烟
环境按清单预装。

| # | 判定点 | 步骤 | 判据 | 来源 |
|---|---|---|---|---|
| A1 | 依赖清单命令(文档面) | 打开下载页/FAQ/manual | 一条 apt 命令覆盖 `libwebkit2gtk-4.1-0` + gstreamer 插件(good/bad/libav)+ `fuse3`;逐包可装(Ubuntu 24.04) | spec §13#11。T13 素材已落 `artifacts/dl-page/download-page-copy.md`+`docs/manual-linux.md` §2.2;**T14 终验补 gst 三件入一行命令**(对齐 §13#11 词面,docs-only);部署上线=协助⑬;逐包可装=noble/jammy 标准包(24.04 实机复验=协助①) |
| A2 | 按清单预装后 AppImage 直接可开 | Ubuntu(WSLg/testvm)按清单装齐 → 双击/`--appimage-extract-and-run` | 主窗开(登录页渲染);daemon 随装自起(`pgrep mtdssd`+`~/.mtdss` 建档) | T1 实测 ✓(22.04;24.04 实机=协助①) |
| A3 | macOS .app 直接可开 | Mac mini 双击(或 GUI 域拉主二进制) | 主窗开+daemon spawn(`pgrep mtdssd`+`~/.mtdss` 建档) | T1 实测 ✓ |
| A4 | 缺依赖失败形态(边界记录) | 卸 `libwebkit2gtk-4.1-0` 后启动 | 进程起不来(无诊断面=已知边界,A1 清单即缓解;不做进程内探测) | spec §13#11(记录性,不阻塞) |

## §B 两端共同面(T14 充实;spec §11)

判据=spec §11「两端共同面」逐项。「✓」=本波任务实测锚在案(引任务号+证据);
跨端/真桌面/真人行=协助清单编号。engine/proto 面零改是全波纪律(各任务报告
「引擎纪律核对」节),UI bundle 五端同源——unix 侧新证集中在托盘/自启/更新/
装机四件,其余 UI 面沿 Windows 既有验收(V4-1/V4-2/v4p2 手册)+实机复走。

| # | 判定点 | 步骤 | 判据 | 实测锚 |
|---|---|---|---|---|
| B1 | 登录(邮箱码) | 登录页输邮箱→发验证码→输码登录 | 主面翻入;daemon `logged_in=true` | T6 ✓(WSLg/Mac mini:daemon RPC `login.request_code`→`login.verify` 直登,UI 收 login 事件自动翻主面;UI 登录页渲染截图 T1 `evidence/t1-wsl-window.png`/`t1-r3-a.png`) |
| B2 | 登录(踢选+扫码 PC 侧) | 同账号第二端登录→旧端被踢提示;登录页扫码模式→手机扫码 | 踢选提示出;二维码在,手机扫码即登 | UI 五端同源(V4-1/V4-2 Win 验收);unix 实机复走=协助①⑥ |
| B3 | 设备互见 | 两端在线同账号 | 设备列表两行(本机+对端),对端离线态翻转 | engine 零改(proto 零改,全波核对);unix GUI=协助①⑨ |
| B4 | 浏览+双向收发 md5 | 本机↔远端目录互传 ≥10MB 文件 | 双端 md5 一致;任务抽屉进度/速度行在 | engine 零改+CI nat-matrix 全绿(run 见 §I2);实机=§F |
| B5 | 任务抽屉 | 传大文件→开任务抽屉 | 条目/进度/速度/暂停续传行在 | V4-1b 票池清偿轮(传输速度/滚动/续传)Win 验收;unix UI 同源=协助① |
| B6 | 快捷目录(树+着陆+SWR) | 左树展开→点快捷目录→观察着陆面 | 树形/着陆列表/SWR 加载面在 | V4-1b Win 验收;unix UI 同源=协助① |
| B7 | 删除回收站 | 删文件→回收站查看→恢复 | 列表消失→回收站在→恢复回来 | V4-1b(删除确认面)Win 验收;unix=协助① |
| B8 | 检查更新(B 档三分支) | 托盘▸检查更新:①远端有新版 ②无新版 ③断网 | ①通知「发现新版本」+更新窗+「前往下载页」钮;②「已是最新」;③「检查更新失败」 | T5 ✓(三分支三平台共用本体;btier e2e 5/5:available/404→**idle 非 failed**(Windows 既有语义)/篡改签名→failed;`download_page`/`url` 状态字段 additive);unix 应用内安装=拒+「当前平台暂不支持应用内自动安装,请到下载页手动更新」(e2e 场景④);设置页 hint「发现新版本 {{version}}」+UpdatePage 钮=vitest 4 例钉板;实机菜单点击=协助②⑥ |
| B9 | 托盘菜单全项 | 逐项点:打开主窗/登录登出/设置▸自启·自动更新/超级剪切板▸双开关/检查更新/退出 | 菜单出且各项行为对;**unix 无「自动安装」项**(spec §5) | T3 ✓(三平台单一菜单真源 TrayMenu::build/dispatch;WSLg SNI 装配+libayatana 缺席降级「无托盘模式继续」;mac NSStatusItem 出现/消失 A/B 精确);真面板视觉+菜单可点=协助②(testvm)/⑥(mac) |
| B10 | 自启开关联动 | 设置/托盘▸自启 开→检查条目→关 | Linux:`~/.config/autostart/synshu-daemon.desktop` 落/删,Exec 指 `~/.local/opt/synshu/mtdssd` 稳定路径;mac:`~/Library/LaunchAgents/top.mtdss.synshu.plist` 落/删 | T4 ✓(WSL 真身全链[A]-[C3]:AppImage 挂载形态抽取+版本戳+换版重抽+失效清扫+并发抽取竞速修;mac `plutil -lint OK`+`launchctl bootstrap gui/501` running→bootout 回收);登录会话真拉起=协助③ |
| B11 | 两主题 | 设置切深/浅色 | 全窗随切无残块 | UI 同源(T6 主窗渲染 ✓);unix 实机=协助① |
| B12 | 通知 | 触发传输完成/更新发现 | 横幅出(mac=Synshu/mtdssd 归属;Linux=DBus notify,headless 静默自吞) | T0/T10 ✓(mac toast 横幅 `toast1-3.png`;两级身份判据 T0;.app 形态自身身份投递);通知中心全文=系统授权(PENDING-USER,T10 §七.3) |
| B13 | AppImage 装机即用 | 见 §A | §A 判据 | §A(A2;24.04 实机=协助①) |

## §C 预览矩阵(T6 实测骨架;spec §7/§11)

预览引擎面(previewer bundle 五端同源)沿 V4-1/V4-2 既有验收;本段=**unix 壳层挂载
抽查**,每行标实测环境(WSLg=22.04 近似/Mac=26.3 arm64)。视频行含 **gst 两态**
(spec §13#4 风险缓解实测);手机相册源行 PENDING-USER(需真机入场)。

> **Mac 列口径(T6 实况,T14 评审修)**:T6 实机 `screencapture` 全臂不可用
> (显示器熄屏+Screen Recording TCC 对 ssh 上下文无授予),**Mac 视觉判定未测**
> ——「功能✓(RPC)」=T6 `t6-mac-func.py` RPC 内容路径直证(preview_open raw
> magic/ftyp、thumb 200);视觉面一律指向协助⑪(用户解锁后重跑
> `artifacts/spike-v4p3/t6-mac-run.sh` 截屏轮),与文末实测记录 Mac 行同口径。

> **toast 词面钉死(T6,与 `ui/src/lib/previewToast.ts` GST_INSTALL_CMD 一字对齐)**:
> linux 视频解码失败 → 窗内 toast(暗色药丸,底中部,5s 自隐,同词幂等不叠)
> 标题「视频播放失败」/ 正文「缺少视频解码组件(H.264):sudo apt install
> gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav;安装后
> 重新打开预览窗,详见使用手册 FAQ。」(词尾「重新打开预览窗」=T6 实测定案:
> 原窗点重试不生效,新 WebProcess 才重扫 gst 注册表,C2-2 同源;T6 评审 fix);
> macos/windows → 同版式通用词「视频加载失败,可点重试或下载后查看。」(无 gst/apt
> 词面);平台判定=devices store self 设备 platform(前端零嗅探,T5 download_page
> 同先例)。

### C1 图片:渐进+缩放

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C1-1 | 列表点开 png/jpg → 右侧面板 | 面板缩略图+元数据(分辨率行)在 | ✓(封面+分辨率探读 256×192) | 功能✓(RPC:thumb JPEG 200);视觉面板=⑪ |
| C1-2 | ⧉ 弹出独立窗 | 缩略图先显→raw 渐进替换;拖角/滚轮缩放清晰 | ✓(弹窗缩放 112%) | 功能✓(RPC:raw png magic);视觉缩放=⑪ |
| C1-3 | ‹› 切换兄弟图片 | 连续切换不串图、句柄不泄(关窗即收) | 记录(T6 未单独取证;随 C1-2 同轮观察,不阻塞) | ⑪ |

### C2 视频:gst 两态(仅 Linux;spec §13#4)

| # | 态 | 步骤 | 判据 | WSLg 实测 |
|---|---|---|---|---|
| C2-1 | **缺件态** | 不装/卸 `gstreamer1.0-plugins-bad`+`libav` → ⧉ 弹出 mp4 | 覆盖层失败词「视频加载失败」+重试钮+下载链接;**窗内 toast 出缺件引导词(词面见上钉死块)**;其他格式(图片/PDF)不受影响 | ✓(toast 词逐字,5s 自隐) |
| C2-2 | 装件态 | `sudo apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav` → **重开弹窗**(webkit WebProcess 随窗新生,gst 注册表重扫;原窗点重试不生效) | 直读流式可播(渐进起播,非全量下载);拖进度条 seek 正常;toast 收 | ✓(原生控制条 0:09/0:10,seek 计数帧 8→5) |
| C2-3 | 重试自答 | 缺件态下点重试 | 仍失败面,toast 同词**不叠加**(幂等门) | ✓(vitest 钉死+实机单 toast 观察) |
| C2-4 | mac 无此面 | Mac mini ⧉ mp4(H.264) | 原生解码直读可播;**无 gst 词面**(通用词仅真失败时出) | 功能✓(RPC:mp4 ftyp box 200);视觉可播=⑪ |

### C3 PDF:翻页+续载

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C3-1 | ⧉ 弹出多页 PDF | 首页先渲;页码指示「第 x / N 页」 | ✓(弹窗页码「第 2/2 页」,t6-15) | ⑪ |
| C3-2 | 滚动近底 | 续载下一批(「查看更多」钮在场可显式触发) | 记录(T6 未单独取证;续载机制沿 V4-1 既有验收,不阻塞) | ⑪ |

### C4 docx/office:占位+下载面(2026-12-01 裁定移除预览)

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C4-1 | 点开 docx | 面板/弹窗=占位面(「该格式暂未支持」)+「下载后查看」链接可落盘 | ✓(docx-panel.png) | ⑪ |

### C5 文本/md

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C5-1 | ⧉ 弹出 txt/md | 文本渲染(前段即显);md 有渲染面 | ✓(txt-6.png) | ⑪ |

### C6 平铺缩略图(viewmode=tiles)

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C6-1 | 工具栏切磁贴 → 本机图片目录 | 平铺缩略图出(unix image 后端);滚动不重排错位 | ✓(image 后端真图 tile,t6-26) | ⑪(thumb JPEG=RPC 直证;平铺视觉=⑪) |
| C6-2 | 浏览**远端**设备图片目录(跨端) | 远端条目缩略图经回环/中继出 | (§F10) | (§F10) |
| C6-3 | 手机相册源(iPhone/MIX3 相册目录) | 相册图片缩略图在 Linux/Mac 平铺面出 | **PENDING-USER**(真机入场) | **PENDING-USER** |

### C7 HEIC 边界(spec §7 记录,不返工)

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C7-1 | Linux 面板看 heic | 列表缩略图=图标(unix 缩略图不做 HEIC);预览走 jpeg 转码面 | 记录 | — |
| C7-2 | Mac 面板看 heic | WKWebView `<img>` 原生可看 HEIC(直读原档) | — | 记录 |

## §D 剪切板六项(T14 充实;T7-T11 机制面实测锚;spec §11)

Windows 对齐语义=v4p2 手册剪切板段;本段=Linux/mac 两端对应行。「✓」=波内实测
(WSL Xvfb 真协议流/Mac mini 双设备);跨端卡面行归 §F 混跑。退路门=§G 两例。

| # | 判定点(spec §11) | 步骤 | 判据 | 实测锚 |
|---|---|---|---|---|
| D1 | 文字双向+自动捕获双开关联动托盘 | Win 复制文字→Linux/Mac 剪切板页秒见;反向复制→Win 秒见;托盘▸超级剪切板▸自动捕获/自动同步开关 | 双向秒见;开关关=捕获停(**关=零读取**,T10 评审修前置门) | T8 ✓(Xvfb 真协议两臂:外部应用写入→XFixes 感知入板;daemon 写回→外部连接读回;自家写回不重捕——回声表);T10 ✓(mac 双设备文字卡双向+autosync 入站写回实板 pbread 验);跨端 Win 臂=§F/协助⑧⑨;热键(Linux Alt+Shift+V 四修饰变体=协助②;mac=协助⑦) |
| D2 | 文件捕获 | Nautilus/Finder 复制本机文件→剪切板页 | 条目入板+缩略图出 | T10 ✓(mac:pbwrite NSURL 数组=Finder 复制同语义→thumbs_n=1 真 PNG 缩略图;坏图拒 thumbs_n=0);T8 ✓ 机制层(gnome-copied-files **copy 门**(cut 不收)+uri-list 解析+根斜杠修复);Nautilus 真复制=协助⑩ |
| D3 | 远端文件粘贴 | Linux:复制远端条目→Nautilus 粘贴;Mac:复制远端条目→Finder 粘贴;同条目多次粘贴 | Linux=**FUSE 流式落地零预下载**;Mac=**下载落收件箱后真文件 URL 入板**(T0 退路,spec §4 注记「待用户过目后定」在案);多次粘贴不重复下载 | T7 ✓ 机制层(clipfuse:2MiB+8KiB 跨块界字节级对拍/离线源 EIO 930µs 诚实失败/evict→ENOENT/startup_heal 自愈;Range 读+块缓存=重读不重下载);T10 ✓ mac 退路成功臂(落箱 `inbox/剪切板/` n=2+板写回 changeCount 52→53);真粘贴 GUI 半项=协助④(Nautilus)/⑥(Finder) |
| D4 | 位图 | Win 截图→Linux/Mac 卡面渲染;Linux/Mac 复制 PNG→Win 落板 | 卡面位图渲染;Win 粘贴得图 | T8 ✓(PNG↔DIB 归一双缝 `png_to_dib`/`dib_to_png` 往返单测+写回面 DIB→PNG);T10 ✓(mac TIFF=NSBitmapImageRep 归一 PNG 再 PNG→DIB);真截图跨端=§F |
| D5 | 墓碑删除跨端一致/新终端进场补齐/复制与设为最新语义 | 删条目→对端观察;新终端登录→观察补齐;卡上「复制/设为最新」逐一点 | 墓碑跨端一致;补齐不缺卡;语义与 Windows 逐一对齐 | 引擎面 store/sync/merge 零语义改动(T7-T10 四任务纪律核对节 ✓);evict 两挂点接线(T8:轮出/墓碑→挂载路径即刻 ENOENT);跨端实测=§F/协助⑨ |
| D6 | 退路门 | → §G 两例 | §G | §G(G1/G2) |

## §E macOS 同构(T14;Mac mini 26.3 arm64 实测锚;spec §10/§11)

spec §11「两端共同面」对两端同表适用(§B);本段收 mac 专属形态行(dmg/NSStatusItem/
LaunchAgent/退路/热键)。「✓」=波内 Mac mini 实测;真人 GUI 流=协助⑥⑦。

| # | 判定点 | 步骤 | 判据 | 实测锚 |
|---|---|---|---|---|
| E1 | dmg 装机即用 | 双击 dmg→拖 Synshu.app 入 /Applications→启动 | 主窗开(登录页)+菜单栏托盘在+`pgrep mtdssd`(bundled=Contents/Resources/mtdssd)+`~/.mtdss` 建档 | T12 ✓ 组件级(dmg attach→布局双存在 `Contents/MacOS/Synshu`+`Contents/Resources/mtdssd`;bundled mtdssd 实跑日志「更新通道配置 … base=https://www.mtdss.top/dl/synshu pubkey=true」=**双 env 烤入实锤**);**T14 ✓ 1.7.0 同法复跑**(sidecar sha256 对齐+attach+布局+bundled mtdssd 实跑同词日志,见文末出包记录);真用户 GUI 流(Finder 双击;ssh 白窗族遗留)=协助⑥;首启 Gatekeeper 引导=dl 页 macOS 段 |
| E2 | 托盘(NSStatusItem) | 看菜单栏最左;点图标→菜单 | 暗色 S 图标(template 单色);**单击弹菜单**(无双击唤起面=AppKit 惯例,T3 已注);开主窗走菜单项 | T3 ✓(A/B:运行中出现/SIGINT 退出**精确消失**对比帧);真人点按=协助⑥ |
| E3 | 自启(LaunchAgent) | 设置▸自启 开→注销重登 | plist 在(`plutil -lint` OK);重登后 mtdssd 常驻无窗 | T4 ✓(`launchctl bootstrap gui/501` → state=running 新 pid→bootout 进程回收→RPC 关=plist 删,全周期);真人登录流=协助⑥ |
| E4 | 检查更新 | 托盘▸检查更新 | 同 B8 三分支;应用内安装拒=「请到下载页手动更新」 | T5 ✓(btier e2e macos-aarch64 段编译+决策共用;烤入 URL=T12 实锤);菜单点击=协助⑥ |
| E5 | 剪切板全链 | Finder 复制文件/文字→入板;复制本机条目→Finder 粘贴;复制远端条目→退路;Alt+Shift+V 热键 | D1-D3 判据全过(mac 侧) | T10 ✓ 双设备五件(Finder 捕获 thumbs_n=1/文字双向/本机复制→Finder 粘贴落盘/退路双臂/热键分发链 FIRED+剪切板页拉起 uiclip.png);真人热键实按(合成键击不触发系统热键=harness 实锤)=协助⑦ |
| E6 | 通知 | 传输完成/退路拉取 toast | 横幅出(Synshu/mtdssd 归属) | T10 ✓(toast1-3.png;后台线程+asynchronous=true,T0 M4 坑规避);通知中心全文=系统授权(PENDING-USER) |
| E7 | GUI 桥两命令 | 剪切板卡「复制」本机文件→Finder 直贴;重命名卡 copy_text | 粘贴得真文件;文字落系统板 | T11 ✓(`clipboard.system_files` 读板逐字 MATCH;`system_set_text` 写面 PBPASTE_ASCII_MATCH;泵拍 oneshot 回路日志在) |

## §F 混跑矩阵(T14;spec §10;跨端行=实机验收面)

拓扑:Linux(testvm)/Mac mini ↔ Windows 生产对端(A/B 机 1.7.0 包)↔ 手机
(MIX3/iPhone 1.5.x)。全部行=PENDING-USER 实机(engine/UI 面已由 CI+波内任务
背书);判据三口径=md5 一致/卡面秒见/缩略图出。协助⑧(Win↔mac)/⑨(Win↔Linux↔手机)。

| # | 对端 | 步骤 | 判据 |
|---|---|---|---|
| F1 | Linux↔Win | 双向发 ≥10MB 文件(浏览勾选推送/收件箱) | md5 双端一致;任务抽屉完整(B4) |
| F2 | Mac↔Win | 同 F1 | 同 F1 |
| F3 | Win→Linux/Mac | Win 复制文字 | Linux/Mac 卡秒见(D1) |
| F4 | Linux/Mac→Win | 复制文字 | Win 秒见(D1) |
| F5 | Win→Linux/Mac | Win 截图入板 | Linux/Mac 卡面位图渲染(D4) |
| F6 | Linux/Mac→Win | 复制 PNG | Win 粘贴得图(D4) |
| F7 | Win→Linux/Mac | Win 复制文件 | Linux/Mac 条目入板+缩略图(D2) |
| F8 | Linux→Nautilus | 复制 Win 远端条目→Nautilus 粘贴 | FUSE 流式落地零预下载;多次粘贴不重下载(D3/协助④) |
| F9 | Mac→Finder | 复制 Win 远端条目→Finder 粘贴 | 退路落箱+真文件 URL 入板(D3) |
| F10 | 跨端 | Linux/Mac 树选 Win 目录→平铺缩略图 | 树+着陆+远端平铺缩略图出(C6-2 回填) |
| F11 | 手机→Linux/Mac | 手机相册授权→Linux/Mac 平铺 | 相册源缩略图出(C6-3 回填) |
| F12 | 手机↔各端 | 剪切板文字互拷 | 卡互见 |

## §G 退路门两例(T14;spec §11#6)

| # | 环境 | 步骤 | 判据 | 实测锚 |
|---|---|---|---|---|
| G1 | Linux FUSE 不可用(模拟:卸 `fuse3` 或 fusermount3 不在 PATH) | 复制远端文件条目;再复制文字/位图 | 文件条目**拒入板+toast「缺 FUSE」**;文字/位图**照常**(文件面禁用不降级预下载,spec §6.4) | T8 ✓ 门与词面(`file_paste_available()` 缺 FUSE→文件拒入板+toast;`ensure_mounted` None→toast「源暂时不可用」);T7 ✓ 退路门矩阵 `probe_from` 单测+门内 e2e 三臂;真机模拟=协助① |
| G2 | macOS 对端离线 | B 端断网→A 端「复制」远端条目 | toast「远端文件拉取失败,板不动」;系统剪切板不变(对照成功臂=落箱+写回) | T10 ✓ 终验双臂(失败:changeCount 52 不动+`error=设备离线`;成功:落箱 `inbox/剪切板/` n=2+板 52→53);单飞守卫/翻动守卫/panic-兜底=T10 评审修在码 |

## §H Wayland 尽力档观察段(T9;非验收路径,spec §12)

会话可开窗即可,剪切板走 T9 尽力档;差异逐条记录不返工。三层策略=装配期一次决策
(`decide_strategy` 纯函数矩阵钉死;探测 2s 有界死线防僵死 compositor,T9 评审修):

| # | 会话形态 | 预期 | 实测锚 |
|---|---|---|---|
| H1 | Wayland+XWayland(多数发行版缺省) | **桥模式**:启动日志「XWayland 桥模式(clipx11)」+热键已挂(grabbed=4)+「X11 剪贴板层就绪」 | T9 ✓(WSLg Weston:wl 探针 MissingProtocol 实测→桥;[A] 臂全绿) |
| H2 | Wayland 无 X(纯会话) | **Manual 降级**:日志「自动捕获降级为手动导入」;剪切板窗出「导入当前系统剪切板」钮;空态文案切手动版 | T9 ✓([B] 臂 `env -u DISPLAY`;ImportButton 条件渲染 SSR 3 例钉板) |
| H3 | X11 会话(验收路径) | clipx11 直走 | T8/T9 ✓([C] 臂;§D 主口径) |
| H4 | KDE/GNOME 47+(data-control 在场) | 日志「DataControl 剪贴板层就绪」;原生捕获/写回(copy_multi 双 MIME);**热键缺席留痕**(无全局热键协议,入口=主窗) | PENDING-USER=协助⑤(WSLg/CI 无 data-control compositor,运行时面不可运行验证;编译+决策矩阵已钉) |

观察项(记录不返工,spec §13#5):桥模式大位图性能边界;DataControl 开关关=提交面
拦截(读照常发生,不落 store);PasteBack 报价集相等近似守卫(T9 台账)。

## §I 回归(T14;spec §10)

| # | 面 | 判据 | 锚 |
|---|---|---|---|
| I1 | Windows 全套不回归 | cfg 门纪律:全波每任务 Windows workspace 全量绿(lib 441(T3)→1104/0(T8)→1107/0(T9));clippy `--all-targets -D warnings` 双净;现场抽核心=v4p2 手册 §A-§K 中登录/双向收发/预览/剪切板六项/更新安装链 | 全波逐任务报告 Windows 面;Windows 本波零行为变更(cfg 门内新增仅更新页「前往下载页」钮+设置 hint,两平台共用 UI) |
| I2 | CI 全矩阵 | v4p3 终态 CI 7/7 臂绿 | run 49525029887(T12 跟进终态;android/nat-matrix 既有时序 flake 经 rerun-failed 消红,票池在案)+ run 49535379862(T13 bump 1.7.0 后 7/7,4 轮 flake 换成员翻矩阵=非回归) |
| I3 | CLI tar 回归 | tar 两 job 构建语义零改(`package-tar.sh` 零触碰;T12 仅补三系统包 libgtk-3-dev/libfuse3-dev/libxdo-dev=编译环境面);tar 更新通道 fail-closed 设计态(不注入 PUBKEY);CLI 登录/收发/续传不破 | T12 裁定+演练 run 49507607770 build-linux/build-macos 绿;1.7.0 出包 run 同 job 绿(见 §前置) |
| I4 | tar 现场抽测 | 1.7.0 tar 在 Linux/Mac 实跑:解包→登录→收发一文件(md5) | macos tar **T14 代跑 ✓**(Mac mini 解包→mtdssd --no-tray 实跑「守护进程已启动」+更新通道 base=.invalid/pubkey=false=设计态日志;mtdss CLI help 正常;登录/收发链=v4p1 r70u field 实证+engine 零改);Linux tar=协助①⑨ |

## 实测记录(T6,2026-12-15)

| 环境 | 构建基 | 实测段 | 结果摘要 |
|---|---|---|---|
| WSLg(WSL2 Ubuntu 22.04,X11/GDK_BACKEND=x11) | 波内构建(v4p3 @T6,cargo build --release --features tauri/custom-protocol 裸二进制+MTDSSD_BIN) | §A2/§C1-1·1-2/§C2 两态/§C3/§C4/§C5/§C6-1 | 全绿:图片面板封面+分辨率探读(256×192);弹窗缩放 112%;视频缺件态 toast 词逐字(证据 burst-08.png)+装件态可播/seek(rp-15/motion/seek-1);PDF 面板封面+弹窗页码「第 2/2 页」;docx 图标门;文本弹窗;平铺缩略图(image 后端真图)。**波内差异修复一处:弹窗 nonce 导航 origin 平台化(popout.rs,§三.6 T1 预判的 mac 白屏点 Linux 实测同炸)** |
| Mac mini(26.3 arm64,GUI 域拉裸二进制+MTDSSD_BIN) | 波内构建(~/v4p3,同上构建法) | §A3 ✓;**功能面**:daemon hello logged_in/self platform=**macos**;回环 preview_open→raw(png magic/mp4 ftyp)+thumb(**JPEG**,unix 缩略图后端含视频海报)全 200 | **GUI 视觉面(PENDING-USER)**:screencapture 全臂「could not create image from display」(显示器熄屏/锁屏+Screen Recording TCC 无 sshd 授予,T0 期用户在场的授权现不在);用户解锁 Mac 会话后重跑 `artifacts/spike-v4p3/t6-mac-run.sh`(服务器/账号/daemon/登录/拉起全自动)+ 截屏即补(=协助⑪) |

## 1.7.0 交付出包记录(T14)

- **单源=release 派跑**:run **49552697909**(workflow_dispatch @ v4p3 `4bebf50`,
  七 job 全绿;dispatch 不建 GH Release(tag 门未触发)、publish 的 VPS 臂因
  deploy secrets 缺位按守卫 self-skip——零 VPS 写入、零 release 副作用)。
- **产物**:五件(Synshu_1.7.0_x64-setup.exe / Synshu_1.7.0_amd64.AppImage /
  Synshu_1.7.0_aarch64.dmg / mtdss-1.7.0-x86_64-linux.tar.gz /
  mtdss-1.7.0-aarch64-macos.tar.gz)+ 三 manifest(manifest.json /
  manifest-linux.json / manifest-macos.json,`mtdss-sign verify` OK ×3 在
  job 日志);sha256 全五件侧车+README 表=`artifacts/v4p3-field/`。
- **双 env 验证(T12 法,静态+运行时双落锤)**:①sha256 三方对齐——三 UI 件下载
  字节 == manifest `sha256`/`size` 字段(setup `ad4d9e97…`/AppImage `5b1ebab9…`/dmg
  `89d8aa48…`;Mac mini `shasum -a 256` 与侧车复对齐);②`mtdss-sign verify` 本地
  复验 ×3=「OK: signature valid for version 1.7.0」;③binary strings:AppImage/dmg
  内嵌 mtdssd 含更新基址 `https://www.mtdss.top/dl/synshu`+更新公钥 hex、
  `.invalid` 占位 0;两 tar 与 win setup 内嵌 mtdssd 无生产 URL/公钥(=代码字面仅
  `qr?t=`/`dl/#`,`/dl/synshu` 后缀串=UI job 注入独有判据);④**运行时实跑(Mac
  mini,GUI 域 kk 用户)**:dmg bundled mtdssd(--no-tray,tmp home)日志
  「更新通道配置(runtime env 覆盖优先,烤入值兜底) base=https://www.mtdss.top/dl/synshu
  pubkey=true」+「守护进程已启动」+home 建档,detach 净;tar mtdssd 同法实跑日志
  「base=https://mtdss-update.invalid **pubkey=false**」=tar fail-closed 设计态
  运行时直证;win setup 运行时面沿 runbook 266 挂账票(非本波回归)。GUI 主窗
  流=协助⑥(ssh 白窗族)。
- Windows setup 包更新面 fail-closed(runbook 266 既有裁定:build-windows 双
  env 烤入缺位=T12 发现的挂账票,非本波回归)。

## 实机协助清单(PENDING-USER 汇总,T14 台账;①-⑪⑬被正文引用,⑫/⑭=发布侧独立项)

| # | 项 | 怎么跑 | 回传什么 |
|---|---|---|---|
| ① | testvm 地址待提供(Ubuntu 24.04 GNOME **X11**) | 用户提供 ssh 地址;就绪后按 §A 依赖清单装齐 → 跑 §A/§B/§D/§G1 | A2/A4 截图+daemon 日志;§B 各行结果;§G1 模拟卸 fuse3 后的拒板 toast 截图 |
| ② | testvm 托盘视觉+菜单点击 | GNOME 顶栏看 S 图标→逐项点(B9) | 顶栏图标+菜单展开截图;点不动=daemon log 一段 |
| ③ | testvm 登录自启 | 设置▸自启 开→注销重登→`pgrep mtdssd` | `~/.config/autostart/synshu-daemon.desktop` 内容+重登后 pgrep/日志 |
| ④ | FUSE Nautilus 半项 | 跑 `artifacts/spike-v4p3/linux-for-user/run-spike.sh`(挂载→Nautilus 粘贴→卸载) | 脚本输出全文+落地文件 `ls -l`+粘贴过程截图 |
| ⑤ | 真桌面 DataControl 面(GNOME 47+/KDE Wayland) | Wayland 会话跑 daemon→复制文字/文件→看卡(H4) | 启动日志(层选择行)+捕获/写回前后卡面截图 |
| ⑥ | mac 真人 Finder 流 | Finder 双击 dmg 装→启动→登录→托盘菜单逐项点(T12 ssh 白窗族复核;E1/E2/E4) | 登录页截图+菜单展开截图+`pgrep mtdssd`+daemon 日志含「更新通道配置」行 |
| ⑦ | 真人热键 Alt+Shift+V | mac 真人按组合键(E5) | 剪切板页是否拉起(截图;不拉起=记 log) |
| ⑧ | Win↔mac 跨设备互传 | A/B 机与 mac 同账号:文字/文件/位图互拷(§F2-F9 mac 臂) | 双端卡面截图+md5 |
| ⑨ | Win↔Linux↔手机混跑 | §F 矩阵逐行 | 每行判据截图/日志(md5/卡面/缩略图) |
| ⑩ | Linux GUI Nautilus 复制→粘贴上传+copy_text | Nautilus 复制文件→剪切板页入板;重命名卡 copy_text(D2/E7 Linux 臂) | 入板缩略图截图+上传完成日志 |
| ⑪ | Mac GUI 预览截图轮 | 用户解锁 Mac 会话后跑 `artifacts/spike-v4p3/t6-mac-run.sh`(全自动) | burst 截图(登录页/预览窗;§C Mac 列回填) |
| ⑫ | TestFlight 1.7.0 上传 | Mac mini 走既有 ASC 通道(env 运行时拉钥匙串) | TestFlight build 号 |
| ⑬ | 官网 dl 页部署 | 按 `artifacts/dl-page/download-page-copy.md` 素材部署 VPS | live URL(含三锚点+apt 一行命令)可访问截图 |
| ⑭ | deploy secrets 三件 | repo secrets 配 MTDSS_DEPLOY_KEY/DEPLOY_HOST/DEPLOY_USER(若要 CI 自动发布 1.7.0 上线) | 配好后重派 release:publish 两 VPS 步 conclusion=success |
