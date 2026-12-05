//! 延迟渲染决策与拉取执行核心(V4-2 T10)。
//!
//! 模块三面,**全部与消息窗无关**(控制器钉死的可测形态:决策 + 执行不
//! 依赖 clipwin——泵臂与 e2e 同体驱动):
//! - [`render_plan`]:决策纯函数(条目 → 渲染计划;Review Focus 1 的决策
//!   面),origin_device 指向不可变(spec §1#10:拉取目标 = 路径坐标系
//!   设备,无 peer-cache 回退);
//! - [`build_hdrop_bytes`]:CF_HDROP 字节装配纯函数(DROPFILES 头 + 双 NUL
//!   终结宽路径表;与 clipwin 的 [`parse_hdrop_wide`] 纯缝互为往返,
//!   roundtrip 测试钉死字节面);
//! - [`execute_pull`]:计划执行(async):Local 臂存在性过滤 / Pull 臂缓存
//!   快路径 + start_download + 看门狗 wait;失败臂原样上抛 reason 文案。
//!
//! ## 线程桥接(clipwin 泵臂的绑定形态,控制器 pinned)
//!
//! WM_RENDERFORMAT 在**泵线程**同步处理(剪贴板线程亲和:SetClipboardData
//! 必须在属主窗线程应答)。泵线程是纯 std 线程,异步拉取经 PumpCtx 持有的
//! daemon 运行时句柄 `block_on` 驱动 [`execute_pull`](多线程运行时句柄可
//! 从任意外部线程 block_on,T9 通知桥同句柄);看门狗 [`RENDER_WATCHDOG`]
//! 在 [`execute_pull`] 的 Pull 臂内收口(`timeout` 包住 jobs wait),泵臂
//! 最坏 10 分钟解锁——失败/超时臂渲染空 HDROP + `notify_one` toast,永不
//! 让粘贴端悬挂。
//!
//! ## 幂等重贴(缓存快路径)
//!
//! WM_RENDERFORMAT 可对同一次壳声明多次到达(Explorer 每格式查询一次),
//! 重渲染不得重复下载:Pull 臂先查 [`cache_hit`](dest_dir 下**全部**条目
//! 文件名在场才命中——全量判定防半拉误判:上次下载半途而废只落了部分文
//! 件,逐个判定会假命中,漏一即不命中照走重拉)。命中即以缓存路径直接
//! 装配 HDROP,零网络。
//!
//! ## 字面量同步纪律
//!
//! [`CLIP_CACHE_DIRNAME`] 与 clipboard::store 的私有 `CLIP_CACHE_DIR` 是
//! 同一目录的两处拼写(本任务文件清单钉死不改 store.rs):改一处必须同步
//! 另一处,两处注释互指。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use mtdss_core::transport::intake::TransferPolicy;

use crate::clipboard::ClipEntry;
use crate::state::DaemonState;

/// clip-cache 根目录名(条目子目录 = `{home}/clip-cache/<entry_id>/`;
/// 与 clipboard::store 私有 `CLIP_CACHE_DIR` 同一目录,字面量同步纪律见
/// 模块注)。
pub(crate) const CLIP_CACHE_DIRNAME: &str = "clip-cache";

/// 渲染看门狗(brief 钉死 10 分钟):Pull 臂 jobs wait 的超时上界——超时
/// 即尽力取消作业(不留僵尸下载)并携文案失败,泵臂渲染空表 + toast。
pub(crate) const RENDER_WATCHDOG: Duration = Duration::from_secs(10 * 60);

/// 渲染计划(决策纯函数产物;执行面按臂分派)。
#[derive(Debug)]
pub(crate) enum RenderPlan {
    /// 本机源(origin_device == 本机):条目文件路径原表。存在性**不在决策
    /// 面复核**(决策纯函数不碰盘);执行臂过滤后装配,全缺即失败(brief
    /// 两案取「filter + Fail」,裁定注见 [`execute_pull`] Local 臂)。
    Local {
        paths: Vec<PathBuf>,
    },
    /// 远端源:向 origin_device 经既有下载引擎拉到本机缓存目录
    /// (任务卡可见进度,spec §4「拉取=download 作业」)。
    Pull {
        device: String,
        paths: Vec<PathBuf>,
        dest_dir: PathBuf,
    },
    /// 渲染失败(文字条目/文件表空);reason 随执行臂上抛(空表 + toast
    /// 的文案来源)。
    Fail {
        reason: String,
    },
}

