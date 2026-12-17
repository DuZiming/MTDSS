//! unix 开机自启(V4-3 T4,spec §5/§14#13):Linux=XDG autostart
//! `.desktop` 指向**抽取至稳定路径**的 mtdssd(AppImage 挂载点
//! `/tmp/.mount_*` 跨会话失效,首启/开自启时抽取到 `~/.local/opt/synshu/
//! mtdssd`,`mtdssd.version` 版本戳防重抽、版本变更自动重抽);macOS=
//! `~/Library/LaunchAgents/top.mtdss.synshu.plist` 指向 .app 内 mtdssd
//! (.app 路径稳定,无需抽取)。两端语义对齐 Windows「Run 键→mtdssd」:
//! 登录拉起守护进程(daemon-only,不开窗;条目不带参数——mtdssd 无
//! `--tray` 旗标,托盘缺省开,仅 `--no-tray` 关,main.rs Args 同证)。
//!
//! 两面拆分:
//! - **纯函数**(跨平台编译,集成测试 `tests/autostart_unix.rs` 消费):
//!   内容生成([`desktop_entry_content`]/[`plist_content`])、挂载点判定
//!   ([`is_ephemeral_mount`])、抽取判定([`needs_extract`])、条目二进制
//!   解析([`entry_bin_path`])与失效清扫决策([`sweep_stale`])。
//! - **写动作**(`all(unix 桌面, not(test))`:写副作用不进测试进程,
//!   V3-2 注册表清扫同纪律)——启停([`registry_set_autostart_unix`],
//!   api.rs `registry_set_autostart` 非 Windows 臂的真身)与启动期维护
//!   ([`sweep_and_refresh_at_startup`],lib.rs 启动清扫挂点经 api.rs
//!   非 Windows 臂调用;失效条目删+warn,自启开着且版本变更时重抽)。
//!
//! 路径口径:条目/稳定路径用**真实 HOME**(`~/.config`、`~/.local`、
//! `~/Library`,spec 字面);settings 读取用 `mtdss_ipc::mtdss_home()`
//! (MTDSS_HOME 语义,与设置面同源)。RPC `autostart.set` 语义与
//! Windows 完全一致:先落条目(失败即整体回退,设置不半程翻转),成功
//! 才持久化 settings;关闭即删条目(NotFound 视为幂等成功,同 Windows
//! 删 Run 值)。

use std::path::Path;

/// mtdssd 版本常量(编译期读定;版本戳判定与写入都用它)。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 稳定路径目录内的守护进程名(Linux 抽取产物;抽取临时名生成亦消费)。
const DAEMON_BIN: &str = "mtdssd";
/// 版本戳文件名(内容 = [`VERSION`],位于稳定路径目录)。仅写动作消费,
/// 编译面同 [`DAEMON_BIN`]。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
const STAMP_FILE: &str = "mtdssd.version";
/// XDG autostart 条目名(spec §5 字面)。
const DESKTOP_ENTRY_FILE: &str = "synshu-daemon.desktop";
/// LaunchAgent plist 名与 Label(spec §5 字面)。
const PLIST_FILE: &str = "top.mtdss.synshu.plist";
const PLIST_LABEL: &str = "top.mtdss.synshu";

// ---------- 路径(纯函数;真实 HOME 为基) ----------

/// Linux autostart 条目路径:`~/.config/autostart/synshu-daemon.desktop`。
pub fn desktop_entry_path(home: &Path) -> std::path::PathBuf {
    home.join(".config").join("autostart").join(DESKTOP_ENTRY_FILE)
}

/// Linux 稳定路径目录:`~/.local/opt/synshu`。
pub fn stable_bin_dir(home: &Path) -> std::path::PathBuf {
    home.join(".local").join("opt").join("synshu")
}

/// macOS LaunchAgent 路径:`~/Library/LaunchAgents/top.mtdss.synshu.plist`。
pub fn plist_path(home: &Path) -> std::path::PathBuf {
    home.join("Library").join("LaunchAgents").join(PLIST_FILE)
}

// ---------- 纯函数(跨平台测试消费) ----------

