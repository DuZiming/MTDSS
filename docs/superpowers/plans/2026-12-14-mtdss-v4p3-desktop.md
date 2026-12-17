# V4-3 Linux/macOS 图形端 实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把现有 Windows 桌面端(Synshu,Tauri+daemon)落到 Linux(AppImage,X11 验收/Wayland 尽力)与 macOS(arm64 dmg),功能面对齐 Windows 并挂载 V4-1 预览器与 V4-2 剪切板(含 FUSE 文件粘贴/macOS 承诺粘贴),版本 1.7.0。

**Architecture:** 系统层(托盘/自启/系统剪贴板/FUSE/热键/更新检查)全部留在 daemon(Windows 架构平移,`opts.tray` 同门);UI 壳只做跨平台打包与两桥命令换 RPC;剪切板引擎中立核零改,新增 `clipx11.rs`/`clipmac.rs`/`clipfuse.rs` 平台层消费既有 `ClipCmd` 单槽;FUSE 读复用预览回环的 handle 级 Range 读原语;更新走 B 档(check-only+跳下载页)。

**Tech Stack:** Rust workspace(daemon/ipc/mtdss-sign)+ React/Tauri v2 壳(ui/src-tauri)+ x11rb/fuser/wl-clipboard-rs(Linux)+ objc2-app-kit/Carbon(macOS)+ GitHub Actions(ubuntu/macos runner)。

**Spec:** `docs/superpowers/specs/2026-12-14-mtdss-v4p3-desktop-design.md`(main@02d0d19;执行者必读,本计划从 spec 立论)

## Global Constraints

- **引擎契约零改**:core/proto 传输面不动;proto 零改;golden 仅随 T13 版本 bump 例行 REGEN。
- **Windows 零回归**:所有任务收尾跑 `cargo test --workspace` + `cargo clippy --workspace --all-targets -- -D warnings`(Windows 本机与 WSL 双侧);Windows 行为只在 cfg 门内新增。
- **环境纪律**:跑 workspace 测试前 `unset http_proxy https_proxy MTDSS_UPDATE_URL MTDSS_SIGNALING_URL`(本机 shell 全局残留 env 会劫持);禁 `cargo fmt`;WSL 调起一律「脚本落盘 + `MSYS_NO_PATHCONV=1 wsl.exe bash /mnt/c/…`」,`CARGO_TARGET_DIR` 落 WSL 原生 fs;**ui vitest 必须从 PowerShell 原生跑**(git-bash 下 worker 碎裂恒红)。
- **出包双 env 纪律**:凡出带更新通道的 AppImage/dmg,构建环境必须带 `MTDSS_UPDATE_URL=https://www.mtdss.top/dl/synshu` + `MTDSS_UPDATE_PUBKEY=<update-pub.hex>`,产物内 mtdssd 二进制 grep 双串验证(漏 pubkey=「更新未配置」fail-closed)。
- **本地验证 UI exe 教训**:裸 `cargo build` 的 ui 二进制无 custom-protocol→白死;必须 `npx tauri build` 或 `--features tauri/custom-protocol`;改前端后必须先 `npm run build` 重出 dist 再编 Rust。
- **tar CLI 行为零改**:`package-tar.sh`/README 面不动(仅 T13 增 GUI 指引段);tar 不注更新 env。
- **CLI tar daemon 无 `--tray` 即无系统层**(与 Windows 同门);测试 daemon(e2e)恒 `tray:false`,不得真写系统剪贴板/抢热键(仓库纪律:测试零机器副作用)。
- 冒烟环境铁律:testvm=Ubuntu 24.04 GNOME **X11 会话**;macOS=Mac mini(macOS 26.3,`ssh mac`,构建前 `source ~/mtdss-env.sh` + `security unlock-keychain` 见 docs/dev-mac-mini.md)。
- 版本号全程 1.6.0,直到 T13 统一 bump 1.7.0(四处版本文件+lock×2+移动端联动)。

## Review Focus

