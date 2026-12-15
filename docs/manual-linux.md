# MTDSS(Synshu · 星枢)Linux 版操作使用手册

> 适用版本:**v1.7.0**(信令域名烤入 `https://www.mtdss.top`)。发布件三形态:命令行 tar `mtdss-1.7.0-x86_64-linux.tar.gz`、Linux 图形 `Synshu_1.7.0_amd64.AppImage`、macOS 图形 `Synshu_1.7.0_aarch64.dmg`。
> 两种形态:**命令行版**(§3 起,`mtdss` 客户端命令 + `mtdssd` 常驻守护进程,无窗口无托盘)与**图形版 Synshu**(§2,窗口 + 系统托盘)。Windows/Android/iOS 版另行分发。

---

## 1. 它是什么

MTDSS 是多设备文件互传工具:登录同一账号的设备之间点对点传文件/目录,支持:

- **推送发送**(send):把文件直接送到对方设备的常驻接收目录;
- **定向上传/下载**(put/get):scp 风格,落到指定目录;
- **远端浏览**(ls)、**设备间复制**(cp)、**删除**(rm,带回收站)、**移动**(mv);
- **跨会话续传**:传输中断后重新发起,自动从断点续传;
- 传输优先 **QUIC 点对点直连**,直连不通自动经服务器**中继**兜底,无需任何端口配置。

## 2. Synshu 图形版(Linux)

> 图形版 = 窗口 + 系统托盘的桌面形态,包名 `Synshu_<版本>_amd64.AppImage`(x86_64)。与命令行版共享账号与数据目录(关系见 2.4),任选其一使用即可。

### 2.1 安装(AppImage)

AppImage 是**单文件免安装**形态,下载后赋执行权限直接运行:

```bash
# 下载页:https://www.mtdss.top/dl/#linux(应用内「前往下载页」按钮同此)
chmod +x Synshu_1.7.0_amd64.AppImage
./Synshu_1.7.0_amd64.AppImage
```

- 建议放到固定目录(如 `~/Applications/`)再建桌面启动器;运行期 AppImage 挂载点在 `/tmp/.mount_*`,跨会话失效属正常——开机自启会自动把守护进程抽取到稳定路径(见 2.3)。
- **FUSE 运行时要求**:AppImage 靠 FUSE 挂载自身;极简/无 FUSE 系统可免挂载运行——`./Synshu_*.AppImage --appimage-extract` 解出 `squashfs-root/` 后执行 `squashfs-root/AppRun`。
- 剪切板「文件粘贴」面还依赖 `/dev/fuse` + `fusermount3`(见 2.2);缺席时仅该面自动禁用,其余功能不受影响。

### 2.2 依赖一条命令(Ubuntu/Debian 系)

AppImage 已捆绑绝大部分链接库,但托盘/剪切板/窗口/视频预览面依赖下列系统组件,装齐一行即可:

```bash
sudo apt install -y fuse3 libgtk-3-0 libwebkit2gtk-4.1-0 libayatana-appindicator3-1 libxdo3 gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav
```

- Ubuntu 24.04 个别包名带 `t64` 后缀(如 `libayatana-appindicator3-1t64`),apt 报找不到时按提示名安装。
- 双击若报 `libfuse2` 类错误(AppImage 外层挂载运行时与 2.2 的 fuse3 是两回事),补装 `libfuse2`(24.04 为 `libfuse2t64`),或走 2.1 的 `--appimage-extract` 免挂载路线。
- 各包用途:`fuse3` = 剪切板文件粘贴(fusermount3 挂载助手 + libfuse3 共享库);`libgtk-3-0` + `libwebkit2gtk-4.1-0` = 窗口与内嵌页面;`libayatana-appindicator3-1` = 系统托盘(SNI);`libxdo3` = 托盘自动化(X11);gstreamer 三件(good/bad/libav)= 视频预览解码(H.264;漏装时预览窗弹缺件引导,同此词)。

### 2.3 系统托盘与开机自启