/// XDG `.desktop` 条目内容:Application 形态,Exec 引号包裹完整二进制
/// 路径(XDG Exec 引用规则:`"` `` ` `` `$` `\` 反斜杠转义、`%%` 字面),
/// 不带任何参数(托盘缺省开;见模块文档「对齐 Windows」注)。
pub fn desktop_entry_content(bin: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Synshu\n\
         Comment=Synshu 守护进程(开机自启)\n\
         Exec={}\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        quote_exec(&bin.to_string_lossy())
    )
}

/// XDG Exec 的引号包裹与转义(内容生成专用;`[`entry_bin_path`]` 为其逆)。
fn quote_exec(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// LaunchAgent plist 内容:Label + Program(完整路径)+ RunAtLoad(登录
/// 拉起)。Program(单可执行,无参数形态)即可,路径按 XML 转义。
pub fn plist_content(bin: &Path) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{PLIST_LABEL}</string>\n\
         \t<key>Program</key>\n\
         \t<string>{}</string>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         </dict>\n\
         </plist>\n",
        xml_escape(&bin.to_string_lossy())
    )
}

/// plist string 值的 XML 转义(三大保留字;[`entry_bin_path`] 为其逆)。
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// plist string 值的 XML 反转义(`&amp;` 最后替,防双重还原)。
fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// AppImage 运行时挂载点判定:路径任一祖级为 `/tmp` 下的 `.mount_*`
/// 目录即临时(跨会话失效,不能作为自启目标);其余(含 `/tmp` 直下、
/// 非 /tmp 的 `.mount_` 同名目录)一律稳定。
pub fn is_ephemeral_mount(path: &Path) -> bool {
    for anc in path.ancestors() {
        let Some(name) = anc.file_name() else { continue };
        if !name.to_string_lossy().starts_with(".mount_") {
            continue;
        }
        if anc.parent().and_then(|p| p.file_name()) == Some(std::ffi::OsStr::new("tmp")) {
            return true;
        }
    }
    false
}

/// 抽取判定(纯):版本戳缺失(首抽)或不等(换版)→ true;相等 → false。
/// 戳按 trim 比较(文件尾换行不影响)。
pub fn needs_extract(stamp: Option<&str>, current_version: &str) -> bool {
    stamp.map(str::trim) != Some(current_version)
}

/// 抽取临时文件名(纯,评审 fix#1):掺调用方给定的进程唯一值——稳定副
/// 本 daemon 的启动刷新 × AppImage daemon 的 RPC enable **并发抽取**不再
/// 互写同一 tmp(恒名 tmp 被两进程交错写 → rename 就位损坏二进制,且戳
/// 匹配后永不重抽、sweep 因存在而保留,损害持久)。rename 原子,晚到者
/// 整文件覆盖,无半截。
pub fn extract_tmp_name(unique: u32) -> String {
    format!("{DAEMON_BIN}.extract-tmp.{unique}")
}

/// 条目内容 → 二进制路径(Linux `Exec=` 首参引号态/裸 token 态;macOS
/// `<key>Program</key>` 后继 `<string>`;两者皆尝试,谁在解谁)。解析不
/// 出 = None(调用方按条目损坏处理)。
pub fn entry_bin_path(content: &str) -> Option<std::path::PathBuf> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("Exec=") {
            return Some(std::path::PathBuf::from(exec_first_token(rest)));
        }
    }
    let mut after_program = false;
    for line in content.lines() {
        let t = line.trim();
        if t == "<key>Program</key>" {
            after_program = true;
            continue;
        }
        if after_program {
            if let Some(p) = t
                .strip_prefix("<string>")
                .and_then(|s| s.strip_suffix("</string>"))
            {
                return Some(std::path::PathBuf::from(xml_unescape(p)));
            }
            after_program = false;
        }
    }
    None
}

/// Exec 值首参解析(quote_exec 的逆):引号态逐字符解转义(`\x`→x、
/// `%%`→`%`,评审 fix#2——漏还原会让含 `%` 的 HOME 路径在下次启动被
/// sweep_stale 按字面判不存在→误删有效条目→自启静默失效循环)到闭引号;
/// 裸 token 态取首个空白前段。
fn exec_first_token(rest: &str) -> String {
    let rest = rest.trim_start();
    if let Some(after) = rest.strip_prefix('"') {
        let mut out = String::with_capacity(after.len());
        let mut chars = after.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(n) = chars.next() {
                        out.push(n);
                    }
                }
                '%' => {
                    if chars.as_str().starts_with('%') {
                        chars.next();
                    }
                    out.push('%');
                }
                '"' => break,
                _ => out.push(c),
            }
        }
        out
    } else {
        rest.split_whitespace().next().unwrap_or_default().to_string()
    }
}