1. **自写回声**:unix 写板(autosync/copy)被自家捕获层再捕获→重复推送循环。期望=回声表命中零入板。测试钉在 T8(`echo_table_hits_self_write_never_captures`)与 T10(`clipmac` 同款纯表测试复用 T8 抽出的纯模块)。
2. **FUSE 读挂起**:源端离线/传输停滞时文件管理器 read 阻塞无界。期望=有界超时→EIO,daemon 不锁死。测试钉在 T7(`fuse_read_timeout_maps_to_eio`)。
3. **headless/无显示启动**:无 DISPLAY/Wayland(或 CLI tar `--tray` 误开)时系统层线程不得 panic/阻塞 daemon 主链。期望=warn+降级,daemon 照常服务。测试钉在 T8(`clipx11_starts_headless_degrades_to_disabled` 纯探测函数+spawn 容错测试)与 T9(策略纯函数)。
4. **更新检查失败三分支**:manifest 404/验签失败/网络断。期望=「检查更新失败」状态,不崩、不误报新版本、不自动重试风暴。测试钉在 T5(复用 Windows update e2e 的假 manifest 手法,WSL 跑 unix 臂)。(裁定修正:404→idle 非 failed——T5 ruling 三方互证;update_btier_e2e 场景②已钉)
5. **gnome-copied-files 的 cut 标记**:捕获/两桥 RPC 读到 `cut\n…` 时。期望=拒收 cut(只认 copy),不把剪切当复制入板。测试钉在 T8(`parse_gnome_copied_files_rejects_cut`)与 T11(RPC 面同谓词复用)。

---

### Task 0: 尖刺——Mac mini AppKit 四判据 + testvm FUSE 三判据(spec §4)

**Files:**
- Create(不入库): `artifacts/spike-v4p3/mac-spike/`(cargo bin,objc2-app-kit)、`artifacts/spike-v4p3/fuse-spike/`(cargo bin,fuser)、`artifacts/spike-v4p3/report.md`
- Modify: `docs/superpowers/specs/2026-12-14-mtdss-v4p3-desktop-design.md`(§4 判据结果注记)

**Interfaces:**
- Produces: 尖刺报告四+三判据结论;决定 T3/T10 走主线还是退路(托盘/承诺/通知),结论回写 spec §4 注记行。

- [ ] **Step 1: 写 mac 尖刺 bin**(抛掷代码,零测试):单线程 NSApplication runloop + ①NSStatusItem 菜单项可点 ②NSPasteboard changeCount 轮询打印文字变化 ③`writeObjects` 写 NSFilePromiseProvider(两文件,一本地一「假远端」延迟 3s 写出)④`mac-notification-sys` 投一条通知。推 Mac mini(`git push macmini` 裸仓中继或 scp,按 docs/dev-mac-mini.md 通道),`ssh mac` 构建运行(先 `source ~/mtdss-env.sh` + `security unlock-keychain`)。
- [ ] **Step 2: Mac 判据记录**:Finder 粘贴承诺文件落地(原生进度)✓/✗;托盘可点 ✓/✗;通知呈现 ✓/✗(不呈现则二试:mtdssd 副本置任一 .app Contents/MacOS 内再投)✓/✗;changeCount 轮询捕获 ✓/✗。逐项写 report.md。
- [ ] **Step 3: 写 fuse 尖刺 bin**:fuser 挂 `~/.mtdss/spike-mnt`,两个静态文件(一个即时、一个 read 阻塞 3s 再回);URI list 写 X11 剪贴板(x11rb set_selection_owner)。
- [ ] **Step 4: testvm 判据记录**:部署执行(ssh 可达则远程;否则交用户跑脚本回传日志):Nautilus 粘贴流式落地 ✓/✗、`fusermount3 -u` 干净卸载 ✓/✗、kill -9 后残留挂载下次启动 `-u -z` 自愈 ✓/✗。写 report.md。
- [ ] **Step 5: 回写 spec §4 注记**(判据结果+采用的路线/退路),commit(spec 单文件)。

### Task 1: Tauri 壳平台拆分——两端本地构建开主窗

**Files:**
- Create: `ui/src-tauri/tauri.windows.conf.json`、`ui/src-tauri/tauri.linux.conf.json`、`ui/src-tauri/tauri.macos.conf.json`(平台覆盖:resources/targets/图标)
- Modify: `ui/src-tauri/tauri.conf.json`(收公共面: productName/windows 公共/CSP)、`ui/src-tauri/Cargo.toml`(平台条件依赖如需)、`ui/src-tauri/src/main.rs:2`(windows_subsystem 门已是,核对)、`ui/src-tauri/src/popout.rs:89-99`(diag_log 的 `%USERPROFILE%` → `dirs::home_dir()`)、`ui/src-tauri/src/ipc_bridge.rs:982-1005`(bring_to_front:topmost 闪置 800ms 为 Windows 特调,unix 臂改原生 `set_focus`+`show`——传输窗唤起置前面)
- Test: 既有 ui vitest 全绿(不新增)+ 双端构建冒烟

