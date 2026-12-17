# 官网下载页文案素材(1.7.0 · V4-3)

> **状态:素材稿,挂用户部署**——本文件只是官网 https://www.mtdss.top/dl/ 下载页的文字素材,由用户部署上线;本仓库/CI 不真发官网。
> 下载页锚点与 daemon `download_page` 推导一致(update.rs:`https://www.mtdss.top/dl/#win|#linux|#macos`),锚点名勿改。
> 版本随包面走:本文以 1.7.0 为例;后续版本替换版本号字面即可,文件名拼写沿用 `Synshu_<版本>_<平台后缀>`(T12 陈名修正后管线实名)。

---

## 页头(通用)

# Synshu 星枢 — 下载

多设备文件互传:登录同一账号的设备之间点对点传文件/目录,支持推送发送、定向传输、远端浏览与跨会话续传。传输优先 QUIC 点对点直连,直连不通自动经服务器中继兜底,无需任何端口配置。

当前版本:**1.7.0** · 各平台包体与校验值见各平台段。

---

## Windows(`#win` 锚)

### Synshu for Windows(x86_64)

- **下载:Synshu_1.7.0_x64-setup.exe**(安装包,约 10 MB)
- 双击安装;安装向导含开机自启与桌面快捷方式选项。
- **自动更新**:安装版内置更新通道(托盘/设置 ▸ 检查更新),新版本可应用内一键安装。
- 系统要求:Windows 10 x86_64 及以上。

安装校验(sha256,与发布 manifest.json 一致):

```
<由发布 manifest 填入:Synshu_1.7.0_x64-setup.exe 的 sha256>
```

---

## Linux(`#linux` 锚)

### Synshu for Linux 图形版(x86_64 · AppImage)

- **下载:Synshu_1.7.0_amd64.AppImage**(单文件免安装,约 98 MB)
- 运行:`chmod +x Synshu_1.7.0_amd64.AppImage && ./Synshu_1.7.0_amd64.AppImage`
- **依赖一条命令**(Ubuntu/Debian 系):

  ```bash
  sudo apt install -y fuse3 libgtk-3-0 libwebkit2gtk-4.1-0 libayatana-appindicator3-1 libxdo3 gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav
  ```

- **FUSE 运行时要求**:AppImage 靠 FUSE 挂载自身;无 FUSE 环境可 `--appimage-extract` 后运行 `squashfs-root/AppRun`。双击报 `libfuse2` 类错误时补装 `libfuse2`(Ubuntu 24.04 为 `libfuse2t64`)。
- 视频预览(H.264)依赖 gstreamer 插件(good/bad/libav 三件,上命令已含);漏装时预览窗会弹出缺件引导(与上命令同词)。
- 托盘协议 SNI(ayatana appindicator):Ubuntu/KDE 开箱即用;GNOME 精简装需 AppIndicator 扩展。
- 开机自启:托盘菜单「设置 ▸ 开机自启」(落 `~/.config/autostart/synshu-daemon.desktop`;守护进程自动抽取到 `~/.local/opt/synshu/`)。
- 更新:可检查更新并引导回本页;应用内一键安装仅 Windows 形态具备,升级 = 下载新 AppImage 替换。

### Synshu 命令行版(Linux x86_64 · tar)

- **下载:mtdss-1.7.0-x86_64-linux.tar.gz**(约 12 MB;`mtdss` + `mtdssd` 双二进制)
- 解压即用,无图形界面;服务器常驻推荐 systemd 用户服务。详见仓库 `docs/manual-linux.md`。
- 命令行 tar 版无更新通道:升级 = 下载新 tar 替换两个二进制(`~/.mtdss` 原地保留)。

---

## macOS(`#macos` 锚)

### Synshu for macOS(Apple Silicon · dmg)

- **下载:Synshu_1.7.0_aarch64.dmg**(约 12 MB)
- 打开 dmg,把 **Synshu.app 拖入「应用程序」**。
- **首启 Gatekeeper 引导(dmg 未做 Apple 签名公证)**:
  - 提示「无法验证开发者」/「已损坏」时:**右键(或 Ctrl+点击)Synshu.app →「打开」→ 再点「打开」**;或在「系统设置 ▸ 隐私与安全性」点「仍要打开」。
  - 仍拦截时终端执行:`xattr -dr com.apple.quarantine /Applications/Synshu.app`
- 更新:可检查更新并引导回本页;升级 = 下载新 dmg 重拖入「应用程序」。

### Synshu 命令行版(macOS Apple Silicon · tar)

- **下载:mtdss-1.7.0-aarch64-macos.tar.gz**(约 10 MB)
- 终端形态(`mtdss` + `mtdssd`);同样未签名,首跑若被 Gatekeeper 拦,右键打开或 `xattr -d com.apple.quarantine <二进制>`。

---

## 页脚(通用)

- 发布件 sha256 与验签公钥以各平台 `manifest.json` 为准(签名:`mtdss-sign` verify)。
- 支持与问题反馈:仓库 README / `docs/manual-linux.md`(Linux/macOS 图形版安装、托盘、自启与排障)。
- Android / iOS 版:TestFlight 与 APK 渠道另行分发,不在本页。
