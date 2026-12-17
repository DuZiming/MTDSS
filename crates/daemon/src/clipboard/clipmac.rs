//! macOS 剪贴板系统层(V4-3 T10,仅 macOS):NSPasteboard 捕获/写回 +
//! Carbon 热键 + 文件退路下载链(Windows clipwin / Linux clipx11 的
//! macOS 对等层;spec §4 T0 尖刺裁定面)。
//!
//! ## 线程模型(T0 尖刺模式 = 托盘宿主泵复用)
//!
//! AppKit 面全部主线程亲和(NSPasteboard 读写、NSBitmapImageRep TIFF
//! 归一、Carbon RegisterEventHotKey)。mtdssd 的 macOS 入口把主线程交给
//! 托盘宿主(`tray::macos_tray_main` → `macos_tray_body` 泵环,150ms
//! 拍),本层**复用该泵**:`start`(lib.rs 托盘同门处调用)恰一次领取
//! `clip_cmd_take()` 单槽存进程级槽,`pump_tick()`(tray.rs 泵环每拍
//! 调用)完成命令缝排干 / changeCount 500ms 轮询 / 下载落箱回写。托盘
//! 宿主缺席(--no-tray/测试/嵌入形态)槽永不被消费,api 命令面缓冲/
//! 满弃无害空转(T7 cmd 注);宿主在场但托盘装配早期失败 = 剪切板层
//! 一并缺席(降级留痕,不拦 daemon 主链)。
//!
//! ## 捕获语义(changeCount 500ms 档 + 去抖 + 回声)
//!
//! 泵上轮询 `changeCount`(T0 M2 实证形态):**首见只记不读、隔拍稳定
//! 才读**(纯函数 [`debounce_tick`],写方连续多笔写的中间态不进捕获);
//! 启动首拍 = 基线锚定(不倒捕旧内容,clipwin/clipx11 同规)。读取序
//! (T0 brief):public.file-url 数组 → 图片(public.png / public.tiff,
//! **TIFF 经 NSBitmapImageRep 归一 PNG**,再 PNG→DIB 入条目模型)→
//! 文字(UTF-8);三序决策纯函数 [`capture_arm`]。自写回声:写回后
//! [`echo_local::SelfWrites`](键 = 条目 id)命中即吞;**下载落箱回写**
//! 的第二重回声由路径域过滤([`filter_clip_echo`]:落箱目录 = 收件目录
//! 「剪切板」子目录,该目录下的捕获整批吞/混合剔)——下载产物是本机
//! 新文件,条目 id 与远端源条目必然不同,内容键回声表管不住。
//!
//! ## 写回语义(ClipCmd 消费,write_cmd_for 同源)
//!
//! 文字 = clearContents + setString;位图 = DIB→PNG 归一 + setData;
//! 文件双源:本机源(origin = 自己)= **真 file URL 数组即刻写**
//! (writeObjects 的 NSURL 数组——writeObjects 前必须 clearContents,
//! T0 尖刺实证否则静默不写);远端源 = **T0 裁定退路**:文件承诺
//! (NSFilePromiseProvider)Finder 粘贴不消费(T0 M3 ✗)→「下载落
//! 收件箱(收件目录「剪切板」子目录)后真文件 URL 入板」——既有
//! download 作业流(jobs.start_download + wait)在 daemon 运行时上跑,
//! 完成回调经内部通道投回泵拍写板;期间 toast「正在拉取 N 个文件…」,
//! 失败 toast 明示、板不动。下载期间用户翻动剪切板(changeCount 变)
//! = 完成回写整笔跳过(用户现行内容优先,Windows PasteBack 守卫同
//! 语义),文件仍在收件箱可查。同源结构对等物:Linux 文件臂走 FUSE
//! (T8),mac 走下载(结构不变语义降级,spec §4 风险#2 预案)。
//!
//! ## 热键与 toast
//!
//! Carbon RegisterEventHotKey Alt+Shift+V(optionKey|shiftKey +
//! kVK_ANSI_V)→ InstallEventHandler 键类热键事件 →
//! `uilaunch::open_clipboard_page`(T8 同入口);注册失败仅 warn(被占
//! 是常态,热键缺席不拦捕获)。toast 经 mac-notification-sys(尖刺同版
//! 0.6;**后台线程 + asynchronous(true)**——T0 M4 两坑:主线程直调
//! dispatch_sync 自死锁、默认等送达回调同面)。
//!
//! ## 已知边界(留痕不装死)
//!
//! - 文件承诺不入:NSFilePromiseProvider 写入板类型正确但 Finder 不消
//!   费(T0 M3 定案走退路;跨进程 promise owner/XPC 补全留后续余员票);
//! - 并发远端拉取单飞:上一批在场时新「复制」忽略 + toast(收件箱落
//!   盘的文件不受影响,可从剪切板页重试);
//! - Carbon 热键事件经 runMode 泵分发(T0 未单测此项,实机验证面;
//!   失败形态 = 热键不响应,捕获/写回不受影响)。

// ---------------------------------------------------------------------------
// 纯面(跨平台编译,内联单测全平台跑;无依赖无 cfg)
// ---------------------------------------------------------------------------

/// changeCount 档(人手速复制事件,500ms 与 T0 尖刺/Windows 档一致)。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

/// 下载落箱子目录名(收件目录下的固定子目录:下载产物落点 + 捕获回声
/// 过滤域——见模块注「下载落箱回写的第二重回声」)。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const CLIP_DOWNLOAD_SUBDIR: &str = "剪切板";

/// 下载落箱目录(纯函数:收件目录 + [`CLIP_DOWNLOAD_SUBDIR`])。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn clip_download_dir(recv_dir: &std::path::Path) -> std::path::PathBuf {
    recv_dir.join(CLIP_DOWNLOAD_SUBDIR)
}

/// 去抖决策出参(纯数据):`seen` = 已锚定的 changeCount,`candidate` =
/// 在场候选(首见只记),`fire` = 隔拍稳定 → 读板捕获。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DebounceOutcome {
    pub seen: i64,
    pub candidate: Option<i64>,
    pub fire: bool,
}

/// changeCount 去抖决策(纯函数,单测直驱):三态——
/// - `current == seen`:稳定,清候选(陈旧候选不滞留),不读;
/// - `candidate == Some(current)`:候选隔拍仍在(板未再翻)→ 读板捕获
///   (latest-wins:此刻读到的即最终内容);
/// - 其余(新值首见):只记候选,下一拍再判(写方连续多笔写的中间态
///   不进捕获)。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn debounce_tick(seen: i64, candidate: Option<i64>, current: i64) -> DebounceOutcome {
    if current == seen {
        DebounceOutcome {
            seen,
            candidate: None,
            fire: false,
        }
    } else if candidate == Some(current) {
        DebounceOutcome {
            seen: current,
            candidate: None,
            fire: true,
        }
    } else {
        DebounceOutcome {
            seen,
            candidate: Some(current),
            fire: false,
        }
    }
}