**Interfaces:**
- Produces: `tauri.linux.conf.json`(bundle.resources=`../../target/release/mtdssd`;targets=["appimage"])、`tauri.macos.conf.json`(resources 同;aarch64;targets=["dmg"];icons 含 icon.icns);Windows 资源(exe/三 DLL/synshu.ico)挪 `tauri.windows.conf.json`——后续 T12 release 管线直接消费此拆分。

- [ ] **Step 1: 生成 unix 图标集**:`npx tauri icon brand/exported/icon-1024.png`(源资产核对存在;产 icns/png 全套入 `ui/src-tauri/icons/`)。
- [ ] **Step 2: 拆配置**:按 Interfaces 三文件落地;主 conf 留公共(CSP 的 `http://127.0.0.1:*` 保留;核对 unix 上 tauri IPC/资产 origin 与 CSP 兼容——先跑起来再看 console 报错)。
- [ ] **Step 3: WSL 本地构建开窗**:WSL 装 `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev build-essential libssl-dev libxdo-dev`(一次);`npm ci && npm run build` 后 `npx tauri build --bundles appimage`(或 dev 档 `npx tauri dev` 经 WSLg);判据=主窗开、登录页渲染、IPC 命令通(连接 daemon——WSL 内 spawn mtdssd 需先 `cargo build -p mtdss-daemon`,spawn 走 find_daemon_bin 同目录规则,核对 AppImage 内布局成立)。
- [ ] **Step 4: Mac mini 本地构建开窗**:`ssh mac` 同步码(裸仓 fetch+临时 worktree,不动 ~/mtdss-ios)、装 node(brew,若缺)、`npm ci && npm run build && npx tauri build --bundles app`(先 dmg 后续 T12);判据=主窗开(VNC/`screencapture` 截图回传核对)、daemon spawn 通。
- [ ] **Step 5: 回归**:Windows `npx tauri build`(NSIS 路不动)绿 + PowerShell `npx vitest run` 全绿。
- [ ] **Step 6: Commit**(`feat(v4p3): tauri 壳平台拆分,Linux/macOS 本地构建开窗`)。

### Task 2: CI 编译/测试门——ui job 扩 ubuntu,macOS host check 并入 ios job

**Files:**
- Modify: `.github/workflows/ci.yml`(ui job matrix 扩 `ubuntu-latest` + apt 依赖步骤;ios job 增 daemon+src-tauri host cargo check)

**Interfaces:**
- Consumes: T1 的平台拆分(ubuntu 上 src-tauri cargo check 可解 tauri.conf)。
- Produces: CI 上 unix 编译门常驻(后续所有 cfg(unix) 任务的红绿都在这暴露)。

- [ ] **Step 1: ui job 改 matrix**(`os: [windows-latest, ubuntu-latest]`;ubuntu 臂 apt 装 `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libxdo-dev libssl-dev`;npm registry 改写步骤两臂共用;bundle resources 前置 build 逻辑沿 Windows 序)。
- [ ] **Step 2: ios job 增 host check**:macos-26 runner 上追加 `cargo check -p mtdss-daemon` + `cargo check --manifest-path ui/src-tauri/Cargo.toml`(npm ci+build 前置同 ui job 手法;macOS 分钟费率考虑,不加 vitest)。
- [ ] **Step 3: 推分支跑 CI 六 runner 全绿**(本地先过:`cargo check -p mtdss-daemon` WSL + Windows ui job 等价命令)。
- [ ] **Step 4: Commit**(`ci(v4p3): ui job 扩 ubuntu + macos host 编译门`)。

### Task 3: daemon 托盘 unix 装配 + uilaunch unix

**Files:**
- Modify: `crates/daemon/src/tray.rs`(新增 `#[cfg(all(unix, not(any(target_os="android", target_os="ios"))))]` 装配:Linux SNI / macOS NSStatusItem;菜单接线复用既有 muda 结构与纯函数)、`crates/daemon/src/lib.rs:680-705`(spawn_tray 门从 `cfg(windows)` 扩到桌面三平台;clipwin 启动门仍 Windows)、`crates/daemon/src/uilaunch.rs`(unix 定位:当前 exe 同目录 Synshu 二进制;`--clipboard-page/--update-page` 路由旗标沿 Windows)、`crates/daemon/Cargo.toml`(tray-icon unix feature/libayatana 运行时注释)
- Test: `crates/daemon/tests/tray_logic.rs`(新增 unix 纯函数用例)

