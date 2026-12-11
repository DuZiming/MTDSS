//! 渲染决策与本机装配核心(V4-2 T10;R3 粘贴传输窗口重裁定后收窄)。
//!
//! R3 后模块三面,**全部与消息窗无关**(控制器钉死的可测形态:决策 +
//! 本机装配不依赖 clipwin——泵臂与 e2e 同体驱动):
//! - [`render_plan`]:决策纯函数(条目 → 渲染计划),origin_device 指向
//!   不可变(spec §1#10);**远端臂 = 窗口流程**(R3:真件下载归粘贴传输
//!   窗口的 `clipboard.transfer_start` RPC,渲染面零下载零落盘);
//! - [`execute_local_render`]:计划执行(同步):Local 臂存在性过滤;Fail
//!   臂携文案;RemoteWindow 臂拒绝(远端渲染不产路径表——决策面的「窗口
//!   接管」语义在执行面显形,e2e 据此钉「渲染零下载」);
//! - [`build_hdrop_bytes`]:CF_HDROP 字节装配纯函数(DROPFILES 头 + 双 NUL
//!   终结宽路径表;与 clipwin 的 [`parse_hdrop_wide`] 纯缝互为往返,
//!   roundtrip 测试钉死字节面)。
//!
//! ## R3 退役面(缓存拉取路径)
//!
//! 原「远端 → 拉到 `{home}/clip-cache/` 再 HDROP + 看门狗 10 分钟 +
//! `cache_hit` 幂等快路径」整链退役:粘贴语义改为**唤起传输窗口**(窗口
//! 驱动 `clipboard.transfer_start` 直落目标目录,冲突策略 skip/overwrite
//! 在窗口面收口),渲染面**永不触盘**(远端恒回空 HDROP)。`clip-cache`
//! 只作遗留清理(store 退役/墓碑删除照常清扫旧存量),新路径零写入。
//! 看门狗与缓存快路径常量随臂删除——渲染秒答(本机即时 / 远端有界 ≤5s
//! 唤起等待),不再有 10 分钟级的渲染阻塞。

use std::path::PathBuf;

use crate::clipboard::ClipEntry;