/// 失效清扫决策(纯,读侧仅 `Path::exists`):无条目(None)→ 不扫;
/// 解析不出二进制(条目损坏)→ 删;指向路径不存在 → 删(AppImage 被
/// 移动/卸载、deb 残留);指向路径在临时挂载点内 → 删(跨会话失效,
/// 即便本会话真存在);否则保留。
pub fn sweep_stale(content: Option<&str>) -> bool {
    let Some(content) = content else {
        return false;
    };
    let Some(bin) = entry_bin_path(content) else {
        return true;
    };
    !bin.exists() || is_ephemeral_mount(&bin)
}

// ---------- 真身(unix 桌面;写副作用不进测试进程) ----------

/// 启停真身(非测试构建):开 = 必要时抽取稳定路径(Linux AppImage 形态)
/// 并落条目;关 = 删条目(NotFound 幂等成功,对齐 Windows 删 Run 值)。
/// 失败即 Err(RPC/托盘侧设置不半程翻转,回滚模式与 Windows 一致)。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
pub(crate) fn registry_set_autostart_unix(enabled: bool) -> anyhow::Result<()> {
    if enabled { enable() } else { disable() }
}

/// 测试构建恒 no-op(写副作用不进测试进程,V3-2 注册表清扫同纪律):
/// RPC/托盘的 settings 面照常闭环,条目真身由实机验证。
#[cfg(all(any(target_os = "linux", target_os = "macos"), test))]
pub(crate) fn registry_set_autostart_unix(_enabled: bool) -> anyhow::Result<()> {
    Ok(())
}

/// 启动期维护(非测试构建,lib.rs 启动清扫挂点;best-effort,失败不拦
/// 启动):① 失效清扫——条目在且 [`sweep_stale`] 判删 → 删条目+warn
/// (AppImage 被移动/卸载场景);② 版本刷新——自启开着且当前进程跑在
/// AppImage 挂载点内、版本戳不等 → 重抽稳定路径(条目路径不变,无需
/// 重写;换版场景的「AppImage 换版本→重抽」落点)。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
pub(crate) fn sweep_and_refresh_at_startup() {
    // ① 失效清扫(条目/稳定路径用真实 HOME)
    let Ok(home) = home_dir() else { return };
    let entry = autostart_entry_path(&home);
    if let Ok(content) = std::fs::read_to_string(&entry) {
        if sweep_stale(Some(&content)) {
            match std::fs::remove_file(&entry) {
                Ok(()) => tracing::warn!(
                    entry = %entry.display(),
                    "自启条目指向的二进制已失效,已清扫条目(应用被移动/卸载/挂载点过期)"
                ),
                Err(err) => tracing::warn!(
                    %err,
                    entry = %entry.display(),
                    "失效自启条目清扫失败(不影响启动)"
                ),
            }
        }
    }
    // ② 版本刷新(consent 门:settings.autostart 开才动文件)
    if let Ok(exe) = std::env::current_exe() {
        if is_ephemeral_mount(&exe) && autostart_enabled_in_settings() {
            let dir = stable_bin_dir(&home);
            let stamp = std::fs::read_to_string(dir.join(STAMP_FILE)).ok();
            if needs_extract(stamp.as_deref(), VERSION) {
                match extract_mtdssd_stable(&exe, &dir, VERSION) {
                    Ok(dest) => tracing::info!(
                        dest = %dest.display(),
                        version = VERSION,
                        "AppImage 版本变更,已重抽自启稳定路径"
                    ),
                    Err(err) => tracing::warn!(
                        %err,
                        "自启稳定路径重抽失败(下次开自启时再试,不影响启动)"
                    ),
                }
            }
        }
    }
}

/// 条目路径的平台选择(Linux=.desktop;macOS=plist)。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn autostart_entry_path(home: &Path) -> std::path::PathBuf {
    if cfg!(target_os = "macos") {
        plist_path(home)
    } else {
        desktop_entry_path(home)
    }
}

