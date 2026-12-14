//! unix 开机自启纯函数测试(V4-3 T4):.desktop/plist 内容生成、AppImage
//! 挂载点判定、版本戳判定、失效清扫决策。纯函数跨平台可测(Windows/WSL/
//! CI ubuntu 全跑);写文件动作(抽取/落条目/清扫删除)不进测试进程
//! (V3-2 副作用纪律),真身由实机验证(mac mini LaunchAgent / testvm
//! GNOME,见任务报告)。
//!
//! 注:条目 Exec/Program **不带参数**——mtdssd 无 `--tray` 旗标(托盘
//! 缺省开,仅 `--no-tray` 关,main.rs Args),且 Windows Run 键同形为裸
//! exe(对齐「登录拉起 mtdssd」语义)。

use mtdss_daemon::autostart_unix as au;
use std::path::Path;

// ---------- .desktop 内容(Linux) ----------

/// Exec 必须引号包裹完整二进制路径(XDG Exec 引用规则),条目形态为
/// Application 且点名 Synshu。
#[test]
fn desktop_entry_quotes_bin_path_in_exec() {
    let c = au::desktop_entry_content(Path::new("/opt/synshu/mtdssd"));
    assert!(c.contains("[Desktop Entry]"), "必须是 desktop entry 头");
    assert!(c.contains("Type=Application"), "登录自启条目 = Application");
    assert!(c.contains("Name=Synshu"), "品牌名必须在场");
    assert!(
        c.contains("Exec=\"/opt/synshu/mtdssd\""),
        "Exec 必须引号包裹完整路径,实得:{c}"
    );
    assert!(!c.contains("--no-tray"), "绝不带 no-tray(托盘是产品面)");
}

/// 含空格/引号/反斜杠/`%` 的路径:引号包裹 + XDG 转义,且能被条目解析器
/// 原样解回(清扫读的是我们自己写的条目,必须可逆;`%` 写作 `%%`,解析
/// 必须还原——评审 fix#2,漏还原会令含 `%` 的 HOME 路径被 sweep 误判
/// 不存在→误删有效条目)。
#[test]
fn desktop_entry_escapes_and_roundtrips_through_entry_bin_path() {
    for raw in [
        "/opt/my dir/mtdssd",
        "/op\"quote/mtdssd",
        "/back\\slash/mtdssd",
        "/home/u/per%cent/mtdssd",
        "/home/u/100%25/mtdssd",
    ] {
        let c = au::desktop_entry_content(Path::new(raw));
        let parsed = au::entry_bin_path(&c).expect("自产条目必须解析得出二进制路径");
        assert_eq!(
            parsed.to_string_lossy(),
            raw,
            "Exec 转义→解析必须原样往返(输入 {raw})"
        );
    }
}

/// 抽取临时名按进程唯一值区分(评审 fix#1,竞速面钉死):两个 daemon 并发
/// 抽取(稳定副本启动刷新 × AppImage RPC enable)必须互不互写同一 tmp。
#[test]
fn extract_tmp_names_differ_per_process_unique() {
    let a = au::extract_tmp_name(100);
    let b = au::extract_tmp_name(200);
    assert_ne!(a, b, "不同进程唯一值必须得到不同 tmp 名(并发抽取竞速)");
    assert!(a.starts_with("mtdssd.extract-tmp."), "tmp 名形态必须可辨识:{a}");
    assert_eq!(au::extract_tmp_name(100), a, "同唯一值名稳定(可清理定位)");
}

// ---------- LaunchAgent plist 内容(macOS) ----------

/// plist 必须钉死 Label(top.mtdss.synshu)、Program(完整路径)与
/// RunAtLoad(登录拉起)。
#[test]
fn plist_content_pins_program_and_run_at_load() {
    let bin = "/Applications/Synshu.app/Contents/Resources/mtdssd";
    let c = au::plist_content(Path::new(bin));
    assert!(c.contains("<key>Label</key>"), "Label 键必须在场");
    assert!(c.contains("<string>top.mtdss.synshu</string>"), "Label = top.mtdss.synshu");
    assert!(c.contains("<key>Program</key>"), "Program 键必须在场");
    assert!(
        c.contains(&format!("<string>{bin}</string>")),
        "Program 必须是完整路径原样,实得:{c}"
    );
    assert!(c.contains("<key>RunAtLoad</key>"), "RunAtLoad 键必须在场");
    assert!(c.contains("<true/>"), "RunAtLoad 必须为 true(登录拉起)");
}