/// 渲染计划(决策纯函数产物;执行面按臂分派)。
#[derive(Debug)]
pub(crate) enum RenderPlan {
    /// 本机源(origin_device == 本机):条目文件路径原表。存在性**不在决策
    /// 面复核**(决策纯函数不碰盘);执行臂过滤后装配,全缺即失败。
    Local {
        paths: Vec<PathBuf>,
    },
    /// 远端源:R3 粘贴传输窗口流程——泵臂据臂唤起 ui
    /// (`--clipboard-transfer`,目标目录三层探测),真件下载由窗口经
    /// `clipboard.transfer_start` 直落目标目录;渲染面只回空 HDROP。
    /// device 仅留痕(= origin_device,路径坐标系设备,spec §1#10)。
    RemoteWindow {
        /// 仅留痕(= origin_device,spec §1#10);读面在 Windows 泵臂——
        /// 非 Windows 无消费者,CI clippy 1.100 -D 实红,沿 build_hdrop_bytes
        /// cfg_attr 门先例。
        #[cfg_attr(not(windows), allow(dead_code))]
        device: String,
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
/// - 其余(远端)→ RemoteWindow:device = origin_device(路径坐标系,
///   不可变)——真件下载归粘贴传输窗口(R3 §4 重裁定),渲染面零拉取。
pub(crate) fn render_plan(entry: &ClipEntry, self_device: &str) -> RenderPlan {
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
    RenderPlan::RemoteWindow {
        device: entry.origin_device.clone(),
    }
}

/// 计划执行(**同步**;clipwin 泵臂直调、e2e 经 lib.rs doc(hidden) 直驱
/// 缝驱动,同体):
/// - Fail:reason 原样上抛;
/// - Local:存在性过滤(交出的表全指向在场文件,不产「Explorer 点开报
///   缺失」的表项;部分缺照交在场子集,残缺可见性归 store 的文件表本身;
///   全缺即失败文案转 toast);
/// - RemoteWindow:恒 Err 搢「窗口接管」文案——远端渲染不产路径表(R3:
///   真件下载归粘贴传输窗口的 `clipboard.transfer_start` 直落目标目录,
///   本函数是「渲染面零下载零落盘」的行为证明面,e2e 据此断言)。
pub(crate) fn execute_local_render(plan: &RenderPlan) -> Result<Vec<PathBuf>, String> {
    match plan {
        RenderPlan::Fail { reason } => Err(reason.clone()),
        RenderPlan::Local { paths } => {
            let present: Vec<PathBuf> =
                paths.iter().filter(|p| p.is_file()).cloned().collect();
            if present.is_empty() {
                Err("本机文件已不在".into())
            } else {
                Ok(present)
            }
        }
        RenderPlan::RemoteWindow { .. } => {
            Err("远端条目由粘贴传输窗口接管(渲染面零下载)".into())
        }
    }
}

/// CF_HDROP 字节装配(DROPFILES 头 + DOUBLE_NULL_TERMINATED 宽路径表;与
/// clipwin 的 `parse_hdrop_wide` 互为往返)。DROPFILES 布局手工铺**便携
/// 面**(windows-sys 仅 Windows 依赖图内,本模块全平台编译):
/// `{pFiles: u32, pt: {x,y}: i32×2, fNC: u32, fWide: u32}` 恒 20 字节,
/// 宽表自 20 起(u16 偶对齐成立)。路径按 UTF-16 逐段 NUL 分隔,表尾双
/// NUL 终结(末段自带的 NUL + 补一粒空段)。**空表输入 = 仅头 + 终结**
/// (合法空 HDROP——失败臂「渲染空表」的载体:对端粘贴得零文件而非坏
/// 句柄;R3 远端臂的恒定产物)。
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::ClipFile;
    use std::path::Path;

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

    /// ①本机条目(origin==self → Local 全路径;路径顺序保持条目序,存在
    /// 性不在决策面)。
    #[test]
    fn plan_local_for_self_origin() {
        let e = file_entry("dev-a", &["C:\\a\\x.txt", "C:\\a\\y.png"]);
        match render_plan(&e, "dev-a") {
            RenderPlan::Local { paths } => {
                assert_eq!(
                    paths,
                    vec![PathBuf::from("C:\\a\\x.txt"), PathBuf::from("C:\\a\\y.png")]
                );
            }
            other => panic!("本机条目必须 Local,得 {other:?}"),
        }
    }

    /// ②远端条目(→ RemoteWindow 且 device = origin_device 坐标系不可变;
    /// R3:无 dest/无缓存——决策面不再携带落盘目录)。
    #[test]
    fn plan_remote_window_for_remote_origin() {
        let e = file_entry("dev-b", &["/src/报告.txt"]);
        match render_plan(&e, "dev-a") {
            RenderPlan::RemoteWindow { device } => {
                assert_eq!(device, "dev-b", "device = origin_device");
            }
            other => panic!("远端条目必须 RemoteWindow,得 {other:?}"),
        }
    }

    /// ③文字条目 / 空文件表 → Fail 携文案(决策面第三臂)。
    #[test]
    fn plan_fail_for_text_or_empty_files() {
        let mut text = file_entry("dev-a", &[]);
        text.is_files = false;
        match render_plan(&text, "dev-a") {
            RenderPlan::Fail { reason } => assert!(!reason.is_empty(), "文案在场: {reason}"),
            other => panic!("文字条目必须 Fail,得 {other:?}"),
        }
        let empty = file_entry("dev-a", &[]);
        match render_plan(&empty, "dev-a") {
            RenderPlan::Fail { .. } => {}
            other => panic!("空文件表必须 Fail,得 {other:?}"),
        }
    }

    /// ④本机执行臂:存在性过滤(在场子集照交 / 全缺即失败)。
    #[test]
    fn execute_local_filters_missing() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        std::fs::write(&a, b"aa").unwrap();
        let ghost = dir.path().join("缺席.txt");
        let plan = RenderPlan::Local {
            paths: vec![a.clone(), ghost],
        };
        let got = execute_local_render(&plan).expect("部分在场必成功");
        assert_eq!(got, vec![a], "缺席项被过滤,在场项按序保留");
        let all_gone = RenderPlan::Local {
            paths: vec![PathBuf::from("/nope/x.txt")],
        };
        assert!(
            execute_local_render(&all_gone).is_err(),
            "全缺即失败"
        );
    }

    /// ⑤远端执行臂恒拒绝(渲染面零下载的行为证明;e2e 同断言经 doc(hidden)
    /// 缝)。
    #[test]
    fn execute_remote_window_refuses() {
        let plan = RenderPlan::RemoteWindow {
            device: "dev-b".into(),
        };
        let err = execute_local_render(&plan).expect_err("远端必须拒绝");
        assert!(err.contains("窗口"), "拒绝文案点名窗口接管: {err}");
    }

    /// ⑥HDROP 布局钉面:头恒 20 字节、pFiles=20、fWide=1、表尾双 NUL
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

    /// ⑦字节往返(brief 钉死:build_hdrop_bytes ↔ clipwin 纯缝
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