- **托盘常驻**:关闭主窗不退出,Synshu 在托盘后台常驻,负责设备发现与传输。右键菜单:打开主窗口 / 登录·登出 / 设置 ▸(开机自启·自动更新·超级剪切板开关)/ 检查更新 / 退出。
- **托盘协议为 SNI**(ayatana appindicator):Ubuntu 桌面与 KDE 开箱即用;GNOME 精简装若不见托盘区,装 AppIndicator 扩展即可。彻底无托盘的环境(服务器/极简 WM)建议改用命令行版 + systemd(§5)。
- **开机自启**:托盘菜单「设置 ▸ 开机自启」勾选即生效——落 XDG autostart 条目 `~/.config/autostart/synshu-daemon.desktop`,登录后自动拉起守护进程(**不开主窗**)。AppImage 形态首启抽取 mtdssd 到稳定路径 `~/.local/opt/synshu/mtdssd`;升级换版本自动重抽,失效条目启动期自动清扫。取消勾选即删条目。

### 2.4 与命令行版的关系

- **数据同源**:两形态共用 `~/.mtdss`(账号、设备、收件箱、设置);同一时刻只有一个 `mtdssd` 在跑(单实例锁)。混装时先退出一个再用另一个(托盘「退出」或 kill mtdssd)。
- **分发独立**:图形包内置 `mtdssd` 但**不带 `mtdss` 命令行工具**;需要 send/put/get/ls/cp/rm/mv 命令行面请另装命令行版(§3)。
- **更新面不同**:图形版托盘/设置里可「检查更新」,发现新版本引导到下载页(https://www.mtdss.top/dl/#linux);应用内一键安装仅 Windows 形态具备,Linux/macOS 升级 = 下载页取新包装上(AppImage 替换旧文件,`~/.mtdss` 原地保留)。命令行 tar 版无更新通道(§9)。

### 2.5 macOS 图形版(dmg)与首启引导

macOS 形态为 `Synshu_<版本>_aarch64.dmg`(**Apple Silicon**)。打开 dmg,把 **Synshu.app 拖入「应用程序」**即装好;内置 mtdssd(App 内 Resources),托盘/登录/传输语义同 Linux,开机自启落 LaunchAgent `~/Library/LaunchAgents/top.mtdss.synshu.plist`(托盘菜单「设置 ▸ 开机自启」)。

**首启若被 Gatekeeper 拦截**(dmg 未做 Apple 签名公证,提示「无法验证开发者」或「已损坏,无法打开」),任选其一,同一包只需处理一次:

1. **右键打开**:右键(Ctrl+点击)Synshu.app →「打开」→ 弹窗里再点「打开」;若「设置 ▸ 隐私与安全性」出现「仍要打开」按钮,点它等效。
2. **终端解除 quarantine 标记**:

```bash
xattr -dr com.apple.quarantine /Applications/Synshu.app
```

---

## 3. 安装

系统要求:x86_64 Linux(在 Ubuntu 22.04 构建,glibc 系发行版通用;无需 root)。

```bash
# 解压(包内:mtdss、mtdssd、README.txt)
tar xzf mtdss-1.7.0-x86_64-linux.tar.gz -C ~/.local/opt/mtdss

# 建议把两个二进制放进 PATH(符号链接即可)
mkdir -p ~/.local/bin
ln -s ~/.local/opt/mtdss/mtdss  ~/.local/bin/mtdss
ln -s ~/.local/opt/mtdss/mtdssd ~/.local/bin/mtdssd
```

- `mtdss` 自动拉起 `mtdssd` 时会在自身所在目录找 `mtdssd`,**两个二进制放同一目录**最省心。
- 数据目录固定在 `~/.mtdss`(与二进制位置无关);设 `MTDSS_HOME=/别的路径` 可整体迁移(测试多实例也靠它)。

## 4. 快速上手(5 步)

```bash
mtdss status                    # 顺带把守护进程拉起来,显示登录/在线状态
mtdss login --email you@example.com   # 收验证码邮件 → 终端输入验证码
mtdss devices                   # 查看账号下的设备(记下对端 device_id)
mtdss send ./照片.tar.gz --to <对端device_id>   # 推送到对端接收目录
mtdss ls <对端device_id>        # 浏览对端文件
```

## 5. 守护进程 mtdssd

**平时不用管它**:执行任何 `mtdss` 命令时若守护进程不在,会自动后台拉起;`Ctrl-C` 只停前台命令,不停守护进程。手动停:直接 kill 进程即可(或前台运行时 Ctrl-C)。

| 旗标 | 说明 |
| --- | --- |
| `--recv-dir <目录>` | 本次运行的接收目录(优先级最高) |
| `--log-file <文件>` | 日志按行 JSON 落盘(缺省打 stderr) |
| `--no-tray` | 不启用托盘(1.7.0 起 Linux 桌面有托盘面;服务器/无托盘环境建议传入) |

- 单实例:数据目录下有 `daemon.lock`,重复启动会被拒;IPC 套接字在 `~/.mtdss/daemon.sock`。
- 日志级别:环境变量 `RUST_LOG`(缺省 `info`,排障用 `RUST_LOG=debug`)。
- 启动日志里有一行 `更新通道配置(base/pubkey/ca)`:Linux tar 版按设计不烤更新公钥,`pubkey=false` 属正常(见 §9)。

### 服务器/常驻机推荐:systemd 用户服务

`~/.config/systemd/user/mtdssd.service`:

```ini
[Unit]
Description=MTDSS daemon (Synshu)
After=network-online.target

[Service]
ExecStart=%h/.local/opt/mtdss/mtdssd --log-file %h/.mtdss/mtdssd.log
Restart=on-failure

[Install]
WantedBy=default.target
```

```bash
systemctl --user daemon-reload
systemctl --user enable --now mtdssd
loginctl enable-linger $USER   # 无登录会话的服务器必须,否则注销后服务停
```

## 6. 登录与账号

```bash
mtdss login [--email 邮箱] [--name 设备名] [--server URL] [--ca PEM] [--qr]
mtdss logout        # 登出本机设备
mtdss devices       # 列出账号设备:{device_id, name, platform, online}
```

- **验证码**:输入邮箱后,验证码以邮件送达(发件人 `noreply@mail.mtdss.top`),回终端输入即完成登录。发码限速:同一邮箱 3 次/分钟、10 次/小时,超限提示稍后再试。
- **设备名**:缺省用主机名;`--name` 自定义,在 `devices`/对端目录里显示此名。
- **服务器**:默认已烤入 `https://www.mtdss.top`(公共 CA 证书,无需 `--ca`)。`--server` 或环境变量 `MTDSS_SIGNALING_URL` 可覆盖(如连自建服务器)。
- **新终端审批**:账号已有在线受信终端时,新设备首次登录会进入**审批等待**——在终端直接输入已登录设备上显示的 **6 位审批码**,或回车转入轮询等对方点同意(300 秒超时)。
- **终端数上限**(默认 3 台,服务端可调):登录撞上限会列出全部设备(**踢选屏**),输入编号踢掉对应设备继续登录,`q` 放弃。
- **扫码登录**:`mtdss login --qr` 在终端打印 ASCII 二维码与链接,由任一**已登录**的手机 App 扫码批准,PC 侧自动完成登录(无需邮箱)。
- 登录凭据与会话存于 `~/.mtdss`,换 shell/重登系统无需重登;`logout` 仅登出本机。

## 7. 收发文件

### 7.1 推送发送 send(最常用)

```bash
mtdss send <文件或目录...> --to <对端device_id>
```

目录整树在**对端常驻接收目录**原样还原,重名自动改名为 `名字 (1).ext`、`名字 (2).ext`……不覆盖。注意:`send` 的 `--to` 只收 **device_id**(`mtdss devices` 可查)。

### 7.2 常驻接收目录 recv

```bash
mtdss recv --out /home/me/MTDSS收件
```

设置后持久生效(记入 `~/.mtdss/settings.json`)。优先级:`mtdssd --recv-dir` > `mtdss recv --out` > 缺省 `~/.mtdss/inbox`。收到文件完成的桌面通知走 DBus;无桌面环境时仅记日志,不影响落盘。

### 7.3 定向上传/下载 put / get

```bash
mtdss put <设备>:<远端绝对目录> <本地文件...> --conflict ask|skip|overwrite
mtdss put --to <设备>:<远端绝对目录> <本地文件...>          # 等价形态
mtdss get <设备>:<远端绝对路径>... --to <本机落盘目录> --conflict ask
```

- 设备可写 id 或名字(名字重名时必须用 id)。
- `--conflict ask`(缺省)遇同名交互问询:`s` 全部跳过 / `o` 全部覆盖 / `c` 取消;`skip`/`overwrite` 免交互,适合脚本。
- 作业化传输,命令阻塞到终态并打印结果;中断后**重新执行同一命令会自动续传**。

### 7.4 浏览 / 复制 / 删除 / 移动

```bash
mtdss ls <设备> [远端路径]        # 缺省列根卷;目录逐级浏览
mtdss cp <源>... --to <目标目录>  # 四态:远端→本机 / 本机→远端 / 设备A→设备B / 本机复制
mtdss rm <设备>:<路径>...         # 缺省进回收站;回收不可用时确认后永久删
mtdss rm --permanent <设备>:<路径>...   # 直接永久删(不再确认)
mtdss mv <设备>:<路径>... --to <设备>:<目录>   # 同设备移动;跨设备请用 cp
```

`cp` 源/目标写法同 put/get(`<设备>:<绝对路径>` 或裸本机路径;源须同一侧同一台设备)。

## 8. 目录与数据布局

| 路径 | 内容 |
| --- | --- |
| `~/.mtdss/` | 数据根(`MTDSS_HOME` 覆盖) |
| `~/.mtdss/identity.seed` | 本机设备身份私钥(勿外泄、勿手改) |
| `~/.mtdss/settings.json` | 设置(接收目录等) |
| `~/.mtdss/daemon.sock` / `daemon.lock` | IPC 套接字 / 单实例锁 |
| `~/.mtdss/inbox/` | 缺省接收目录(未另行设置时) |
| `~/.mtdss/inbox-staging/` | 收件暂存区(续传对账用,自动维护) |
| `~/.mtdss/tasks.json` | 传输作业状态(续传依据) |

## 9. 升级(Linux tar 版)

tar 包平台**无自动更新**(更新通道按设计未配置,fail-closed):`mtdss updatecheck` / `mtdss update` 会报更新通道未配置,属预期。升级 = 下载新 tar,**替换两个二进制**(数据目录 `~/.mtdss` 原地不动),再重启守护进程:

```bash
systemctl --user restart mtdssd   # 或 kill 后由任意 mtdss 命令重新拉起
```

自动更新仅 Windows 安装包形态具备。

## 10. 排障 FAQ

| 现象 | 处置 |
| --- | --- |
| 登录报连不上/超时 | 先 `curl -sI https://www.mtdss.top` 探通;不通查本机出网/DNS。服务器地址被 env 覆盖时 `echo $MTDSS_SIGNALING_URL` 核对 |
| 验证码邮件没到 | 查垃圾箱;确认发件人 `noreply@mail.mtdss.top`;触发了限速(3/分、10/时)等一分钟再试 |
| 提示「设备离线」 | 对端 daemon 未运行或已断网;对端执行任意 `mtdss` 命令(如 `status`)唤起后重试 |
| 设备名重名/找不到 | `mtdss devices` 取 **device_id**,命令里改用 id(send 本就只能用 id) |
| 传大文件中断 | 直接重发同一命令,自动断点续传;别手删 `inbox-staging`/`tasks.json` |
| root 与普通用户混用 | 两者 `~/.mtdss` 不同、互看不见对方 daemon;统一用一个账号跑,或都用 `MTDSS_HOME` 指到同一路径 |
| 想看传输细节 | 前台跑 `RUST_LOG=debug mtdssd`,或看 `--log-file` 落的 JSON 行日志 |
| 彻底卸载 | `mtdss logout` → kill mtdssd → 删二进制与 `~/.mtdss` |

## 11. 命令速查

```
mtdss login [--email E] [--name N] [--server URL] [--ca PEM] [--qr]   登录
mtdss logout / devices / status                                      会话与设备
mtdss send <文件...> --to <device_id>                                推送到对端收件目录
mtdss recv --out <目录>                                              设常驻接收目录
mtdss put <dev>:<远端目录> <文件...> [--conflict ask|skip|overwrite]  上传
mtdss get <dev>:<远端路径>... --to <本机目录> [--conflict ...]        下载
mtdss ls <dev> [路径]                                                浏览远端
mtdss cp <源>... --to <目标> [--conflict ...]                        复制(四态)
mtdss rm <dev>:<路径>... [--permanent]                               删除
mtdss mv <dev>:<路径>... --to <dev>:<目录>                           移动
mtdss updatecheck / mtdss update [版本]                              tar 版不可用(§9)
mtdssd [--recv-dir D] [--log-file F] [--no-tray]                     守护进程
```

环境变量:`MTDSS_HOME`(数据目录)、`MTDSS_SIGNALING_URL`(信令地址,覆盖烤入默认)、`RUST_LOG`(日志级别,缺省 info)。