/// plist 的 XML 转义与解析可逆(& 等保留字不破坏往返)。
#[test]
fn plist_content_roundtrips_through_entry_bin_path() {
    for raw in ["/Applications/Synshu.app/Contents/Resources/mtdssd", "/opt/a&b/mtdssd"] {
        let c = au::plist_content(Path::new(raw));
        let parsed = au::entry_bin_path(&c).expect("自产 plist 必须解析得出二进制路径");
        assert_eq!(parsed.to_string_lossy(), raw, "Program 转义→解析必须原样往返");
    }
}

// ---------- AppImage 挂载点判定 ----------

/// /tmp/.mount_* 为 AppImage 运行时挂载点(跨会话失效);其余路径一律
/// 非临时。`.mount_` 名但不在 /tmp 下不算(防用户目录同名误判)。
#[test]
fn is_ephemeral_mount_matches_only_tmp_dot_mount() {
    assert!(au::is_ephemeral_mount(Path::new("/tmp/.mount_Xyz/AppRun")));
    assert!(au::is_ephemeral_mount(Path::new(
        "/tmp/.mount_Xyz/usr/lib/Synshu/mtdssd"
    )));
    assert!(!au::is_ephemeral_mount(Path::new("/usr/bin")));
    assert!(!au::is_ephemeral_mount(Path::new("/tmp/mtdssd")));
    assert!(!au::is_ephemeral_mount(Path::new(
        "/home/u/.mount_lookalike/mtdssd"
    )));
}

// ---------- 版本戳判定 ----------

/// 戳缺失(首抽)/不等(换版)→ 必须抽;相等(含尾换行)→ 免抽。
#[test]
fn needs_extract_when_stamp_missing_or_mismatched() {
    assert!(au::needs_extract(None, "1.6.0"), "无戳 = 首抽");
    assert!(au::needs_extract(Some("1.5.0"), "1.6.0"), "版本变更 = 重抽");
    assert!(!au::needs_extract(Some("1.6.0"), "1.6.0"), "同版免抽");
    assert!(!au::needs_extract(Some("1.6.0\n"), "1.6.0"), "戳尾换行不影响判定");
    assert!(!au::VERSION.is_empty(), "版本常量必须可读(CARGO_PKG_VERSION)");
}

// ---------- 失效清扫决策 ----------

/// Exec 指向不存在路径 / 条目损坏(解析不出二进制)→ 判删;无条目 →
/// 无可清扫;指向真存在的稳定路径 → 保留。
#[test]
fn sweep_stale_flags_missing_bin_and_corrupt_entry() {
    assert!(
        au::sweep_stale(Some("Exec=\"/definitely/not/here-04a7/mtdssd\"\n")),
        "指向不存在的二进制 = 陈旧(删条目)"
    );
    assert!(
        au::sweep_stale(Some("[Desktop Entry]\nName=损\n")),
        "解析不出二进制 = 条目损坏(删条目)"
    );
    assert!(!au::sweep_stale(None), "无条目 = 无可清扫");
    let exe = std::env::current_exe().unwrap();
    assert!(
        !au::sweep_stale(Some(&au::desktop_entry_content(&exe))),
        "指向真存在的稳定路径 = 保留(desktop 形态)"
    );
    assert!(
        !au::sweep_stale(Some(&au::plist_content(&exe))),
        "指向真存在的稳定路径 = 保留(plist 形态)"
    );
}

/// 挂载点内**真存在**的二进制也判陈旧(unix 实存验证 ephemeral 分支;
/// 挂载点跨会话失效,本会话在场不可信)。TempDir 自动清理零残留。
#[cfg(unix)]
#[test]
fn sweep_stale_flags_live_ephemeral_mount_target() {
    let mount = tempfile::Builder::new()
        .prefix(".mount_")
        .tempdir_in(std::env::temp_dir())
        .expect("临时挂载点目录创建失败");
    let bin = mount.path().join("usr/lib/Synshu/mtdssd");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(&bin, b"").unwrap();
    assert!(au::is_ephemeral_mount(&bin), "实存挂载点必须判临时");
    let content = format!("Exec=\"{}\"\n", bin.display());
    assert!(
        au::sweep_stale(Some(&content)),
        "挂载点内真存在的二进制也判陈旧(跨会话失效)"
    );
}