**Interfaces:**
- Consumes: `state: Arc<DaemonState>`、`quit_tx`;纯函数 `tray_icon_png/tray_tooltip/update_check_outcome` 既有。
- Produces: `tray::spawn_tray(state, quit_tx) -> anyhow::Result<TrayHandle>` 签名三平台一致(T0 若裁定托盘退 UI 进程,则本任务缩为「libayatana 探测+SNI 缺席=无托盘模式」+spec 注记,菜单面归 UI——以尖刺报告为准)。

- [ ] **Step 1: 写失败测试**(tray_logic.rs):unix 资产选择纯函数——Linux 恒白资产(顶栏恒深,`light=false` 输入应仍选白系)、macOS template 首选逻辑;uilaunch unix 定位纯函数(AppImage 挂载点路径/.app MacOS 目录→同目录 ui 名)。
- [ ] **Step 2: WSL 跑红** → 实现(装配体:专属线程;Linux 走 tray-icon SNI;macOS NSApp runloop 线程,模式沿 T0 尖刺)→ **绿**。
- [ ] **Step 3: 编译门**:`cargo check -p mtdss-daemon`(WSL)+ clippy 双侧净。
- [ ] **Step 4: testvm 实机**:GNOME 顶栏图标出现、菜单全项可点(打开主窗/登录登出/设置子菜单/检查更新(此任务=失败分支占位)/退出优雅)。不行则记录退路。
- [ ] **Step 5: Commit**(`feat(v4p3): daemon 托盘 unix 装配(SNI/NSStatusItem)+uilaunch unix`)。

### Task 4: 自启 unix——XDG .desktop(抽取稳定路径)+ LaunchAgent + 失效清扫

**Files:**
- Modify: `crates/daemon/src/api.rs:2900-2964`(`registry_set_autostart` 的 `cfg(not(windows))` 空实现换真身;纯函数独立)、新增 `crates/daemon/src/autostart_unix.rs`(desktop/plist 内容生成、AppImage 挂载点判定、抽取与版本戳、失效清扫)
- Test: `crates/daemon/tests/autostart_unix.rs`(纯函数跨平台测)

**Interfaces:**
- Consumes: settings.autostart RPC 语义不变(`state.set_autostart` 同路)。
- Produces: `autostart_unix::{desktop_entry_content, plist_content, is_ephemeral_mount, extract_mtdssd_stable, sweep_stale}`;稳定路径 `~/.local/opt/synshu/mtdssd`+`mtdssd.version` 戳;`.desktop`=`~/.config/autostart/synshu-daemon.desktop`;plist=`~/Library/LaunchAgents/top.mtdss.synshu.plist`。

- [ ] **Step 1: 写失败测试**:desktop 内容(Exec 引号包裹+`--tray`)、plist 内容(Program 路径+RunAtLoad)、`is_ephemeral_mount("/tmp/.mount_Xyz/AppRun")=true / ("/usr/bin")=false`、needs_extract(版本戳不等→true)、清扫清单(Exec 指向不存在路径→删)。
- [ ] **Step 2: 跑红 → 实现 → 绿**(写文件动作 `#[cfg(not(test))]`,测试只测纯函数)。
- [ ] **Step 3: 实机**:testvm 开自启→重登录无窗口、托盘在;AppImage 换版本→重抽;Mac mini 同验(LaunchAgent)。
- [ ] **Step 4: workspace 全量绿(双侧)+ Commit**(`feat(v4p3): unix 开机自启(XDG/LaunchAgent+mtdssd 稳定路径抽取)`)。

### Task 5: 更新 B 档——check-only 落地 + UI 跳转 + mtdss-sign URL 段参数化

**Files:**
- Modify: `crates/daemon/src/update.rs`(拆 `#![cfg(windows)]` 为:公共核 UpdateConfig/manifest fetch+verify+compare/state(三平台)+ `cfg(windows)` 安装臂(apply/spawn/boot marker 原样);`cfg(unix)` check-only + `platform_key()`/`UPDATE_DIR` 常量 linux-x86_64→`linux`、macos-aarch64→`macos`)、`crates/daemon/src/api.rs:2852-2898`(`UNSUPPORTED_PLATFORM` shim 退役换真 check/state;unix apply=Err(带「请到下载页手动更新」词面))、`crates/daemon/src/lib.rs`(update_task 装配扩 unix;自动安装档 unix 不呈现)、`crates/mtdss-sign/src/main.rs:189`(`/win/` 硬编码→`--url-segment` 参数,缺省 `win` 兼容)、`ui/src/`(检查更新提示「发现新版本 X」→「前往下载页」按钮→`tauri-plugin-opener` 开 `https://www.mtdss.top/dl/#linux`/`#macos`)
- Test: `crates/daemon/tests/update_btier_e2e.rs`(unix,本地假 manifest 服务器);`crates/mtdss-sign` 既有测试扩 url 段;ui vitest(提示+按钮渲染)