/// 读取序臂(brief 钉死三序:files → image → text;image 内 PNG 优先于
/// TIFF——PNG 字节已是归一形态,TIFF 须 AppKit 转换)。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureArm {
    /// 文件臂(public.file-url 数组,非空才判有)。
    Files,
    /// 位图臂 public.png(字节直接归一)。
    Png,
    /// 位图臂 public.tiff(NSBitmapImageRep 归一 PNG)。
    Tiff,
    /// 文字臂(UTF-8,非空才判有)。
    Text,
    /// 三臂皆无(板空/不可捕形态)。
    None,
}

/// 读取序决策(纯函数,单测直驱;与 clip_parse target_preference 的
/// X11 三序、Windows CF_HDROP→DIB→TEXT 三序同构):files 非空 → Files;
/// 否则 PNG 在场 → Png;否则 TIFF 在场 → Tiff;否则文字非空 → Text;
/// 全无 → None。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn capture_arm(
    has_files: bool,
    has_png: bool,
    has_tiff: bool,
    has_text: bool,
) -> CaptureArm {
    if has_files {
        CaptureArm::Files
    } else if has_png {
        CaptureArm::Png
    } else if has_tiff {
        CaptureArm::Tiff
    } else if has_text {
        CaptureArm::Text
    } else {
        CaptureArm::None
    }
}

/// 文件条目源判定(纯函数,单测直驱):origin = "local" 字面(本地捕获
/// 的历史条目)或 = 本机 device id = 本机源;其余 = 远端源(走下载退路)。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn is_local_origin(origin: &str, self_device: &str) -> bool {
    origin == "local" || origin == self_device
}

/// 捕获执行门(纯函数,单测直驱;评审 Important#1):自动捕获开关关 =
/// 轮询拍**零读取**——门必须在读取面(read_board/AppKit 图片解码/缩略
/// 图 JPEG/store blob 落盘)之前,否则关闭期孤儿 blob 随复制线性增长
/// (capture.rs 终审修要防的形态;clipx11 开关前置「关=零动作」同语义)。
/// `seen` 基线仍由去抖推进,复开不倒捕旧内容。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn capture_gate_open(capture_enabled: bool) -> bool {
    capture_enabled
}

/// 落箱回声过滤(纯函数,单测直驱):路径全落下载落箱目录 = 自家下载
/// 回写被回读,整批不捕(clipx11 `filter_fuse_echo` 的路径域对等物——
/// 下载产物是本机新文件,条目 id 与远端源条目必然不同,内容键回声表
/// 管不住);混合形态剔落箱路径继续(剔空 = None);空表 = None。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn filter_clip_echo(
    paths: Vec<std::path::PathBuf>,
    clip_dir: &std::path::Path,
) -> Option<Vec<std::path::PathBuf>> {
    if paths.is_empty() {
        return None;
    }
    let under = paths.iter().filter(|p| p.starts_with(clip_dir)).count();
    if under == paths.len() {
        return None;
    }
    Some(
        paths
            .into_iter()
            .filter(|p| !p.starts_with(clip_dir))
            .collect(),
    )
}

/// 远端路径取基名(跨分隔符):Unix `Path::file_name` 不认 `\`,Windows
/// 源路径(如 `C:\Users\…\报告.txt`)整串被当文件名 → 落箱件按整串寻址
/// 恒 miss。R2 第二现场 M3 根修(mac 复制远端文件:拉取完成但「落箱文
/// 件不可见」板不动,Finder 粘贴恒空)。`/` 与 `\` 双分隔取末段;尾分
/// 隔剥离后空串 = None。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn remote_path_basename(s: &str) -> Option<&str> {
    let t = s.trim_end_matches(['/', '\\']);
    let start = t.rfind(['/', '\\']).map(|p| p + 1).unwrap_or(0);
    let name = &t[start..];
    (!name.is_empty()).then_some(name)
}

/// 下载落箱收集(纯 fs 面,单测跨平台直驱):源路径表 → 各自基名在落
/// 箱目录的本地落盘件(存在性过滤;skip 命中的旧件同内容等效在列);
/// 保源序;全缺席 = None(拉取完成但产物不可见,调用方 toast 明示)。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn collect_landed(
    dir: &std::path::Path,
    source_paths: &[String],
) -> Option<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    for s in source_paths {
        let Some(name) = remote_path_basename(s) else {
            continue;
        };
        let local = dir.join(name);
        if std::fs::metadata(&local)
            .map(|m| m.is_file())
            .unwrap_or(false)
        {
            out.push(local);
        }
    }
    (!out.is_empty()).then_some(out)
}

