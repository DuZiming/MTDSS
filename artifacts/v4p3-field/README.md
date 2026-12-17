# V4-3 实机场产物(v4p3 波,1.7.0 线;2026-12-15)

**单源=release 派跑 run [49691594361](https://github.com/DuZiming/MTDSS/actions/runs/49691594361)(linux AppImage 2026-12-16 三次换源(终态 run 49745769925):钉 24.04+捆 gstreamer 媒体框架(109 插件)+**libav 六件直拷**(linuxdeploy 精选集无 H.264 解码器=ffmpeg 许可,appimage.files 补;H.264/AAC 实证三帧推进 0:11→0:16,零 apt)。此前两次:产物产线钉 ubuntu-24.04 重建;+媒体框架(无 libav,H.264 仍无解)——首版 linuxdeploy 捆 ubuntu-latest≈26.04 系库,glibc 地板 2.4x 在 24.04 启动即崩;钉 24.04 后地板=GLIBC_2.39 恰合验收环境,win/dmg/macos-tar/linux-tar 仍系 49691594361)**
(`gh workflow run release.yml --ref v4p3` @ `4bebf50`,七 job 全绿:check /
build-windows / build-linux / build-macos / build-ui-linux / build-ui-macos /
publish;dispatch 不建 GH Release(tag 门未触发),publish 的 VPS 臂因 deploy
secrets 缺位按守卫 self-skip——零 VPS 写入、零 release 副作用)。

包本体**不入库**(artifacts/ 无 ignore 规则;按 v4p1-field/v3p6-field 先例
untracked 不 add——v4p2-field 曾入库 .exe,不沿;T14 裁定明文 binaries never
committed)。本 README+sha256 侧车入库。冒烟手册=`docs/smoke-v4p3.md`
(§A-§I+实机协助清单)。

## 四端五件(2026-12-15,基座 v4p3@4bebf50 = T13 版本 1.7.0 终态)

| 文件 | 大小 (B) | sha256 | 用途/面 |
|---|---|---|---|
| `Synshu_1.7.0_x64-setup.exe` | 10,553,871 | `ad4d9e97b0684e8f03419d6bf97d379a3cf67218b87ee1d42e1aeddbba46326a` | Windows NSIS 安装包(内嵌 mtdssd.exe 22,047,232 B) |
| `Synshu_1.7.0_amd64.AppImage` | 162,167,288 | `7f1d81a328e619365b4bdf82fcb50b0f02188ba7e11ed629bf419dd5174d0b7a` | Linux 图形(linuxdeploy 全量捆依赖;内嵌 mtdssd 31,755,209 B @ `usr/lib/Synshu/`) |
| `Synshu_1.7.0_aarch64.dmg` | 12,682,404 | `89d8aa48fb420fa434856ffb1d234337053aa9636e38fa3daecaf1c53a18f68c` | macOS 图形(Apple Silicon;内嵌 mtdssd 23,084,368 B @ `Contents/Resources/`) |
| `mtdss-1.7.0-x86_64-linux.tar.gz` | 12,115,078 | `f253c0281778920580443f1438baf5ee597ba2efa3ff29df2ce063c8968b2fea` | Linux CLI tar(mtdss 4,108,736 B + mtdssd 31,736,736 B) |
| `mtdss-1.7.0-aarch64-macos.tar.gz` | 9,834,610 | `9166697aecb9eaf7c0cbce9c4930ade30e830ba92aa39d76f37677d383f5a1d4` | macOS CLI tar(aarch64) |

同 run 附三 manifest(`mtdss-sign` ed25519,公钥=vars.MTDSS_UPDATE_PUBKEY
`e0342ba5…d0a9ca16`):

- `manifest.json`(win,475 B)→ 资产 URL `https://www.mtdss.top/dl/win/1.7.0/…`(旧布局,名已对齐 Synshu_)
- `manifest-linux.json`(483 B)→ `https://www.mtdss.top/dl/synshu/linux/1.7.0/…`
- `manifest-macos.json`(481 B)→ `https://www.mtdss.top/dl/synshu/macos/1.7.0/…`

## 验证记录(2026-12-15,本机)

1. **sha256 三方对齐**(三 UI 件):下载字节 sha256 == manifest `platforms.*.sha256`
   字段 == manifest `size` 字段,逐字节一致(setup/AppImage/dmg 三件同法)。
2. **签名本地复验**:本仓 `target/release/mtdss-sign.exe verify --manifest … --pubkey`
   → `OK: signature valid for version 1.7.0` ×3(T12 演练法;CI 三 job 内各一
   行同词为第二证)。
3. **双 env 烤入(binary strings,T12 法)**:
   - **AppImage**:`--appimage-extract`(WSL)→ `usr/lib/Synshu/mtdssd`:更新基址
     `https://www.mtdss.top/dl/synshu` 在;更新公钥 hex 在;`.invalid` 占位 **0**。
   - **dmg**(7z 解):`Contents/Resources/mtdssd`:更新基址在;公钥在;`.invalid` **0**。
   - **Windows setup**(7z 解 NSIS):内嵌 mtdssd.exe 更新基址/公钥**缺位**=
     `https://mtdss-update.invalid` 兜底(fail-closed;build-windows 双 env 烤入
     缺位=T12 挂账票,runbook 266 既有裁定,非本波回归)。
   - **两 tar**:mtdssd/mtdss 均无生产 URL/公钥(设计态 fail-closed:`qr?t=` 与
     `dl/#` 两代码字面在场,`mtdss-update.invalid` 兜底;不注入 PUBKEY)。
   - 代码字面甄别:`https://www.mtdss.top/qr?t=`(扫码)与 `https://www.mtdss.top/dl/#`
     (download_page,T5)是代码常量,三端共有;`/dl/synshu` 后缀串为 UI job
     构建期注入独有,即烤入判据。
4. **布局复核**:`--appimage-extract` → `usr/lib/Synshu/mtdssd`(T12 双串验证
   串1 同落点=ui 壳 bundled_daemon_candidate 桥候选位);dmg 7z 解 →
   `Synshu.app/Contents/{MacOS/Synshu, Resources/mtdssd}` 双存在(CI dmg 布局
   验证步同判据,本机复证)。

## 实机验收入口

- 手册:`docs/smoke-v4p3.md`(§A 装机即用→§B 共同面→§C 预览→§D 剪切板六项→
  §E macOS 同构→§F 混跑→§G 退路门→§H Wayland→§I 回归;文末实机协助清单
  ①-⑭ 给「怎么跑/回传什么」)。
- 依赖清单(装 AppImage 前一条命令)见 `artifacts/dl-page/download-page-copy.md`
  / `docs/manual-linux.md` §2.2(含 gstreamer 三件,T14 对齐 spec §13#11 词面)。
- Mac 首启 Gatekeeper 引导见下载页 macOS 段(dmg 未签名公证,spec §12 非目标)。

## R2 现场修复换源(2026-12-17,基座 v4p3@085bc6a,run [50001454190](https://github.com/DuZiming/MTDSS/actions/runs/50001454190) 全绿)

R1 后用户实机 10 项通报,三连修全链收口(详见 PR #36 提交链 93afcef→e9202cc→085bc6a):
规范式位图 id 断回声循环 / DIB 像素偏移随头型走(V5/V4 头 CF_DIB 黑图根修)/
mac collect_landed 跨分隔符基名(远端文件 Finder 粘贴断链)。本目录三件图形包
已换 085bc6a 同源产物:

| 文件 | 大小 (B) | sha256 |
|---|---|---|
| `Synshu_1.7.0_x64-setup.exe` | 10,616,282 | `da78029612d4ce91042600ecc41b52084ac34de43d480e9285bbd09b60e1eb3e` |
| `Synshu_1.7.0_amd64.AppImage` | 162,175,480 | `e187233c666a066f2718558edba54db9707c64fa78c22487e14b1cfd4ca225c9` |
| `Synshu_1.7.0_aarch64.dmg` | 12,752,702 | `348f8c249921863d429ef1b1624a8e270ef7ac9d1db7e861e9cfa8ce141cb084` |

CLI tar 两件仍 12-15 波原版(04bebf50→f3ca6ab 间 daemon CLI 面零改;更新通道
分发面以 manifest 为准)。**实机部署态**:公司电脑/kkdeMac/testvm 三机已换新
(e9202cc/085bc6a);家里电脑(906d7ab7)等用户侧更新——与公司电脑 RDP 剪贴板桥
构成残环引擎,全端换新 + RDP 会话清一次板即断。