**Interfaces:**
- Consumes: `UpdateConfig{base_url,ca,pubkey,current}`/`production()` env 双注入;`EV_UPDATE` 事件面。
- Produces: `update::platform_key() -> &'static str`;`check(force)` 返回 json 结构沿 Windows(有新版含 url);UI 消费同事件。托盘「检查更新」三分支在 T3 菜单上自动接通。

- [ ] **Step 1: 写失败测试**:mtdss-sign url 段(linux 段→`/linux/<ver>/` URL);update B 档 e2e(WSL:假 HTTP manifest 指新版本→check 返回有新版;404→失败态;篡改签名→失败态且不误报)。
- [ ] **Step 2: 跑红 → 实现(拆模块+常量+shims 退役+UI 钮)→ 绿**。
- [ ] **Step 3: Windows 回归**:update e2e 既有面全绿(拆分不动安装臂语义);双 env 构建口径本地验(可选)。
- [ ] **Step 4: workspace+ui 全量绿 + Commit**(`feat(v4p3): 更新 B 档 unix check-only+跳下载页+mtdss-sign url 段参数化`)。

### Task 6: 预览挂载——gstreamer 缺件降级提示 + unix 验证清单

**Files:**
- Modify: `ui/src/`(视频元素 error 事件→toast「缺少视频解码组件(H.264):sudo apt install gstreamer1.0-plugins-{good,bad} gstreamer1.0-libav」,仅桌面 linux 平台词面;mac 无此面)、`docs/smoke-v4p3.md` 先立骨架(预览矩阵段落归 T14 充实)
- Test: ui vitest(error→提示映射纯函数)

**Interfaces:**
- Consumes: 回环 `/f/{h}/raw`、unix 缩略图后端、previewer.js(全部既有,零改预期)。

- [ ] **Step 1: vitest 失败测试**(平台×错误码→文案映射)→ 实现 → 绿。
- [ ] **Step 2: WSLg/testvm 实机预览抽查**:图片渐进/缩放、PDF 翻页、docx、平铺缩略图(手机相册源);视频在装件后直读流式可播、卸件后提示走通。发现差异→修(预期为壳层小面)。
- [ ] **Step 3: Commit**(`feat(v4p3): webkit2gtk 视频缺件降级提示+unix 预览验证`)。

### Task 7: FUSE 子系统(clipfuse)

**Files:**
- Create: `crates/daemon/src/clipboard/clipfuse.rs`
- Modify: `crates/daemon/src/clipboard/mod.rs`(模块注册 cfg 门)、`crates/daemon/Cargo.toml`(`fuser`,`[target.'cfg(target_os="linux")'.dependencies]`)、`crates/daemon/src/preview/loopback.rs`(仅抽内部访问缝:handle 级 Range 读函数提为 `pub(crate)`(如 `pub(crate) async fn ranged_read(handle,&range)->…`,以现私有名为准重构,不改行为))
- Test: `crates/daemon/src/clipboard/clipfuse.rs` 内联单测(纯函数)+ `crates/daemon/tests/clipfuse_e2e.rs`(env 门 `MTDSS_FUSE_TESTS=1` 且 `/dev/fuse` 在场才跑)

**Interfaces:**
- Consumes: `ClipEntry`(files 条目元数据:name/size/rel 结构)、loopback handle Range 读、ctrl 面远端拉流。
- Produces: `clipfuse::{ensure_mounted(entry) -> Option<Vec<PathBuf>>`(复制入板时 X11/mac 层要 URIs 的来源)、`file_paste_available() -> bool`(退路门,启动探测 `/dev/fuse`+`fusermount3` PATH)、`shutdown_unmount()`/启动自愈;挂载点 `~/.mtdss/clipfuse/<entry-id 短码>/`。

- [ ] **Step 1: 写失败测试**:条目→fs 树映射纯函数(嵌套 rel/重名/墓碑后 ENOENT 语义);可用性探测纯函数(mock 输入);e2e(门内):挂载→读静态臂→EIO 超时臂(源不存在,超时 30s 有界)→卸载零残留。
- [ ] **Step 2: 跑红 → 实现**(fuser 单线程 session 线程;read 走 ranged_read;daemon shutdown 挂 fusermount3 -u;启动 mtab 扫残留 `-u -z`)→ 绿。
- [ ] **Step 3: workspace 全量绿(双侧;e2e 在 WSL 带门跑)+ Commit**(`feat(v4p3): 剪切板 FUSE 按需挂载子系统`)。