// ---------------------------------------------------------------------------
// 内联单测(纯面;Windows/WSL/CI/mac host 直跑)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::{
        capture_arm, capture_gate_open, clip_download_dir, collect_landed, debounce_tick,
        filter_clip_echo, is_local_origin, remote_path_basename, CaptureArm, DebounceOutcome,
        CLIP_DOWNLOAD_SUBDIR,
    };
    use std::path::{Path, PathBuf};

    /// 去抖决策矩阵(brief Step 1):基线/稳定不读、新值首见只记、隔拍
    /// 稳定才读、中间态多笔写 latest-wins。
    #[test]
    fn debounce_tick_matrix() {
        // 基线锚定后板未翻:不读,候选清
        let out = debounce_tick(17, Some(17), 17);
        assert_eq!(
            out,
            DebounceOutcome {
                seen: 17,
                candidate: None,
                fire: false
            },
            "稳定 = 不读 + 候选清"
        );
        // 新值首见:只记候选,不读
        let out = debounce_tick(17, None, 18);
        assert_eq!(
            out,
            DebounceOutcome {
                seen: 17,
                candidate: Some(18),
                fire: false
            },
            "首见只记不读"
        );
        // 候选隔拍仍在:读板捕获(latest-wins,读到即最终内容)
        let out = debounce_tick(17, Some(18), 18);
        assert_eq!(
            out,
            DebounceOutcome {
                seen: 18,
                candidate: None,
                fire: true
            },
            "隔拍稳定 = fire"
        );
        // 写方连续多笔写(18 未稳定又翻 19):候选整槽置换,中间态不捕
        let out = debounce_tick(17, Some(18), 19);
        assert_eq!(
            out,
            DebounceOutcome {
                seen: 17,
                candidate: Some(19),
                fire: false
            },
            "中间态被新值置换(18 永不 fire)"
        );
        // 换代后旧候选不滞留:回到已锚定值,候选清
        let out = debounce_tick(19, Some(18), 19);
        assert!(!out.fire && out.candidate.is_none(), "陈旧候选不滞留");
    }

    /// 读取序决策矩阵(brief Step 1:files → image → text;image 内 PNG
    /// 优先 TIFF;全无 = None)。
    #[test]
    fn capture_arm_matrix() {
        // 全在场:文件领走
        assert_eq!(capture_arm(true, true, true, true), CaptureArm::Files);
        // 无文件:PNG 优先 TIFF(归一形态直用)
        assert_eq!(capture_arm(false, true, true, true), CaptureArm::Png);
        // 只有 TIFF
        assert_eq!(capture_arm(false, false, true, true), CaptureArm::Tiff);
        // 只有文字
        assert_eq!(capture_arm(false, false, false, true), CaptureArm::Text);
        // 全无
        assert_eq!(capture_arm(false, false, false, false), CaptureArm::None);
        // 空文件表不算有(调用方以非空判)
        assert_eq!(capture_arm(false, false, false, false), CaptureArm::None);
        // 文件 + 位图:文件优先
        assert_eq!(capture_arm(true, false, true, false), CaptureArm::Files);
    }

    /// 源判定矩阵(brief Step 1:退路判定 = origin_device 本机 vs 远端):
    /// "local" 字面与自机 id = 本机源(真 URL 即刻写);他机 id = 远端源
    /// (下载退路);空自机 id(未登录)下 "local" 仍本机。
    #[test]
    fn local_origin_matrix() {
        assert!(is_local_origin("local", "dev-a"));
        assert!(is_local_origin("dev-a", "dev-a"), "自机 id = 本机源");
        assert!(!is_local_origin("dev-b", "dev-a"), "他机 = 远端源");
        assert!(!is_local_origin("", "dev-a"));
        assert!(is_local_origin("local", ""), "未登录下 local 字面仍本机");
        assert!(!is_local_origin("dev-x", ""), "未登录下他机仍远端");
    }

    /// 捕获执行门(评审 Important#1):关 = 零读取(门在读取面之前,
    /// 关闭期免读板/解码/落 blob);开 = 正常读取。
    #[test]
    fn capture_gate_off_is_zero_read() {
        assert!(!capture_gate_open(false), "关 = 零读取直返");
        assert!(capture_gate_open(true), "开 = 正常读取");
    }

    /// 落箱回声过滤矩阵(clipx11 filter_fuse_echo 对等语义):全落箱 =
    /// 整批吞;混合 = 剔落箱继续;剔空 = None;空表 = None;相似前缀不
    /// 误吞。
    #[test]
    fn clip_echo_filter_matrix() {
        let dir = Path::new("/Users/kk/Docs/MTDSS/剪切板");
        let d1 = dir.join("拉取件1.bin");
        let d2 = dir.join("拉取件2.txt");
        let real = PathBuf::from("/Users/kk/文档/real.txt");
        // 全落箱:None(整批吞,自家下载回写回读)
        assert_eq!(filter_clip_echo(vec![d1.clone(), d2.clone()], dir), None);
        // 混合:剔落箱留真实
        assert_eq!(
            filter_clip_echo(vec![d1.clone(), real.clone()], dir),
            Some(vec![real.clone()])
        );
        // 相似前缀目录(剪切板备份)不误吞
        let near = PathBuf::from("/Users/kk/Docs/MTDSS/剪切板备份/x.txt");
        assert_eq!(
            filter_clip_echo(vec![near.clone()], dir),
            Some(vec![near]),
            "starts_with 面不吞相似前缀目录"
        );
        // 空表 = None
        assert_eq!(filter_clip_echo(Vec::new(), dir), None);
    }

    /// 下载落箱目录(纯函数):收件目录 + 固定子目录名。
    #[test]
    fn download_dir_layout() {
        let recv = Path::new("/Users/kk/Documents/MTDSS");
        let dir = clip_download_dir(recv);
        assert_eq!(
            dir,
            PathBuf::from("/Users/kk/Documents/MTDSS").join(CLIP_DOWNLOAD_SUBDIR),
            "落箱目录 = 收件目录/剪切板"
        );
        assert_eq!(CLIP_DOWNLOAD_SUBDIR, "剪切板");
    }

    /// 落箱收集:基名映射 + 存在性过滤 + 源序保真 + 全缺席 None。
    /// 源路径是远端 POSIX 形态(基名解析跨平台一致)。
    #[test]
    fn collect_landed_matrix() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("报告.txt");
        let b = dir.path().join("照片.png");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"bb").unwrap();
        // R2 第二现场 M3:Windows 源路径(反斜杠)在 Unix 宿主上
        // Path::file_name 整串不拆 → 落箱恒「不可见」;跨分隔基名修复。
        let win_sources = vec!["C:\\Users\\x\\AppData\\Local\\Temp\\报告.txt".to_string()];
        assert_eq!(
            collect_landed(dir.path(), &win_sources),
            Some(vec![dir.path().join("报告.txt")]),
            "Windows 反斜杠源路径 → 基名映射(R2 M3 根修)"
        );
        // 混合盘符形态与尾分隔
        assert_eq!(
            remote_path_basename("C:\\报告.txt"),
            Some("报告.txt"),
            "盘符裸路径基名"
        );
        assert_eq!(remote_path_basename("/posix/dir/文件/"), Some("文件"));
        assert_eq!(remote_path_basename("裸名.txt"), Some("裸名.txt"));
        assert_eq!(remote_path_basename("/"), None, "纯分隔无基名");
        assert_eq!(remote_path_basename(""), None, "空串无基名");
        // 源序保真 + 基名映射落箱
        let sources = vec![
            "/remote/deep/报告.txt".to_string(),
            "/remote/照片.png".to_string(),
        ];
        assert_eq!(
            collect_landed(dir.path(), &sources),
            Some(vec![a, b]),
            "源序 + 基名映射"
        );
        // 缺席项过滤(部分在场)
        let sources = vec![
            "/remote/报告.txt".to_string(),
            "/remote/幽灵.bin".to_string(),
        ];
        assert_eq!(
            collect_landed(dir.path(), &sources),
            Some(vec![dir.path().join("报告.txt")]),
            "缺席项剔除"
        );
        // 全缺席 / 空表 / 无基名 → None
        assert_eq!(collect_landed(dir.path(), &["/remote/幽灵.bin".to_string()]), None);
        assert_eq!(collect_landed(dir.path(), &[]), None);
        // 目录件不算落盘(is_file 过滤)
        let sub = dir.path().join("子目录");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(
            collect_landed(dir.path(), &["/remote/子目录".to_string()]),
            None,
            "目录件不算落盘"
        );
    }
}