/// 渲染决策(纯函数,不碰盘不碰网):
/// - 文字条目 / 文件表空 → Fail(无可渲染物);
/// - origin_device == self_device → Local(全部文件路径;执行臂做存在性
///   过滤,plan 面不复制过滤职责);
/// - 其余(远端)→ Pull:device = origin_device(路径坐标系,不可变),
///   dest = cache_root/<entry.id>(cache_root = `{home}/clip-cache`,由
///   调用方拼根,本函数只落条目子目录)。
pub(crate) fn render_plan(entry: &ClipEntry, self_device: &str, cache_root: &Path) -> RenderPlan {
    // 决策面不碰盘:文字条目/空文件表在数据面即可判 Fail(理由文案随
    // 执行臂上抛,泵臂转 toast)。
    if !entry.is_files || entry.files.is_empty() {
        return RenderPlan::Fail {
            reason: "条目无可渲染文件".into(),
        };
    }
    let paths: Vec<PathBuf> = entry.files.iter().map(|f| PathBuf::from(&f.path)).collect();
    if entry.origin_device == self_device {
        return RenderPlan::Local { paths };
    }
    RenderPlan::Pull {
        device: entry.origin_device.clone(),
        paths,
        dest_dir: cache_root.join(&entry.id),
    }
}

/// 缓存快路径判定(幂等重贴,模块注):`dest_dir` 下**全部**名字都在场
/// 且为普通文件才命中,返回按入参序拼好的落盘路径表;任一缺席/是目录/
/// stat 失败即 None(照走重拉)。空名表恒 None(无可判定物)。
pub(crate) fn cache_hit(dest_dir: &Path, names: &[String]) -> Option<Vec<PathBuf>> {
    if names.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let p = dest_dir.join(name);
        match std::fs::metadata(&p) {
            Ok(m) if m.is_file() => out.push(p),
            _ => return None, // 缺席/目录/stat 失败:任一即不命中(全量判定)
        }
    }
    Some(out)
}