### Task 8: X11 剪贴板系统层(clipx11)——捕获/写回/热键

**Files:**
- Create: `crates/daemon/src/clipboard/clipx11.rs`(连接线程:XFixes 事件捕获+读取序+SelectionRequest 写回服务+XGrabKey 热键;自写回声表纯模块抽出)、`crates/daemon/src/clipboard/clip_parse.rs`(纯解析:gnome-copied-files copy-only、text/uri-list、目标偏好序——三平台共用)
- Modify: `crates/daemon/src/lib.rs`(clipwin 启动门旁增 unix 对等:`#[cfg(all(target_os="linux", …))] clipx11::start(state)` 同 `opts.tray` 门)、`crates/daemon/Cargo.toml`(`x11rb`)
- Test: `clip_parse.rs` 内联单测(跨平台跑);`crates/daemon/tests/clipx11_xvfb.rs`(env 门 `MTDSS_X11_TESTS=1` 且 DISPLAY 在场;测试进程用第二个 x11rb 连接扮「其他应用」set_selection_owner 模拟复制)

**Interfaces:**
- Consumes: `state.clip_cmd_take()` 单槽恰一次(与 clipwin 同契约)、`write_cmd_for(store,entry)`、`build_text_entry`/`build_files_entry_with_thumbs`(thumbs 走 unix image 后端)、`clipfuse::ensure_mounted`(远端文件条目写板=URIs;不可用→文件拒入板+toast 事件)、`uilaunch`(热键开剪切板窗)。
- Produces: `clipx11::start(state) -> bool`;回声表纯模块 `echo_local`(T10 复用)。

- [ ] **Step 1: 写失败测试**:clip_parse(copy 门/uri 解析/偏好序 files→image→text 与 Windows 三序同构);echo_local(自写命中零捕获);Xvfb e2e(门内):外部连接设文字 selection→捕获入板→store 见条目;写回(SetText)后自家不再捕获。
- [ ] **Step 2: 跑红(WSL+Xvfb:`apt install xvfb`,`xvfb-run -a cargo test …`)→ 实现 → 绿**。
- [ ] **Step 3: headless 降级**:无 DISPLAY 启动=warn+disabled(测试钉探测纯函数);`cargo check -p mtdss-daemon` WSL+macOS(T2 门)净。
- [ ] **Step 4: testvm 实机**:Nautilus 复制文件→入板(缩略图);Win 复制文字→当前卡秒见;autosync 双开关联动;复制远端条目→Nautilus 粘贴流式落地(T7 联通)。
- [ ] **Step 5: workspace 全量绿 + Commit**(`feat(v4p3): X11 剪贴板系统层(捕获/写回/热键+FUSE 接线)`)。

### Task 9: Wayland 尽力档 + 手动导入降级

**Files:**
- Create: `crates/daemon/src/clipboard/clipwayland.rs`(策略探测:ext-data-control/wlr-data-control 可用性 wl-clipboard-rs 探测→XWayland 桥(WAYLAND_DISPLAY 在+X 连通→复用 clipx11)→手动导入模式)
- Modify: `crates/daemon/src/lib.rs`(启动装配:linux 桌面三策略择一)、`ui/src/`(剪切板窗增「导入当前系统剪切板」钮,仅手动模式显;RPC 复用 T11 的 system 读取)、`crates/daemon/Cargo.toml`(`wl-clipboard-rs`,feature 最小面)
- Test: 策略纯函数单测(env+探测结果→Strategy 枚举);ui vitest(按钮条件渲染)

**Interfaces:**
- Consumes: T8 的 clipx11(桥模式整体复用);`Strategy::{DataControl, XwaylandBridge, Manual}`。
- Produces: 手动导入 RPC 面挂 T11 命名空间(先 stub 后接)。

- [ ] **Step 1: 失败测试**(策略决策表:纯 Wayland 无协议→Manual;有 data-control→DataControl;WAYLAND_DISPLAY+X 可连→XwaylandBridge)→ 实现 → 绿。
- [ ] **Step 2: ui 钮 vitest 红→绿**。
- [ ] **Step 3: 实机(testvm 切 Wayland 会话一次性验证)**:桥模式捕获通则记录;不通=Manual 面可用+提示文案。回 X11 会话。
- [ ] **Step 4: 全量绿 + Commit**(`feat(v4p3): 剪切板 Wayland 尽力档+手动导入降级`)。