/// 开自启:定位自身(Linux AppImage 形态先抽取稳定路径)→ 落条目。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn enable() -> anyhow::Result<()> {
    use anyhow::Context as _;
    let exe =
        std::env::current_exe().context("定位当前可执行文件失败(current_exe)")?;
    let home = home_dir().context("解析用户 HOME 失败")?;
    let target_bin = if cfg!(target_os = "linux") {
        ensure_stable_bin(&exe, &home)?
    } else {
        // .app 内路径稳定,LaunchAgent 直接指(无需抽取)
        exe
    };
    let (entry, content) = if cfg!(target_os = "macos") {
        (plist_path(&home), plist_content(&target_bin))
    } else {
        (
            desktop_entry_path(&home),
            desktop_entry_content(&target_bin),
        )
    };
    let dir = entry.parent().context("自启条目路径无父目录")?.to_path_buf();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("创建自启目录 {} 失败", dir.display()))?;
    std::fs::write(&entry, content)
        .with_context(|| format!("写入自启条目 {} 失败", entry.display()))?;
    Ok(())
}

/// 关自启:删条目(NotFound = 幂等成功,对齐 Windows 删 Run 值语义)。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn disable() -> anyhow::Result<()> {
    use anyhow::Context as _;
    let home = home_dir().context("解析用户 HOME 失败")?;
    let entry = autostart_entry_path(&home);
    match std::fs::remove_file(&entry) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(anyhow::Error::new(err)
                .context(format!("删除自启条目 {} 失败", entry.display())));
        }
    }
    Ok(())
}

/// Linux:AppImage 挂载点形态 → 抽取稳定路径(版本戳防重抽);其余形态
/// (deb/前缀安装、cargo 构建)路径视为稳定,直接指自身。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn ensure_stable_bin(
    exe: &Path,
    home: &Path,
) -> anyhow::Result<std::path::PathBuf> {
    if !is_ephemeral_mount(exe) {
        return Ok(exe.to_path_buf());
    }
    let dir = stable_bin_dir(home);
    let stamp = std::fs::read_to_string(dir.join(STAMP_FILE)).ok();
    if needs_extract(stamp.as_deref(), VERSION) {
        extract_mtdssd_stable(exe, &dir, VERSION)
    } else {
        Ok(dir.join(DAEMON_BIN))
    }
}

/// 抽取二进制至稳定路径:临时名写入(半程失败不留半截)→ 授权 0755 →
/// rename 就位 → 版本戳落盘(戳在后:戳写失败则下次 needs_extract 仍
/// 真,自动补抽,幂等自愈)。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn extract_mtdssd_stable(
    source: &Path,
    dest_dir: &Path,
    version: &str,
) -> anyhow::Result<std::path::PathBuf> {
    use anyhow::Context as _;
    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("创建稳定路径目录 {} 失败", dest_dir.display()))?;
    let dest = dest_dir.join(DAEMON_BIN);
    let tmp = dest_dir.join(extract_tmp_name(std::process::id()));
    std::fs::copy(source, &tmp).with_context(|| {
        format!(
            "抽取 {} → {} 失败",
            source.display(),
            tmp.display()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("授权 {} 0755 失败", tmp.display()))?;
    }
    std::fs::rename(&tmp, &dest)
        .with_context(|| format!("就位 {} → {} 失败", tmp.display(), dest.display()))?;
    std::fs::write(dest_dir.join(STAMP_FILE), version)
        .with_context(|| format!("写版本戳 {} 失败", dest_dir.join(STAMP_FILE).display()))?;
    Ok(dest)
}

/// 真实用户 HOME(unix 桌面恒有;缺失按 Err 交调用方)。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn home_dir() -> anyhow::Result<std::path::PathBuf> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| anyhow::anyhow!("环境变量 HOME 缺失,无法定位自启条目目录"))
}

/// settings.autostart 读取(启动刷新的 consent 门;与设置面同源
/// MTDSS_HOME;文件缺失/损坏/字段缺席一律按 false——无勾选不动文件)。
#[cfg(all(any(target_os = "linux", target_os = "macos"), not(test)))]
fn autostart_enabled_in_settings() -> bool {
    let home = mtdss_ipc::mtdss_home();
    std::fs::read_to_string(home.join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("autostart").and_then(serde_json::Value::as_bool))
        .unwrap_or(false)
}