/// CF_HDROP 字节装配(DROPFILES 头 + DOUBLE_NULL_TERMINATED 宽路径表;与
/// clipwin 的 `parse_hdrop_wide` 互为往返)。DROPFILES 布局手工铺**便携
/// 面**(windows-sys 仅 Windows 依赖图内,本模块全平台编译):
/// `{pFiles: u32, pt: {x,y}: i32×2, fNC: u32, fWide: u32}` 恒 20 字节,
/// 宽表自 20 起(u16 偶对齐成立)。路径按 UTF-16 逐段 NUL 分隔,表尾双
/// NUL 终结(末段自带的 NUL + 补一粒空段)。**空表输入 = 仅头 + 终结**
/// (合法空 HDROP——失败臂「渲染空表」的载体:对端粘贴得零文件而非坏
/// 句柄)。
/// 唯一生产消费面=clipwin 延迟渲染(Windows);往返测试同门——非 Windows
/// lib 面 dead,cfg_attr 门沿先例(移动端波实装消费时摘除)。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn build_hdrop_bytes(paths: &[PathBuf]) -> Vec<u8> {
    // DROPFILES 头布局(DWORD×5 = 20 字节;windows-sys 的 DROPFILES 仅
    // Windows 依赖图内,手工铺保全平台编译——windows 门内测试另与真实
    // size_of 对拍,漂移即显形):
    // pFiles=20 | pt.x=0 | pt.y=0 | fNC=0 | fWide=1,随后宽表。
    const HEADER_BYTES: usize = 20;
    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(p.as_os_str().to_string_lossy().encode_utf16());
        wide.push(0); // 段 NUL
    }
    if paths.is_empty() {
        wide.push(0); // 空表补足规范形:空串段 + 终结 = 双 NUL(非空表末段
                      // 自带 NUL,下方终结一粒即成双)
    }
    wide.push(0); // 表终结(双 NUL 的末粒:空段即终结,与 parse_hdrop_wide 同口径)
    let mut out = Vec::with_capacity(HEADER_BYTES + wide.len() * 2);
    out.extend_from_slice(&(HEADER_BYTES as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.x
    out.extend_from_slice(&0i32.to_le_bytes()); // pt.y
    out.extend_from_slice(&0u32.to_le_bytes()); // fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide = 宽字符表
    for unit in &wide {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// 计划执行(决策 → 落盘路径表的整链;clipwin 泵臂经 block_on 驱动、
/// e2e 经 lib.rs doc(hidden) 直驱面驱动,同体):
/// - Fail:reason 原样上抛;
/// - Local:存在性过滤(brief 两案裁定:filter + 全缺 Fail——交出的
///   HDROP 全部指向在场文件,不产「Explorer 点开报缺失」的表项;部分缺
///   照交在场子集,残缺可见性归 store 的文件表本身);
/// - Pull:缓存快路径(cache_hit)→ 未命中 `start_download`(默认策略
///   空表 = 引擎按收件记录去重/续传,cut=false = 粘贴语义是复制,spec
///   §4)→ 看门狗 [`RENDER_WATCHDOG`] 包 `jobs().wait` → done 落定后以
///   dest_dir 下条目文件名装配路径表(全量在场复核,缺一即失败——下载
///   引擎报 done 但文件缺席属异常,不产半表);非终态 done(failed/
///   cancelled)携 job error 上抛;超时尽力 cancel 作业后
///   携「拉取超时」文案上抛。
pub(crate) async fn execute_pull(
    state: &Arc<DaemonState>,
    plan: &RenderPlan,
) -> Result<Vec<PathBuf>, String> {
    match plan {
        RenderPlan::Fail { reason } => Err(reason.clone()),
        RenderPlan::Local { paths } => {
            // 存在性过滤(brief 两案裁定 filter+Fail,模块注):交出的表全
            // 指向在场文件;部分缺照交在场子集,全缺即失败文案转 toast。
            let present: Vec<PathBuf> =
                paths.iter().filter(|p| p.is_file()).cloned().collect();
            if present.is_empty() {
                Err("本机文件已不在".into())
            } else {
                Ok(present)
            }
        }
        RenderPlan::Pull {
            device,
            paths,
            dest_dir,
        } => {
            // 幂等快路径(模块注):全部条目文件名在场即免重拉(重复粘贴
            // 同壳再渲染零网络)。
            let names: Vec<String> = paths
                .iter()
                .map(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .collect();
            if let Some(hit) = cache_hit(dest_dir, &names) {
                tracing::debug!(dest = %dest_dir.display(), "延迟渲染:缓存快路径命中,免重拉");
                return Ok(hit);
            }
            // 下载编排(既有引擎,任务卡可见进度):默认策略空表 = 引擎按
            // 收件记录去重/续传(半拉重试不重传已完成段);cut=false =
            // 粘贴语义是复制(spec §4)。
            let policy = TransferPolicy {
                skip: Vec::new(),
                overwrite: Vec::new(),
            };
            let dir = dest_dir.to_string_lossy().into_owned();
            let remote_paths: Vec<String> = paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let job = state
                .jobs()
                .start_download(state, device, remote_paths, &dir, policy, false, &[])?;
            tracing::info!(device, job = %job, dest = %dir, "延迟渲染拉取开始(下载作业已建)");
            // 看门狗(模块注):wait 超时即尽力取消作业(不留僵尸下载与
            // 后续快路径竞写)并携文案失败;终态非 done(failed/cancelled)
            // 携 job error 上抛(interrupted 只是重启 load 的恢复标记,
            // jobs.rs is_terminal_state 恒 done|failed|cancelled,活进程
            // wait 不可达,注释不得虚指)。
            let waited = tokio::time::timeout(RENDER_WATCHDOG, state.jobs().wait(&job)).await;
            match waited {
                Err(_) => {
                    let cancelled = state.jobs().cancel(&job);
                    tracing::warn!(job = %job, cancelled, "延迟渲染拉取超看门狗,作业已尽力取消");
                    Err("粘贴拉取超时(10 分钟)".into())
                }
                Ok(Err(missing)) => Err(missing),
                Ok(Ok(snap)) if snap.state == "done" => {
                    cache_hit(dest_dir, &names).ok_or_else(|| {
                        format!("下载作业报完成但缓存文件缺席: {}", dest_dir.display())
                    })
                }
                Ok(Ok(snap)) => Err(snap.error.unwrap_or_else(|| format!("拉取失败({})", snap.state))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::ClipFile;

    /// 造文件条目(纯内存;path 直填,决策面无存在性语义)。
    fn file_entry(origin: &str, paths: &[&str]) -> ClipEntry {
        let files: Vec<ClipFile> = paths
            .iter()
            .map(|p| ClipFile {
                path: p.to_string(),
                name: Path::new(p)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                size: 3,
                mtime: 1,
            })
            .collect();
        ClipEntry {
            id: crate::clipboard::files_entry_id(origin, &files),
            is_files: true,
            files,
            origin_device: origin.into(),
            last_device: origin.into(),
            ..Default::default()
        }
    }

    /// ①本机条目(brief Step 1:origin==self → Local 全路径;路径顺序
    /// 保持条目序,存在性不在决策面)。
    #[test]
    fn plan_local_for_self_origin() {
        let e = file_entry("dev-a", &["C:\\a\\x.txt", "C:\\a\\y.png"]);
        let plan = render_plan(&e, "dev-a", Path::new("/h/clip-cache"));
        match plan {
            RenderPlan::Local { paths } => {
                assert_eq!(
                    paths,
                    vec![PathBuf::from("C:\\a\\x.txt"), PathBuf::from("C:\\a\\y.png")]
                );
            }
            other => panic!("本机条目必须 Local,得 {other:?}"),
        }
    }

    /// ②远端条目(brief Step 1:→ Pull 且 dest = clip-cache/<entry.id>;
    /// device = origin_device 坐标系不可变)。
    #[test]
    fn plan_pull_for_remote_origin() {
        let e = file_entry("dev-b", &["/src/报告.txt"]);
        let root = Path::new("/h/clip-cache");
        let plan = render_plan(&e, "dev-a", root);
        match plan {
            RenderPlan::Pull {
                device,
                paths,
                dest_dir,
            } => {
                assert_eq!(device, "dev-b", "device = origin_device");
                assert_eq!(paths, vec![PathBuf::from("/src/报告.txt")]);
                assert_eq!(dest_dir, root.join(&e.id), "dest = cache/<id>");
            }
            other => panic!("远端条目必须 Pull,得 {other:?}"),
        }
    }

    /// ③文字条目 / 空文件表 → Fail 携文案(brief Step 1 决策面第三臂)。
    #[test]
    fn plan_fail_for_text_or_empty_files() {
        let mut text = file_entry("dev-a", &[]);
        text.is_files = false;
        match render_plan(&text, "dev-a", Path::new("/h")) {
            RenderPlan::Fail { reason } => assert!(!reason.is_empty(), "文案在场: {reason}"),
            other => panic!("文字条目必须 Fail,得 {other:?}"),
        }
        let empty = file_entry("dev-a", &[]);
        match render_plan(&empty, "dev-a", Path::new("/h")) {
            RenderPlan::Fail { .. } => {}
            other => panic!("空文件表必须 Fail,得 {other:?}"),
        }
    }

    /// ④缓存快路径全量判定:全在场 Some(按入参序);缺一/目录条目/
    /// 空名表恒 None(半拉不假命中,模块注)。
    #[test]
    fn cache_hit_all_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        std::fs::write(&a, b"aa").unwrap();
        std::fs::write(&b, b"bb").unwrap();
        // 全在场 → Some 按入参序
        let hit = cache_hit(
            dir.path(),
            &["a.txt".into(), "b.txt".into()],
        )
        .expect("全在场必命中");
        assert_eq!(hit, vec![a.clone(), b.clone()]);
        // 缺一 → None(半拉不假命中)
        assert!(cache_hit(dir.path(), &["a.txt".into(), "缺.txt".into()]).is_none());
        // 目录条目(同名目录)不算文件
        std::fs::create_dir(dir.path().join("c")).unwrap();
        assert!(cache_hit(dir.path(), &["c".into()]).is_none(), "目录不算在场");
        // 空名表恒 None
        assert!(cache_hit(dir.path(), &[]).is_none());
    }

    /// ⑤HDROP 布局钉面:头恒 20 字节、pFiles=20、fWide=1、表尾双 NUL
    /// 终结;空表 = 仅头 + 终结(合法空 HDROP)。
    #[test]
    fn hdrop_layout() {
        let bytes = build_hdrop_bytes(&[PathBuf::from("C:\\a.txt")]);
        assert_eq!(&bytes[..4], &20u32.to_le_bytes(), "pFiles = 头大小");
        assert_eq!(bytes[4..12], [0u8; 8], "pt/fNC 零");
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes(), "fWide = 1");
        // 宽表:C:\a.txt 的 UTF-16 + 段 NUL + 表终结空段
        let mut want: Vec<u8> = "C:\\a.txt"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        want.extend_from_slice(&0u16.to_le_bytes()); // 段 NUL
        want.extend_from_slice(&0u16.to_le_bytes()); // 表终结(双 NUL 末粒)
        assert_eq!(&bytes[20..], &want[..], "宽表逐字节");
        // 空表 = 仅头 + 双 NUL 终结(规范空表形:空串段 + 终结)
        let empty = build_hdrop_bytes(&[]);
        assert_eq!(empty.len(), 20 + 4, "空表 = 头 + 双 NUL 终结");
        assert_eq!(&empty[..4], &20u32.to_le_bytes());
        assert_eq!(&empty[20..], &0u16.to_le_bytes().repeat(2)[..], "双 NUL 终结");
    }

    /// ⑥字节往返(brief 钉死:build_hdrop_bytes ↔ clipwin 纯缝
    /// parse_hdrop_wide 互为逆)。clipwin 模块整体 cfg(windows)(T9 钉死
    /// 形态),本测试同门——Windows 主机跑,Linux CI 不编译。另注:该纯缝
    /// 是 pub(crate) 不出 lib,集成测试侧无消费面,往返断言只能住在本文件
    /// (crate 内缝),e2e 文件不重复此面。
    #[cfg(windows)]
    #[test]
    fn hdrop_roundtrip_against_clipwin_parser() {
        // 手铺头与真实 DROPFILES 布局对拍(便携面漂移即显形;build_
        // hdrop_bytes 的 20 字节假定的权威核对面)。
        assert_eq!(
            std::mem::size_of::<windows_sys::Win32::UI::Shell::DROPFILES>(),
            20,
            "DROPFILES 头恒 20 字节"
        );
        // 多路径(空格 + CJK)+ 单路径 + 空表三形态
        let multi = vec![
            PathBuf::from("C:\\a dir\\报告 最终.txt"),
            PathBuf::from("D:\\图.png"),
        ];
        let parsed =
            crate::clipwin::parse_hdrop_wide(bytes_as_units(&build_hdrop_bytes(&multi)));
        assert_eq!(parsed, multi, "多路径往返");
        let one = vec![PathBuf::from("/single/x.bin")];
        let parsed = crate::clipwin::parse_hdrop_wide(bytes_as_units(&build_hdrop_bytes(&one)));
        assert_eq!(parsed, one, "单路径往返");
        let parsed = crate::clipwin::parse_hdrop_wide(bytes_as_units(&build_hdrop_bytes(&[])));
        assert!(parsed.is_empty(), "空表往返 = 空表(不产路径)");
    }

    /// HDROP 字节 → 宽单元切片(绕过头 20 字节;测试缝)。
    #[cfg(windows)]
    fn bytes_as_units(bytes: &[u8]) -> &[u16] {
        let body = &bytes[20..];
        assert!(body.len().is_multiple_of(2), "宽表必偶对齐");
        unsafe { std::slice::from_raw_parts(body.as_ptr().cast::<u16>(), body.len() / 2) }
    }
}