### Task 10: macOS 剪贴板系统层(clipmac)——NSPasteboard/承诺/Carbon

**Files:**
- Create: `crates/daemon/src/clipboard/clipmac.rs`(AppKit 线程(T0 模式):changeCount 轮询捕获(file-url 数组→PNG/TIFF→text 三序,clip_parse 共用)+写回服务(SetString/PNG 写)+**远端文件条目=NSFilePromiseProvider writeObjects**;本机条目=真 file-url 数组)+ Carbon RegisterEventHotKey Alt+Shift+V
- Modify: `crates/daemon/src/lib.rs`(启动门 `cfg(target_os="macos")` 同 opts.tray)、`crates/daemon/Cargo.toml`(`objc2`/`objc2-app-kit`/`objc2-foundation`,版本沿尖刺裁定)
- Test: 纯函数单测(读取序复用 clip_parse 测试面;echo_local 复用);装配=macOS runner 编译门(T2)+Mac mini 实机

**Interfaces:**
- Consumes: `state.clip_cmd_take()` 单槽、`write_cmd_for`、`clip_parse`、`echo_local`、`uilaunch`。
- Produces: `clipmac::start(state) -> bool`。(T0 若裁定承诺退化→本任务远端文件臂改为「下载落收件箱后真文件入板」路径,其余同。)

- [ ] **Step 1: 纯面测试红→绿**(三序/回声/承诺 vs 真文件判定=origin_device 是否本机)。
- [ ] **Step 2: 实现装配**(T0 尖刺码为骨架搬入;PNG 归一入 blob 沿 spec §6.2)。
- [ ] **Step 3: Mac mini 实机**:Finder 复制文件→入板;Win 复制文字→当前卡;复制远端条目→Finder 粘贴零下载落地(原生进度);autosync 双向;热键开窗。
- [ ] **Step 4: workspace 全量绿(Windows/WSL;macOS=T2 编译门)+ Commit**(`feat(v4p3): macOS NSPasteboard 剪贴板层+文件承诺+Carbon 热键`)。

### Task 11: UI 两桥命令 unix 正身(daemon RPC)

**Files:**
- Modify: `crates/daemon/src/api.rs`(新增 `clipboard.system_files() -> {files:[{path,name,size,is_dir}]}`(经活动层同步读:X11 直读/macOS hop AppKit 线程/headless=空)与 `clipboard.system_set_text(text)`;cut 拒收谓词复用 clip_parse)、`ui/src-tauri/src/ipc_bridge.rs:586-621`(clipboard_files/copy_text 两命令 `cfg(not(windows))` 臂改调 RPC)、`ui/src/App.tsx` 粘贴上传流(命令名不变,零改预期)
- Test: daemon e2e(headless:system_files 恒空不 Err);ui vitest 既有面全绿

**Interfaces:**
- Consumes: T8/T10 各层暴露的同步读函数(如 `clipx11::read_files_now()`、`clipmac::read_files_now()`;headless 缺席=常量空)。
- Produces: 两 RPC 契约(golden 双册若涉移动端断言面,补 Kotlin/Swift 契约常量——沿 v4p2m 八方法模式,若移动端不消费则只登 PC 册)。

- [ ] **Step 1: e2e 失败测试(headless 空板语义)→ 实现(RPC+桥改造)→ 绿**。
- [ ] **Step 2: 实机两端**:Linux/Mac 主窗 Ctrl+V(空内部剪贴板)粘贴 Nautilus/Finder 复制的文件→上传发起;copy_text(重命名等场景)通。
- [ ] **Step 3: 契约册核对+全量绿 + Commit**(`feat(v4p3): UI 剪贴板两桥命令 unix 正身(daemon RPC 单点)`)。

### Task 12: release 管线——AppImage/dmg 出包 + per-platform manifest + VPS 段

**Files:**
- Modify: `.github/workflows/release.yml`(新增 `build-ui-linux`(ubuntu:apt 依赖+`npx tauri build --bundles appimage`,双 env 注入+产物 grep 双串验证步)/`build-ui-macos`(macos-latest:aarch64 原生+`--bundles dmg`,双 env+验证);manifest 步:mtdss-sign `--platform linux-x86_64 --url-segment linux` 与 `--platform macos-aarch64 --url-segment macos` 各签各验;publish:VPS 增 `/dl/synshu/{linux,macos}/<ver>/`(manifest+包),GH Release 附四产物)、`.github/workflows/ci.yml`(不动,编译门 T2 已立)
- Test: `workflow_dispatch` 演练干跑(dl_base 已配 vars;secrets 已在)