// ---------------------------------------------------------------------------
// macOS 执行面(AppKit / Carbon / 下载退路;cfg(target_os = "macos"))
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::Instant;

    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::ProtocolObject;
    use objc2::{ClassType, MainThreadMarker};
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardTypePNG,
        NSPasteboardTypeString, NSPasteboardTypeTIFF, NSPasteboardWriting,
    };
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSBundle, NSString, NSURL};
    use tokio::runtime::Handle;
    use tokio::sync::mpsc::Receiver;

    use crate::clipboard::capture::{self, build_files_entry, build_image_entry, build_text_entry};
    use crate::clipboard::clip_parse as cp;
    use crate::clipboard::cmd::ClipCmd;
    use crate::clipboard::echo_local::SelfWrites;
    use crate::state::DaemonState;

    use super::{
        capture_arm, capture_gate_open, clip_download_dir, collect_landed, debounce_tick,
        filter_clip_echo, is_local_origin, POLL_INTERVAL, CaptureArm, DebounceOutcome,
    };

    // -- Carbon HIToolbox 最小 FFI(全局热键;无 ObjC 依赖) --

    type OsStatus = i32;
    /// kEventClassKeyboard('key ')
    const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"key ");
    /// kEventHotKeyPressed
    const K_EVENT_HOT_KEY_PRESSED: u32 = 6;
    /// kEventParamDirectObject('----')
    const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
    /// typeEventHotKeyID('hkid')
    const K_TYPE_EVENT_HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
    /// kVK_ANSI_V(ANSI 布局 'V' 键码)
    const K_VK_ANSI_V: u32 = 9;
    /// optionKey(Alt)
    const K_MOD_OPTION: u32 = 1 << 11;
    /// shiftKey
    const K_MOD_SHIFT: u32 = 1 << 9;
    /// 热键签名/编号(自家域,防撞他方注册)
    const HOTKEY_SIGNATURE: u32 = u32::from_be_bytes(*b"Mtds");
    const HOTKEY_ID: u32 = 1;
    /// eventNotHandledErr(非自家热键事件的透传应答)
    const EVENT_NOT_HANDLED_ERR: OsStatus = -9899;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventHotKeyId {
        signature: u32,
        id: u32,
    }

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        fn GetApplicationEventTarget() -> *mut core::ffi::c_void;
        fn InstallEventHandler(
            target: *mut core::ffi::c_void,
            upp: *mut core::ffi::c_void,
            num_types: u32,
            types: *const EventTypeSpec,
            user_data: *mut core::ffi::c_void,
            out_handler: *mut *mut core::ffi::c_void,
        ) -> OsStatus;
        fn RegisterEventHotKey(
            key_code: u32,
            modifiers: u32,
            hot_key_id: EventHotKeyId,
            target: *mut core::ffi::c_void,
            options: u32,
            out_ref: *mut *mut core::ffi::c_void,
        ) -> OsStatus;
        fn ReceiveNextEvent(
            in_num_types: u32,
            in_list: *const EventTypeSpec,
            in_timeout: f64,
            in_retrieve_event: u8,
            out_event: *mut *mut core::ffi::c_void,
        ) -> OsStatus;
        fn GetEventDispatcherTarget() -> *mut core::ffi::c_void;
        fn SendEventToEventTarget(event: *mut core::ffi::c_void, target: *mut core::ffi::c_void) -> OsStatus;
        fn ReleaseEvent(event: *mut core::ffi::c_void) -> OsStatus;
        fn GetEventParameter(
            event: *const core::ffi::c_void,
            name: u32,
            desired_type: u32,
            actual_type: *mut u32,
            buffer_size: u32,
            actual_size: *mut u32,
            data: *mut core::ffi::c_void,
        ) -> OsStatus;
    }

    /// 热键事件回调(主线程事件环分发):自家 id → 剪切板页(T8 同入口);
    /// 其余透传 eventNotHandledErr。
    extern "C" fn hotkey_handler(
        _call_ref: *mut core::ffi::c_void,
        event: *const core::ffi::c_void,
        _user_data: *mut core::ffi::c_void,
    ) -> OsStatus {
        let mut hk = EventHotKeyId {
            signature: 0,
            id: 0,
        };
        let st = unsafe {
            GetEventParameter(
                event,
                K_EVENT_PARAM_DIRECT_OBJECT,
                K_TYPE_EVENT_HOT_KEY_ID,
                core::ptr::null_mut(),
                core::mem::size_of::<EventHotKeyId>() as u32,
                core::ptr::null_mut(),
                &mut hk as *mut EventHotKeyId as *mut core::ffi::c_void,
            )
        };
        if st == 0 && hk.id == HOTKEY_ID {
            tracing::info!("Alt+Shift+V 热键触发,拉起剪切板页");
            // fire-and-forget(失败仅 warn——uilaunch 注)
            crate::uilaunch::open_clipboard_page();
            0 // noErr(已处置)
        } else {
            EVENT_NOT_HANDLED_ERR
        }
    }

    /// Alt+Shift+V 全局热键注册(Carbon;返回是否注册成功)。失败仅留痕,
    /// 组合键被占是常态,热键缺席不拦捕获(clipx11 XGrabKey 同口径)。
    fn install_hotkey() -> bool {
        let target = unsafe { GetApplicationEventTarget() };
        // NewEventHandlerUPP 在现代 SDK 是 C 宏(纯指针强转,无导出符号
        // ——链接实锤:-framework Carbon 无 _NewEventHandlerUPP),此处
        // 同语义函数指针裸转(64-bit macOS 上 UPP == 函数指针本体;
        // clippy transmutes_expressible_as_ptr_casts 亦钉此形态)。
        let upp = hotkey_handler as *mut core::ffi::c_void;
        let types = [EventTypeSpec {
            event_class: K_EVENT_CLASS_KEYBOARD,
            event_kind: K_EVENT_HOT_KEY_PRESSED,
        }];
        let mut handler_ref: *mut core::ffi::c_void = core::ptr::null_mut();
        let st_install = unsafe {
            InstallEventHandler(
                target,
                upp,
                1,
                types.as_ptr(),
                core::ptr::null_mut(),
                &mut handler_ref,
            )
        };
        let hk = EventHotKeyId {
            signature: HOTKEY_SIGNATURE,
            id: HOTKEY_ID,
        };
        let mut hotkey_ref: *mut core::ffi::c_void = core::ptr::null_mut();
        let st_register = unsafe {
            RegisterEventHotKey(
                K_VK_ANSI_V,
                K_MOD_OPTION | K_MOD_SHIFT,
                hk,
                target,
                0,
                &mut hotkey_ref,
            )
        };
        if st_install != 0 || st_register != 0 {
            tracing::warn!(
                install = st_install,
                register = st_register,
                "Alt+Shift+V 热键注册失败(组合键可能被其他程序占用;热键缺席不拦捕获)"
            );
            return false;
        }
        true
    }

    // -- 进程级槽与主线程上下文 --

    /// 泵槽(start 领取的命令缝接收端 + 运行时句柄;主线程 pump_tick 首
    /// 拍领走成 Ctx)。Mutex 非 OnceLock:只写一次读一次,语义直观。
    struct PumpSlot {
        state: std::sync::Arc<DaemonState>,
        rt: Handle,
        rx: Receiver<ClipCmd>,
    }

    static PUMP_SLOT: std::sync::Mutex<Option<PumpSlot>> = std::sync::Mutex::new(None);

    /// 下载落箱完成回调载荷(daemon 运行时任务 → 主线程泵拍)。
    struct FetchDone {
        entry_id: String,
        dir: PathBuf,
        source_paths: Vec<String>,
        /// 发起时的 changeCount(完成回写的翻动守卫原料)。
        start_cc: i64,
        result: Result<(), String>,
    }

    /// 主线程上下文(单线程亲和物:pump_tick 专属;AppKit/Carbon/回声表
    /// 全在此)。
    struct Ctx {
        state: std::sync::Arc<DaemonState>,
        rt: Handle,
        rx: Receiver<ClipCmd>,
        fetch_tx: mpsc::Sender<FetchDone>,
        fetch_rx: mpsc::Receiver<FetchDone>,
        /// 自写回声表(内容键 = 条目 id;clipx11 同形态)。
        echo: SelfWrites<String>,
        /// 自动捕获开关(settings 权威初值;Listen 命令沿)。
        capture_enabled: bool,
        /// changeCount 去抖状态(基线锚定 + 在场候选)。
        seen: i64,
        candidate: Option<i64>,
        /// 最近一次自家写板后的 changeCount(PasteBack 翻动守卫原料)。
        own_write_cc: Option<i64>,
        last_poll: Instant,
        /// 在场远端拉取(单飞守卫;entry_id)。
        fetch_inflight: Option<String>,
    }

    thread_local! {
        static CLIP_CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
    }

    /// 启动 macOS 剪贴板层(lib.rs 托盘同门处调用):恰一次领取命令缝
    /// 接收端存进程级槽(单槽,二次调用即 false——已有层在场,幂等让
    /// 路)。AppKit 面零动作(主线程亲和,归主线程 pump_tick 首拍);托
    /// 盘宿主缺席 = 槽滞留,api 命令面缓冲/满弃无害空转(T7 cmd 注)。
    pub(crate) fn start(state: std::sync::Arc<DaemonState>) -> bool {
        let Some(rx) = state.clip_cmd_take() else {
            return false;
        };
        let Ok(rt) = Handle::try_current() else {
            tracing::error!("clipmac 启动失败:无 tokio 运行时上下文(装配异常)");
            return true;
        };
        let mut slot = PUMP_SLOT.lock().unwrap();
        *slot = Some(PumpSlot { state, rt, rx });
        true
    }

    /// 托盘泵拍(tray.rs macos_tray_body 泵环每拍调用;仅主线程):命令
    /// 缝排干 → 下载落箱回调消费 → changeCount 500ms 档轮询。槽未置(启
    /// 动竞窗/宿主缺席)= 空转。pump_tick 自身无 tokio/AppKit 装配异常
    /// 上抛面(全 catch/Option 化),托盘泵不受剪切板层异常连坐。
    pub(crate) fn pump_tick() {
        CLIP_CTX.with(|cell| {
            let mut slot_opt = cell.borrow_mut();
            if slot_opt.is_none() {
                let taken = PUMP_SLOT.lock().unwrap().take();
                let Some(slot) = taken else {
                    return; // 槽未置:启动竞窗/宿主缺席,空转待下一拍
                };
                *slot_opt = Some(init_ctx(slot));
            }
            let ctx = slot_opt.as_mut().expect("上一分支已装配");
            autoreleasepool(|_pool| {
                tick(ctx);
            });
        });
    }

    /// 首拍装配(主线程):热键注册 + 基线锚定(启动不倒捕旧内容)+
    /// 就绪留痕。
    fn init_ctx(slot: PumpSlot) -> Ctx {
        let capture_enabled = slot.state.clipboard_capture();
        let hotkey_ok = install_hotkey();
        let (fetch_tx, fetch_rx) = mpsc::channel::<FetchDone>();
        let seen = change_count();
        tracing::info!(
            capture = capture_enabled,
            hotkey = hotkey_ok,
            baseline_cc = seen,
            "macOS 剪贴板层就绪(托盘泵复用,500ms 档)"
        );
        Ctx {
            state: slot.state,
            rt: slot.rt,
            rx: slot.rx,
            fetch_tx,
            fetch_rx,
            echo: SelfWrites::new(),
            capture_enabled,
            seen,
            candidate: None,
            own_write_cc: None,
            last_poll: Instant::now(),
            fetch_inflight: None,
        }
    }

    /// Carbon 事件队列排干(实机返工:RunEventLoop 不运转时热键事件滞留
    /// 队列——RegisterEventHotKey 的热键事件**不走 NSApp 的 NSEvent 队
    /// 列**,runMode 泵/nextEvent 排干都拉不到;须显式 ReceiveNextEvent
    /// (NoWait)泵出并 SendEvent 派发进 InstallEventHandler 的处理链。
    /// 队列空即 noErr 返回,150ms 拍上常数开销)。
    fn carbon_pump() {
        unsafe {
            let mut event: *mut core::ffi::c_void = core::ptr::null_mut();
            while ReceiveNextEvent(
                0,
                core::ptr::null(),
                0.0, // kEventDurationNoWait
                1,   // retrieve(取出)
                &mut event,
            ) == 0
            {
                SendEventToEventTarget(event, GetEventDispatcherTarget());
                ReleaseEvent(event);
            }
        }
    }

    /// 泵拍主体:命令缝 → 下载回调 → changeCount 档。命令通道断 =
    /// daemon 收尾(daemon 线程已退场后接收端无从消费,try_recv 返回
    /// Disconnected 即静默空转,随进程退场)。
    fn tick(ctx: &mut Ctx) {
        carbon_pump();
        while let Ok(cmd) = ctx.rx.try_recv() {
            dispatch_cmd(ctx, cmd);
        }
        while let Ok(done) = ctx.fetch_rx.try_recv() {
            finish_fetch(ctx, done);
        }
        if ctx.last_poll.elapsed() >= POLL_INTERVAL {
            ctx.last_poll = Instant::now();
            let cc = change_count();
            let DebounceOutcome {
                seen,
                candidate,
                fire,
            } = debounce_tick(ctx.seen, ctx.candidate, cc);
            ctx.seen = seen;
            ctx.candidate = candidate;
            if fire {
                poll_capture(ctx);
            }
        }
    }

    /// changeCount 现读(主线程;NSPasteboard 单例每次现取,尖刺 M2 形态)。
    fn change_count() -> i64 {
        // NSInteger(isize) -> i64(平台字长内无损)
        NSPasteboard::generalPasteboard().changeCount() as i64
    }

    /// 主线程标记(pump_tick 调用域恒主线程;防御 expect——托盘宿主即主
    /// 线程,不可达)。
    fn mtm() -> MainThreadMarker {
        MainThreadMarker::new().expect("剪贴板泵不在主线程(不可达)")
    }

    // -- 捕获面(读取序 + 条目构建 + 提交) --

    /// 板面三臂原料(读取序的输入;files = file URL 路径表,png/tiff =
    /// 字节,text = UTF-8)。
    struct BoardForms {
        files: Vec<PathBuf>,
        png: Option<Vec<u8>>,
        tiff: Option<Vec<u8>>,
        text: Option<String>,
    }

    /// 板上 PNG/TIFF 字节读入帽(32 MiB;DIB 条目模型帽 24 MiB 的超集,
    /// 超帽病态载荷不做全量进内存)。
    const BOARD_IMAGE_CAP: usize = 32 * 1024 * 1024;

    /// 退路拉取兜底死线(单作业面远超正常传输时长;防 jobs.wait 永挂
    /// 楔死单飞槽——评审 Important#2;超时面文件可能部分落箱,toast 明
    /// 示后可从收件箱核对)。
    const FETCH_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2 * 60 * 60);

    /// 读板(主线程;三臂独立尽力读,失败/缺席 = 臂空——读取序纯决策在
    /// [`capture_arm`]):files = readObjectsForClasses(NSURL) 的 file
    /// URL 路径表(web URL 剔);png = public.png 字节;tiff = public.tiff
    /// 字节;text = UTF-8 串(空串按缺席)。
    fn read_board() -> BoardForms {
        let pb = NSPasteboard::generalPasteboard();
        let files = read_board_files();
        let image_arm = |ty: &'static objc2_app_kit::NSPasteboardType| -> Option<Vec<u8>> {
            let data = pb.dataForType(ty)?;
            let bytes = data.to_vec();
            (bytes.len() <= BOARD_IMAGE_CAP).then_some(bytes)
        };
        let png = image_arm(unsafe { NSPasteboardTypePNG });
        let tiff = image_arm(unsafe { NSPasteboardTypeTIFF });
        let text = pb
            .stringForType(unsafe { NSPasteboardTypeString })
            .map(|s| s.to_string())
            .filter(|t| !t.is_empty());
        BoardForms {
            files,
            png,
            tiff,
            text,
        }
    }

    /// 板面文件臂(file URL 路径表;web URL 剔;多选 = 多 URL)。
    /// [`read_board`] 的 files 半程 + [`ClipCmd::ReadBoardFiles`](T11
    /// system_files 单次读)的执行体——独立成缝:单次读不碰位图/文字臂
    /// (32 MiB 位图载荷不为 files 查询付 memcpy)。
    fn read_board_files() -> Vec<PathBuf> {
        let pb = NSPasteboard::generalPasteboard();
        let classes = NSArray::from_slice(&[<NSURL as ClassType>::class()]);
        let mut files = Vec::new();
        let read = unsafe { pb.readObjectsForClasses_options(&classes, None) };
        if let Some(objs) = read {
            for o in objs.iter() {
                let Ok(url) = o.downcast::<NSURL>() else {
                    continue;
                };
                if !url.isFileURL() {
                    continue;
                }
                if let Some(p) = url.path() {
                    files.push(PathBuf::from(p.to_string()));
                }
            }
        }
        files
    }

    /// TIFF → PNG 归一(NSBitmapImageRep;AppKit API,T0 brief 钉面):
    /// 解不开 = None(臂内落空前进)。
    fn tiff_to_png(tiff: &[u8]) -> Option<Vec<u8>> {
        let _ = mtm(); // NSBitmapImageRep 主线程域防御(与泵同线程恒 Some)
        let data = NSData::with_bytes(tiff);
        let rep = NSBitmapImageRep::imageRepWithData(&data)?;
        // unsafe 面:properties 须为合法属性字典——空字典即默认属性(合法)
        let png = unsafe {
            rep.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        }?;
        Some(png.to_vec())
    }

    /// 去抖 fire 后的捕获(读取序三臂;**开关关 = 零读取直返**(评审
    /// Important#1:门在 read_board/AppKit 解码之前——clipx11「关=零
    /// 动作」同语义;关闭期免主线程全套读板+图片解码+缩略图 JPEG 与
    /// store blob 落盘,孤儿 blob 零增长。`seen` 基线已由去抖推进,复
    /// 开不倒捕)。echo 拦截后走共享提交管线,clipx11/clipwayland 同款
    /// 收口。
    fn poll_capture(ctx: &mut Ctx) {
        if !capture_gate_open(ctx.capture_enabled) {
            tracing::debug!("捕获开关关,零读取(不读板不解码不落 blob)");
            return;
        }
        let forms = read_board();
        let arm = capture_arm(
            !forms.files.is_empty(),
            forms.png.is_some(),
            forms.tiff.is_some(),
            forms.text.is_some(),
        );
        if arm == CaptureArm::None {
            return;
        }
        let device = ctx.state.self_device_id().unwrap_or_default();
        let store = ctx.state.clipboard();
        let now = capture::now_ms();
        let entry = match arm {
            CaptureArm::Files => {
                let clip_dir = clip_download_dir(&ctx.state.recv_dir());
                // 下载落箱回写的第二重回声:整批吞/混合剔(模块注)
                let Some(paths) = filter_clip_echo(forms.files, &clip_dir) else {
                    tracing::debug!("捕获命中下载落箱回声域,整批吞(不翻时刻)");
                    return;
                };
                build_files_entry(&store, &device, &paths, now)
            }
            CaptureArm::Png => {
                let Some(png) = forms.png.as_deref().and_then(cp::png_to_dib) else {
                    return;
                };
                build_image_entry(&store, &device, png, now)
            }
            CaptureArm::Tiff => {
                let Some(png) = forms.tiff.as_deref().and_then(tiff_to_png) else {
                    return;
                };
                let Some(dib) = cp::png_to_dib(&png) else {
                    return;
                };
                build_image_entry(&store, &device, dib, now)
            }
            CaptureArm::Text => forms
                .text
                .clone()
                .and_then(|t| build_text_entry(&device, &t, now)),
            CaptureArm::None => None,
        };
        let Some(entry) = entry else {
            return; // 超帽/剔空/解不开:无可捕获(clipx11 臂内落空同口径)
        };
        if ctx.echo.contains(&entry.id) {
            tracing::debug!(id = %entry.id, "捕获命中自写回声表,吞(不翻时刻)");
            return;
        }
        capture::capture_commit(&ctx.state, &ctx.rt, entry);
    }

    // -- 写回面(命令臂) --

    /// 命令缝分派(ClipCmd 六臂的 mac 消费面;与 clipx11/clipwayland 同契约同
    /// 语义;T7 cmd 注)。
    fn dispatch_cmd(ctx: &mut Ctx, cmd: ClipCmd) {
        match cmd {
            ClipCmd::Listen { on } => {
                if ctx.capture_enabled != on {
                    ctx.capture_enabled = on;
                    tracing::info!(on, "mac 剪贴板自动捕获开关沿");
                }
            }
            ClipCmd::SetText(text) => {
                let echo_id = crate::clipboard::text_entry_id(&text);
                if write_text_board(&text) {
                    record_own_write(ctx);
                    ctx.echo.remember(echo_id);
                    tracing::debug!("剪切板确认:文字已写 macOS 剪贴板(NSPasteboard)");
                } else {
                    tracing::warn!("文字写回失败(setString;不覆写现行板)");
                }
            }
            ClipCmd::SetImage(dib) => match cp::dib_to_png(&dib) {
                Some(png) => {
                    let echo_id = crate::clipboard::image_entry_id(&dib);
                    if write_png_board(&png) {
                        record_own_write(ctx);
                        ctx.echo.remember(echo_id);
                        tracing::info!(n = dib.len(), "位图条目已写回 macOS 剪贴板(public.png)");
                    } else {
                        tracing::warn!("位图写回失败(setData)");
                    }
                }
                None => {
                    tracing::warn!(n = dib.len(), "位图 PNG 归一失败,写回跳过(不覆写现行板)")
                }
            },
            ClipCmd::SetDeferredFiles { entry_id } => write_files_entry(ctx, &entry_id),
            ClipCmd::ArmShellDirect { device, files } => write_local_files(ctx, &device, &files),
            ClipCmd::PasteBack {
                expected_id,
                files,
            } => write_paste_back(ctx, &expected_id, &files),
            ClipCmd::ReadBoardFiles(reply) => {
                // T11 system_files 单次读(主线程 AppKit 亲和域;api 臂
                // 2s 有界应答,迟到/弃置 = 对方已按空表收口,send 失败
                // 无害)。Finder 复制的文件臂只在此读,不动文字/位图臂。
                let paths = read_board_files();
                tracing::debug!(n = paths.len(), "system_files 单次读板(泵拍)");
                let _ = reply.0.send(paths);
            }
        }
    }

    /// 自家写板后的 changeCount 留底(PasteBack 翻动守卫原料)。
    fn record_own_write(ctx: &mut Ctx) {
        ctx.own_write_cc = Some(change_count());
    }

    /// 文字写板(clearContents 先行——T0 尖刺实证不 clear 静默不写)。
    fn write_text_board(text: &str) -> bool {
        let pb = NSPasteboard::generalPasteboard();
        // clearContents = NSInteger(BOOL 原始面);setString = bool
        let cleared = pb.clearContents() != 0;
        let ok = pb.setString_forType(&NSString::from_str(text), unsafe {
            NSPasteboardTypeString
        });
        cleared && ok
    }

    /// 位图写板(PNG 归一字节;public.png)。
    fn write_png_board(png: &[u8]) -> bool {
        let pb = NSPasteboard::generalPasteboard();
        let data = NSData::with_bytes(png);
        let cleared = pb.clearContents() != 0;
        let ok = pb.setData_forType(Some(data.as_ref()), unsafe { NSPasteboardTypePNG });
        cleared && ok
    }

    /// 文件写板(真 file URL 数组;writeObjects 的 NSURL 数组 = Finder
    /// 原生粘贴面)。NSURL 的 NSPasteboardWriting 一致性由 AppKit 头声明
    /// (objc2-app-kit 绑定生成 `unsafe impl NSPasteboardWriting for
    /// NSURL`),typed 面直写。
    fn write_files_board(paths: &[PathBuf]) -> bool {
        let pb = NSPasteboard::generalPasteboard();
        let urls: Vec<Retained<NSURL>> = paths
            .iter()
            .map(|p| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy())))
            .collect();
        let writing: Vec<&ProtocolObject<dyn NSPasteboardWriting>> = urls
            .iter()
            .map(|u| ProtocolObject::from_ref(&**u))
            .collect();
        let arr = NSArray::from_slice(&writing);
        let cleared = pb.clearContents() != 0;
        let ok = pb.writeObjects(&arr);
        cleared && ok
    }

    /// 文件条目写回(SetDeferredFiles;spec 写入语义的 mac 双源):本机
    /// 源 = 真实本地路径即刻 file URL 数组(存在性过滤,全缺席 = 不接管
    /// 现行板);远端源 = **T0 退路下载链**(start_remote_fetch)。
    fn write_files_entry(ctx: &mut Ctx, entry_id: &str) {
        let Some(entry) = ctx.state.clipboard().get(entry_id) else {
            tracing::warn!(id = %entry_id, "文件条目已不在,写回跳过");
            return;
        };
        let self_dev = ctx.state.self_device_id().unwrap_or_default();
        if is_local_origin(&entry.origin_device, &self_dev) {
            let paths: Vec<PathBuf> = entry
                .files
                .iter()
                .filter(|f| {
                    std::fs::metadata(&f.path)
                        .map(|m| m.is_file())
                        .unwrap_or(false)
                })
                .map(|f| PathBuf::from(&f.path))
                .collect();
            if paths.is_empty() {
                tracing::warn!(id = %entry_id, "本机文件全部缺席,写回跳过(不覆写现行剪切板)");
                return;
            }
            if write_files_board(&paths) {
                record_own_write(ctx);
                ctx.echo.remember(entry.id.clone());
                tracing::info!(id = %entry_id, "文件条目已写回 macOS 剪贴板(file URL 数组)");
            } else {
                tracing::warn!(id = %entry_id, "文件条目写回失败(writeObjects)");
            }
        } else {
            start_remote_fetch(ctx, entry);
        }
    }

    /// 远端文件拉取发起(**T0 退路**:下载落收件箱后真文件 URL 入板)。
    /// toast 卡面「正在拉取 N 个文件…」→ 既有 download 作业流(daemon
    /// 运行时上:start_download + 终态 wait)→ 完成回调经内部通道投回泵
    /// 拍([`finish_fetch`])。单飞守卫:上一批在场 = 新复制忽略 + toast。
    fn start_remote_fetch(ctx: &mut Ctx, entry: crate::clipboard::ClipEntry) {
        if ctx.fetch_inflight.is_some() {
            tracing::warn!(id = %entry.id, "已有远端拉取在场,本次复制忽略(完成后再试)");
            toast("超级剪切板", "正在拉取上一批文件,请稍后再复制");
            return;
        }
        let dir = clip_download_dir(&ctx.state.recv_dir());
        // 落箱目录先行建齐(best-effort;真实不可写由作业面错误呈现)
        if let Err(err) = std::fs::create_dir_all(&dir) {
            tracing::warn!(error = %err, dir = %dir.display(), "落箱目录创建失败(作业面将呈现)");
        }
        let n = entry.files.len();
        toast("超级剪切板", &format!("正在拉取 {n} 个文件…"));
        let state = ctx.state.clone();
        let rt = ctx.rt.clone();
        let tx = ctx.fetch_tx.clone();
        let entry_id = entry.id.clone();
        let device = entry.origin_device.clone();
        let source_paths: Vec<String> = entry.files.iter().map(|f| f.path.clone()).collect();
        let sp = source_paths.clone();
        let dir_str = dir.to_string_lossy().into_owned();
        let start_cc = change_count();
        ctx.fetch_inflight = Some(entry_id.clone());
        // Handle::spawn(运行时收尾瞬窗 panic 面,capture::notify_changed
        // 同款 catch 收口;失败面 inflight 释放,层不卡死)。任务体**双
        // 层兜底**(评审 Important#2):内层 tokio::spawn 的 JoinHandle
        // 把任务体 panic(jobs 面锁 unwrap 等)折成 JoinError;外层
        // timeout 死线兜「作业永不达终态」——两路皆折成 FetchDone(Err)
        // 投回泵拍,单飞槽必释放(「楔死至重启」形态根除)。
        let scheduled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            rt.spawn(async move {
                let inner = tokio::spawn(async move {
                    let policy = mtdss_core::transport::intake::TransferPolicy::default();
                    match state.jobs().start_download(
                        &state, &device, sp, &dir_str, policy, false, &[],
                    ) {
                        Ok(job_id) => match state.jobs().wait(&job_id).await {
                            Ok(snap) if snap.state == "done" => Ok(()),
                            Ok(snap) => Err(snap
                                .error
                                .clone()
                                .unwrap_or_else(|| format!("作业终态:{}", snap.state))),
                            Err(e) => Err(e),
                        },
                        Err(m) => Err(m),
                    }
                });
                let result = match tokio::time::timeout(FETCH_DEADLINE, inner).await {
                    Ok(Ok(result)) => result,
                    Ok(Err(join_err)) => Err(format!("拉取任务异常中止:{join_err}")),
                    Err(_) => Err("拉取超时(兜底死线),请从收件箱核对".to_string()),
                };
                let _ = tx.send(FetchDone {
                    entry_id,
                    dir,
                    source_paths,
                    start_cc,
                    result,
                });
            })
        }));
        if scheduled.is_err() {
            ctx.fetch_inflight = None;
            tracing::warn!("拉取任务排程失败(运行时已收口)");
            toast("超级剪切板", "拉取失败:引擎忙,请稍后再复制");
        }
    }

    /// 下载落箱完成回调(泵拍消费):失败 = toast 明示、板不动;成功 =
    /// 翻动守卫(拉取期间用户复制了别的内容 → 整笔跳过,文件已在收件
    /// 箱可查)→ 落箱收集 → 真文件 URL 入板。**回声不记内容键**(下载
    /// 产物是本机新文件,条目 id 与源条目必然不同)——回读面由落箱目录
    /// 路径域过滤兜住(`filter_clip_echo`)。
    fn finish_fetch(ctx: &mut Ctx, done: FetchDone) {
        ctx.fetch_inflight = None;
        match done.result {
            Err(err) => {
                tracing::warn!(id = %done.entry_id, error = %err, "远端文件拉取失败,板不动");
                toast("超级剪切板", &format!("拉取失败:{err}"));
            }
            Ok(()) => {
                if change_count() != done.start_cc {
                    tracing::info!(
                        id = %done.entry_id,
                        "拉取完成但剪切板已被翻动,不覆写现行内容(文件已在收件箱)"
                    );
                    toast("超级剪切板", "文件已拉取到收件箱(剪切板已被翻动,未写入)");
                    return;
                }
                let Some(paths) = collect_landed(&done.dir, &done.source_paths) else {
                    tracing::warn!(id = %done.entry_id, "拉取完成但落箱文件不可见,板不动");
                    toast("超级剪切板", "拉取完成,但文件未落盘,请从收件箱查看");
                    return;
                };
                if write_files_board(&paths) {
                    record_own_write(ctx);
                    tracing::info!(
                        id = %done.entry_id,
                        n = paths.len(),
                        "远端条目已下载落箱并写回 macOS 剪贴板(T0 退路)"
                    );
                } else {
                    tracing::warn!(id = %done.entry_id, "落箱文件写板失败");
                    toast("超级剪切板", "拉取完成,但写入剪切板失败");
                }
            }
        }
    }

    /// 直接壳写回(ArmShellDirect;clipx11/clipwayland 同语义):本机源
    /// = 存在性过滤写真 file URL(回声键 = 现读元数据铸的条目 id);远端
    /// 源 = macOS 无传输窗流程(R3 是 Windows 形态)且 direct 壳不经
    /// store,拒绝 + toast。
    fn write_local_files(
        ctx: &mut Ctx,
        device: &str,
        files: &[crate::clipboard::cmd::ClipShellFile],
    ) {
        let self_dev = ctx.state.self_device_id().unwrap_or_default();
        if device != self_dev {
            tracing::warn!(device, "远端直接壳 macOS 无传输窗流程,写回拒绝");
            toast("超级剪切板", "远端文件请在剪切板页「复制」后再粘贴");
            return;
        }
        let mut paths = Vec::with_capacity(files.len());
        let mut metas: Vec<crate::clipboard::ClipFile> = Vec::with_capacity(files.len());
        for f in files {
            let p = PathBuf::from(&f.path);
            let Ok(meta) = std::fs::metadata(&p) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            paths.push(p.clone());
            metas.push(crate::clipboard::ClipFile {
                path: f.path.clone(),
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| f.name.clone()),
                size: meta.len(),
                mtime: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .and_then(|d| i64::try_from(d.as_millis()).ok())
                    .unwrap_or(0),
            });
        }
        if paths.is_empty() {
            tracing::warn!(device, "本机直接壳路径全部缺席,写回跳过");
            return;
        }
        let echo_id = crate::clipboard::files_entry_id(device, &metas);
        if write_files_board(&paths) {
            record_own_write(ctx);
            ctx.echo.remember(echo_id);
            tracing::info!(n = metas.len(), "本机直接壳已写真 file URL(Synshu 复制,零条目)");
        }
    }

    /// 粘贴回写(PasteBack;mac UI 无传输窗流程,防御臂):最近自家写板
    /// 后 changeCount 未动(板未翻动)才写——回写意图绑定在场内容,被
    /// 翻动 = 用户现行内容优先整笔跳过(Windows 恰配 pending 壳守卫的
    /// changeCount 对等面)。
    fn write_paste_back(
        ctx: &mut Ctx,
        expected_id: &str,
        files: &[crate::clipboard::cmd::ClipShellFile],
    ) {
        let still_ours = ctx
            .own_write_cc
            .map(|cc| change_count() == cc)
            .unwrap_or(false);
        if !still_ours {
            tracing::info!(id = %expected_id, "粘贴回写跳过:剪切板已翻动(非最近自家写),不覆写现行内容");
            return;
        }
        let self_dev = ctx.state.self_device_id().unwrap_or_default();
        write_local_files(ctx, &self_dev, files);
    }

    // -- toast(mac-notification-sys;T0 M4 形态) --

    /// toast 卡面(一发即忘;**后台线程 + asynchronous(true)**——T0 M4
    /// 两坑:getBundleIdentifier ObjC 侧 dispatch_sync 主队列、默认等送
    /// 达回调,主线程 runloop 回调内直调皆自死锁)。
    fn toast(title: &str, body: &str) {
        let title = title.to_string();
        let body = body.to_string();
        let spawned = std::thread::Builder::new()
            .name("mtdss-mac-toast".into())
            .spawn(move || {
                let bid = NSBundle::mainBundle()
                    .bundleIdentifier()
                    .map(|s| s.to_string());
                let bid = match bid {
                    Some(b) => b,
                    None => {
                        // 裸进程(dev 形态):按名探测,兜底借默认身份
                        mac_notification_sys::get_bundle_identifier_or_default("Synshu")
                    }
                };
                if let Err(e) = mac_notification_sys::set_application(&bid) {
                    tracing::debug!(error = ?e, "toast set_application 失败(借默认身份继续)");
                }
                if let Err(e) = mac_notification_sys::Notification::new()
                    .title(&title)
                    .message(&body)
                    .asynchronous(true)
                    .send()
                {
                    tracing::warn!(error = ?e, "mac 系统通知发送失败");
                }
            });
        if spawned.is_err() {
            tracing::warn!("toast 线程启动失败,本条通知丢弃");
        }
    }
}

// macOS 面再导出(lib.rs 装配门 / tray.rs 泵环消费)。
#[cfg(target_os = "macos")]
pub(crate) use macos::{pump_tick, start};
