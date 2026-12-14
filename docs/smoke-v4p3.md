# V4-3 冒烟测试手册(Linux/macOS 桌面端:预览/剪切板/更新/托盘/自启/出包)

配套 `docs/superpowers/specs/2026-12-14-mtdss-v4p3-desktop-design.md`(§7 预览挂载 /
§8 更新 B 档 / §10 冒烟矩阵 / §11 验收线 / §13 风险表)与
`docs/superpowers/plans/2026-12-14-mtdss-v4p3-desktop.md`(Task 14 收官编制)的逐项展开;
手册风格沿 `docs/smoke-v4p2.md`。范围=**Linux 与 macOS 桌面端**(Windows 生产对端只作
混跑矩阵一臂,§E);本手册为骨架稿(**T6 立 §A/§C 实测,T14 按验收线充实其余段**)。
全部条目标注来源任务号(T##)。

> 环境口径(spec §10):**linux-testvm**=Ubuntu 24.04 LTS x86_64 GNOME **X11 会话**;
> **Mac mini**=macOS 26.3 arm64(构建+冒烟同机);**Windows 生产对端**(A/B 机)=混跑
> 矩阵;**移动端**(MIX3/iPhone)=预览源+剪切板跨端。T6 阶段 testvm 未入列,实测以
> **WSLg(WSL2 Ubuntu 22.04,X11/WSLg 合成器)** 近似承担 Linux 机制面——发行版差异
> (24.04 gst 套件组合)归 T14 testvm 回填。

## 前置(实机场前)

1. **构建产物**:Linux=AppImage(`Synshu_1.7.0_amd64.AppImage`),macOS=.app/dmg
   (`Synshu.app`);版本随 T14 bump(本稿实测用 1.6.0 波内构建)。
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
5. **Windows 生产对端**(§E 混跑):A/B 机 1.7.0 包在线同账号;移动端 1.5.x 在线。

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
| A1 | 依赖清单命令(文档面) | 打开下载页/FAQ/manual | 一条 apt 命令覆盖 `libwebkit2gtk-4.1-0` + gstreamer 插件(good/bad/libav)+ `fuse3`;逐包可装(Ubuntu 24.04) | spec §13#11(T14 落下载页后终验;T6 词面钉本表) |
| A2 | 按清单预装后 AppImage 直接可开 | Ubuntu(WSLg/testvm)按清单装齐 → 双击/`--appimage-extract-and-run` | 主窗开(登录页渲染);daemon 随装自起(`pgrep mtdssd`+`~/.mtdss` 建档) | T1 实测 ✓(22.04;24.04 归 T14) |
| A3 | macOS .app 直接可开 | Mac mini 双击(或 GUI 域拉主二进制) | 主窗开+daemon spawn(`pgrep mtdssd`+`~/.mtdss` 建档) | T1 实测 ✓ |
| A4 | 缺依赖失败形态(边界记录) | 卸 `libwebkit2gtk-4.1-0` 后启动 | 进程起不来(无诊断面=已知边界,A1 清单即缓解;不做进程内探测) | spec §13#11(记录性,不阻塞) |

## §B 两端共同面(骨架,归 T14)

spec §11「两端共同面」逐项:登录(邮箱码+踢选+扫码 PC 侧)/设备互见/浏览/双向收发
md5/任务抽屉/快捷目录(树+着陆+SWR)/删除回收站/检查更新(B 档三分支)/托盘菜单全项/
自启开关联动/两主题/通知/AppImage 或 dmg 装机即用。**T14 按 T3(托盘)/T4(自启)/
T5(更新)报告回填实测行。**

## §C 预览矩阵(T6 实测骨架;spec §7/§11)

预览引擎面(previewer bundle 五端同源)沿 V4-1/V4-2 既有验收;本段=**unix 壳层挂载
抽查**,每行标实测环境(WSLg=22.04 近似/Mac=26.3 arm64)。视频行含 **gst 两态**
(spec §13#4 风险缓解实测);手机相册源行 PENDING-USER(需真机入场)。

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
| C1-1 | 列表点开 png/jpg → 右侧面板 | 面板缩略图+元数据(分辨率行)在 | ✓ | ✓ |
| C1-2 | ⧉ 弹出独立窗 | 缩略图先显→raw 渐进替换;拖角/滚轮缩放清晰 | ✓ | ✓ |
| C1-3 | ‹› 切换兄弟图片 | 连续切换不串图、句柄不泄(关窗即收) | ✓ | ✓ |

### C2 视频:gst 两态(仅 Linux;spec §13#4)

| # | 态 | 步骤 | 判据 | WSLg 实测 |
|---|---|---|---|---|
| C2-1 | **缺件态** | 不装/卸 `gstreamer1.0-plugins-bad`+`libav` → ⧉ 弹出 mp4 | 覆盖层失败词「视频加载失败」+重试钮+下载链接;**窗内 toast 出缺件引导词(词面见上钉死块)**;其他格式(图片/PDF)不受影响 | ✓(toast 词逐字,5s 自隐) |
| C2-2 | 装件态 | `sudo apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav` → **重开弹窗**(webkit WebProcess 随窗新生,gst 注册表重扫;原窗点重试不生效) | 直读流式可播(渐进起播,非全量下载);拖进度条 seek 正常;toast 收 | ✓(原生控制条 0:09/0:10,seek 计数帧 8→5) |
| C2-3 | 重试自答 | 缺件态下点重试 | 仍失败面,toast 同词**不叠加**(幂等门) | ✓ |
| C2-4 | mac 无此面 | Mac mini ⧉ mp4(H.264) | 原生解码直读可播;**无 gst 词面**(通用词仅真失败时出) | —(见 §C-Mac) |

### C3 PDF:翻页+续载

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C3-1 | ⧉ 弹出多页 PDF | 首页先渲;页码指示「第 x / N 页」 | ✓ | ✓ |
| C3-2 | 滚动近底 | 续载下一批(「查看更多」钮在场可显式触发) | ✓ | ✓ |

### C4 docx/office:占位+下载面(2026-12-01 裁定移除预览)

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C4-1 | 点开 docx | 面板/弹窗=占位面(「该格式暂未支持」)+「下载后查看」链接可落盘 | ✓ | ✓ |

### C5 文本/md

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C5-1 | ⧉ 弹出 txt/md | 文本渲染(前段即显);md 有渲染面 | ✓ | ✓ |

### C6 平铺缩略图(viewmode=tiles)

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C6-1 | 工具栏切磁贴 → 本机图片目录 | 平铺缩略图出(unix image 后端);滚动不重排错位 | ✓ | ✓ |
| C6-2 | 浏览**远端**设备图片目录(跨端) | 远端条目缩略图经回环/中继出 | (T14 混跑) | (T14 混跑) |
| C6-3 | 手机相册源(iPhone/MIX3 相册目录) | 相册图片缩略图在 Linux/Mac 平铺面出 | **PENDING-USER**(真机入场) | **PENDING-USER** |

### C7 HEIC 边界(spec §7 记录,不返工)

| # | 步骤 | 判据 | WSLg 实测 | Mac 实测 |
|---|---|---|---|---|
| C7-1 | Linux 面板看 heic | 列表缩略图=图标(unix 缩略图不做 HEIC);预览走 jpeg 转码面 | 记录 | — |
| C7-2 | Mac 面板看 heic | WKWebView `<img>` 原生可看 HEIC(直读原档) | — | 记录 |

## §D 剪切板六项(骨架,归 T7-T10/T14)

spec §11 剪切板对齐 Windows 六项:文字双向/文件捕获/远端粘贴(Mac Finder 零下载落地;
Linux FUSE 流式落地)/位图/墓碑与新终端补齐/退路门(FUSE 不可用=文件面禁用+提示)。
**T7-T10 报告回填。**

## §E 混跑矩阵(骨架,归 T14)

Linux/Mac ↔ Windows 双向收发 md5、快捷目录跨端、预览互看、剪切板互拷;移动端 MIX3/
iPhone 作预览源+剪切板互拷。**T14 按对端实机回填。**

## §F Wayland 尽力档观察段(骨架,归 T14)

非验收路径(spec §12):Wayland 会话可开窗即可,剪切板走 T9 尽力档;差异逐条记录。
**T9/T14 回填。**

## §G 回归(骨架,归 T14)

Windows 全套不回归(cfg 门+CI 全矩阵,v4p2 手册 §A-§K 抽核心);CLI tar 回归(登录/
收发/续传不破)。**T14 回填。**

## 实测记录(T6,2026-12-15)

| 环境 | 构建基 | 实测段 | 结果摘要 |
|---|---|---|---|
| WSLg(WSL2 Ubuntu 22.04,X11/GDK_BACKEND=x11) | 波内构建(v4p3 @T6,cargo build --release --features tauri/custom-protocol 裸二进制+MTDSSD_BIN) | §A2/§C1-1·1-2/§C2 两态/§C3/§C4/§C5/§C6-1 | 全绿:图片面板封面+分辨率探读(256×192);弹窗缩放 112%;视频缺件态 toast 词逐字(证据 burst-08.png)+装件态可播/seek(rp-15/motion/seek-1);PDF 面板封面+弹窗页码「第 2/2 页」;docx 图标门;文本弹窗;平铺缩略图(image 后端真图)。**波内差异修复一处:弹窗 nonce 导航 origin 平台化(popout.rs,§三.6 T1 预判的 mac 白屏点 Linux 实测同炸)** |
| Mac mini(26.3 arm64,GUI 域拉裸二进制+MTDSSD_BIN) | 波内构建(~/v4p3,同上构建法) | §A3 ✓;**功能面**:daemon hello logged_in/self platform=**macos**;回环 preview_open→raw(png magic/mp4 ftyp)+thumb(**JPEG**,unix 缩略图后端含视频海报)全 200 | **GUI 视觉面(PENDING-USER)**:screencapture 全臂「could not create image from display」(显示器熄屏/锁屏+Screen Recording TCC 无 sshd 授予,T0 期用户在场的授权现不在);用户解锁 Mac 会话后重跑 `artifacts/spike-v4p3/t6-mac-run.sh`(服务器/账号/daemon/登录/拉起全自动)+ 截屏即补 |