**Interfaces:**
- Consumes: T1 平台拆分、T5 mtdss-sign url 段、双 env 纪律。
- Produces: 六产物发布面(setup/AppImage/dmg/两 tar/三 manifest);VPS 布局与下载页链接(下载页文案归 T13)。

- [ ] **Step 1: 写 workflow 两 job + publish 扩段**(沿既有 build-windows 手法:npm registry 改写、rust-cache、验签步)。
- [ ] **Step 2: dispatch 演练**:产物齐、AppImage 内 mtdssd grep 双串命中、三 manifest 验签过、(deploy key 在)VPS 布局核对。
- [ ] **Step 3: 本地交叉核对**:AppImage 在 testvm 装/跑;dmg 在 Mac mini 装/跑(版本仍 1.6.0 验证,无妨)。
- [ ] **Step 4: Commit**(`build(v4p3): release 管线 AppImage/dmg+per-platform manifest+VPS 段`)。

### Task 13: 版本 bump 1.7.0 全联动 + 文案

**Files:**
- Modify: `Cargo.toml`(根 version)、`ui/package.json`、`ui/src-tauri/Cargo.toml`、`ui/src-tauri/tauri.conf.json`、`Cargo.lock`×2(再生成)、`android/app/build.gradle`(versionCode/Name)、golden REGEN(若版本入册)、`docs/manual-linux.md`(GUI 版指引段+依赖一条命令)、官网下载页文案(artifacts 侧素材,挂用户部署)
- Test: CI 全矩阵(版本一致性 check job 天然把关)

**Interfaces:**
- Consumes: release.yml check job 的四处版本互检。
- Produces: 1.7.0 一致版本面。

- [ ] **Step 1: bump(沿 1.6.0 先例文件清单;`grep -rn "1\.6\.0"` 全仓清点残面)**;golden/移动端断言随动。
- [ ] **Step 2: workspace+ui+gradle+swift(如涉)全绿;CI 六 runner 绿**。
- [ ] **Step 3: Commit**(`chore(v4p3): 版本 1.7.0`)。

### Task 14: smoke-v4p3.md + 四端出包交付

**Files:**
- Create: `docs/smoke-v4p3.md`(按 spec §11 验收线逐项:两端共同面/预览矩阵/剪切板六项/退路门两例/混跑矩阵[Linux/Mac↔Win↔手机]/Wayland 尽力档观察段/回归[Win 全套+CLI tar])
- Create: `artifacts/v4p3-field/`(README+sha256 侧车;包本体不入 git)
- Test: 出包链四端(Win setup=build-win-v4p2.sh 工序双 env;AppImage/dmg=T12 演练产物或本地等价;tar=build-linux.sh)

**Interfaces:**
- Consumes: 全部前序任务。
- Produces: 冒烟包+文档,挂用户实机验收;之后整支终审(subagent-driven 收尾)。

- [ ] **Step 1: 写 smoke 文档**(跑序建议:§A Linux 装机即用(依赖清单)→§B 共同面→§C 预览→§D 剪切板→§E macOS 同构→§F 混跑→§G 退路门)。
- [ ] **Step 2: 出四端包+侧车**(双 env 逐字节验证记录)。
- [ ] **Step 3: 交付报告**(任务矩阵/裁定偏离/spec 差异面/票池候选)→ Commit docs。

---

## 执行环境备忘

- **testvm 访问**:优先 ssh(用户配);不可达任务(T0/T3/T4/T8/T9 实机步)交用户执行脚本回传截图/日志——计划内标注「用户协助」。
- **Mac mini**:`ssh mac`(ProxyJump VPS 2222);构建前 `source ~/mtdss-env.sh`+`security unlock-keychain`(密码见 memory);GUI 验证走 `screencapture` 回传;~/mtdss-ios 不动,用裸仓+临时 worktree。
- **WSL**:Ubuntu-22.04(装 webkit2gtk-4.1-dev 需确认版本源,4.1 在 22.04=jammy 有(2.42 系);若缺则升 24.04 实例——执行时核);Xvfb 跑 T8 门内 e2e;FUSE 测试 WSL2 内核 `/dev/fuse` 默认无——门内测试在 testvm/CI ubuntu(GitHub runner 有 /dev/fuse)跑。
- **任务顺序依赖**:T0→T1→T2→{T3,T4,T5,T6}→T7→T8→T9∥T10→T11→T12→T13→T14;T3-T6 相互独立可并行评审。
