//! 自动同步系统剪切板引擎(V4-2 **R1 重裁定**:双开关模型)。
//!
//! 订阅三个 store 变更 fan-out 点(api `clip_notify_changed` / serve
//! `push_body` 应用面 / clipwin `notify_changed` 捕获面),按来源判边沿:
//! 历史 newest(与 currentCards 同序:last_copied_ms 最大,平局 id 小)
//! 变更且开关开且来源可写 → 沿既有命令缝 enqueue
//! [`ClipCmd::SetText`]/[`ClipCmd::SetDeferredFiles`] 写系统剪切板。
//!
//! ## 语义钉死(R1 重裁定,取代 T7「确定即写」单开关)
//!
//! - **边沿触发**:仅 newest **变更**时刻写一次——同 newest 的重复变更
//!   (重复捕获折叠/幂等重确认/同文重推)绝不重放,连续变更不逐条重申;
//! - **来源豁免**(自动写仅两个来源):
//!   - [`ClipChangeOrigin::RemotePush`](serve apply):远端推来的条目翻新
//!     newest → 写(被动收件即刻可粘的主用例);
//!   - [`ClipChangeOrigin::MakeNewest`](clipboard.make_newest RPC):置顶
//!     翻 newest → 写(「设为最新」随开关自动落系统剪切板);
//!   - [`ClipChangeOrigin::LocalCapture`](WM_CLIPBOARDUPDATE 捕获):
//!     **豁免**——内容定义上刚从系统剪切板读出,回写是纯噪声(文件臂更
//!     会把 Explorer 真 HDROP 换成延迟渲染壳);只入账 newest;
//!   - [`ClipChangeOrigin::LocalMutation`](delete / note_copy):**豁免**
//!     ——删除驱动的 newest 回退不该悄悄改写用户剪切板;note_copy 的
//!     显式记条本就自带 SetDeferredFiles 挂壳(内容已在系统剪切板);
//! - **copy 不被本引擎波及**:clipboard.copy 只写系统剪切板、零 store
//!   变更,引擎根本没有变更事件可看;引擎也只在 newest **变更**时出手
//!   ——已写内容不会被后续同 newest 变更反复重写。
//! - **防回声(R1 反冲突不变量)**:引擎的自动写走与 copy 臂**同一命令
//!   缝**、同一 SetText/SetDeferredFiles 入口(clipwin.rs 防回声节)——
//!   写成功即记自写 seq,WM_CLIPBOARDUPDATE 回声命中自写表即吞,自家
//!   写永不回捕成「新复制」。豁免来源因此闭环:即便引擎不写,捕获本身
//!   也不产生新事件;引擎写了(远端/置顶面),回声由既有守卫接住。
//!
//! ## 状态面
//!
//! `remembered newest` = 进程内单份([`AutosyncActor`],state.rs 持 Arc),
//! **不持久化**(R1 裁定 process-local):启动时从 store 播种当前 newest
//! **不写**(重启不倒写);开关关期间全 no-op(入账也不动——重开后的
//! 首个变更按边沿判一次,写或不写都只此一回,无连续重申面)。

use std::sync::{Arc, Mutex};

use crate::clipboard::cmd::write_cmd_for;
// 测试缝断言面(matches! 按变体收口)——生产装配经 write_cmd_for 返回,
// 变体名不再出现在本模块生产面。
#[cfg(test)]
use crate::clipboard::cmd::ClipCmd;
use crate::state::DaemonState;

/// store 变更来源(R1 重裁定:自动同步的写入面按来源收口;判别面 =
/// 三个 fan-out 点各标各的,引擎不猜)。
///
/// **原非 Windows 死代码门已摘**(v4p2m):门沿 `allow(dead_code)` 只开
/// 非 Windows(CI clippy 1.100 -D 实红先例,574dcb 同款)——彼时
/// `LocalCapture` 唯一构造点 = clipwin 泵(`#[cfg(windows)]`),非
/// Windows 构建该变体「从未构造」。v4p2m 起 `api::clipboard_capture_text`
/// (移动端前台捕获入库面,全平台)成为第二构造点,非 Windows 构建四
/// 变体全有构造点 → 门摘除,漏构造各平台照常显红。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClipChangeOrigin {
    /// 本机捕获(WM_CLIPBOARDUPDATE 自动捕获):内容刚从系统剪切板读出,
    /// 回写是噪声——只入账 newest。
    LocalCapture,
    /// 远端推送应用(clipboard::serve push_body):可写来源。
    RemotePush,
    /// make-newest RPC(clipboard.make_newest 置顶):可写来源。
    MakeNewest,
    /// 其余本机变更(delete 墓碑 / note_copy 显式记条):豁免(模块注)。
    LocalMutation,
}

/// 边沿决策核(纯函数,单测直驱;模块注的语义钉死全部在此收口):
/// (开关, 来源, 旧 remembered, 新 newest) → (是否写, 新 remembered)。
/// - 开关关:全 no-op(remembered 原样返回);
/// - newest == remembered(含双 None):边沿不重放 → 不写;
/// - 来源 ∈ {RemotePush, MakeNewest} 且 newest 在场 → 写 + 入账;
/// - 来源 ∈ {LocalCapture, LocalMutation} → 只入账不写;
/// - newest 无(None,空仓/全删):无可写物,任何来源都不写,入账 None。
fn autosync_decision(
    on: bool,
    origin: ClipChangeOrigin,
    remembered: &Option<String>,
    newest: Option<&str>,
) -> (bool, Option<String>) {
    if !on {
        return (false, remembered.clone());
    }
    let next = newest.map(str::to_string);
    if remembered.as_deref() == newest {
        return (false, next); // 边沿:同 newest 不重放(含空仓稳态)
    }
    let write = newest.is_some()
        && matches!(
            origin,
            ClipChangeOrigin::RemotePush | ClipChangeOrigin::MakeNewest
        );
    (write, next)
}

/// per-DaemonState 引擎单份:进程内 remembered newest(模块注:不持久化,
/// 启动播种)。
pub(crate) struct AutosyncActor {
    remembered: Mutex<Option<String>>,
}

impl AutosyncActor {
    pub(crate) fn new() -> Self {
        Self {
            remembered: Mutex::new(None),
        }
    }

    /// 启动播种(state 构造期调):store 现行 newest 入账**不写**——
    /// 重启不倒写系统剪切板,首个真变更才按边沿出手。
    pub(crate) fn seed(&self, newest: Option<String>) {
        *self.remembered.lock().unwrap() = newest;
    }

    /// 入账(决策核出口;开关关的 no-op 臂也走此写,值不变)。
    fn remember(&self, newest: Option<String>) {
        *self.remembered.lock().unwrap() = newest;
    }

    fn remembered(&self) -> Option<String> {
        self.remembered.lock().unwrap().clone()
    }
}

/// mac 零预下载门判定(纯函数,跨平台单测;R2 实机修,用户钦定重申):
/// macOS 无延迟渲染(T0 尖刺:文件承诺 Finder 不消费),远端源文件自动
/// 入板 = 「下载落收件箱后真 URL 入板」的**即时下载**——远端每复制一个
/// 文件 mac 就默默下载,违反「复制不预下载,粘贴才下载」钦定。门=
/// RemotePush 面 × 文件条目 × 远端源 → 拒自动写板(用户想粘先点「复制」
/// = 显式面按需下载+入板,既有 T0 退路语义;MakeNewest 显式置顶不在门
/// 内)。Linux(FUSE 流式)与 Windows(延迟壳)不受此门。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn mac_gate_blocks(
    origin: ClipChangeOrigin,
    is_files: bool,
    origin_device: &str,
    self_id: Option<&str>,
) -> bool {
    is_files
        && origin_device != "local"
        && self_id != Some(origin_device)
        && matches!(origin, ClipChangeOrigin::RemotePush)
}

/// store 变更收口(三个 fan-out 点调,各携各的来源):判边沿 → 可写来源
/// 且开关开 → 沿命令缝写系统剪切板。同步面(无 await):store 读 + 锁 +
/// try_send,三个调用点(api 异步 / serve 异步 / clipwin 泵线程经运行时
/// 投递的任务)都安全。ids 为空(防御面,调用点都已有变更才来)零开销。
pub(crate) fn note_store_change(
    state: &Arc<DaemonState>,
    origin: ClipChangeOrigin,
    ids: &[String],
) {
    if ids.is_empty() {
        return;
    }
    let on = state.clipboard_sync_to_system();
    let newest_entry = state.clipboard().newest();
    let newest = newest_entry.as_ref().map(|e| e.id.clone());
    let remembered = state.clipboard_autosync().remembered();
    let (write, next) = autosync_decision(on, origin, &remembered, newest.as_deref());
    state.clipboard_autosync().remember(next);
    if write {
        // 写装配与确认/copy 面同一 write_cmd_for(防回声闭环见模块注);
        // 无 clipwin 在场时命令缓冲/满弃(best-effort,引擎不自建错误面)。
        if let Some(entry) = newest_entry {
            // **R2 实机修:mac 零预下载门**(纯函数判定;仅 macos 编入,
            // Linux/Windows 臂零行为变化)。
            #[cfg(target_os = "macos")]
            {
                if mac_gate_blocks(
                    origin,
                    entry.is_files,
                    &entry.origin_device,
                    state.self_device_id().as_deref(),
                ) {
                    tracing::info!(id = %entry.id, "自动同步:mac 远端源文件不自动入板(零预下载;显式复制才下载)");
                    return;
                }
            }
            // **R4j 撤 R4b 文件跳过(用户钦定:「A 复制,B 直接 Ctrl+V」
            // 必须可用)**:R4b 跳过的理由(延迟渲染壳被剪贴板管理器触碰
            // 即消费,116ms 假渲染实锚)已随 R4f/R4h 空真 HDROP + 键盘
            // 钩子机制退役——挂壳=零字节标记+粘贴触发器,任何触碰者读到
            // 空表无副作用,真正的拉取只在 Ctrl+V 那一刻(不预取)。
            // 文件与文字同臂:write_cmd_for 按 kind 分派(文件=
            // SetDeferredFiles 远端臂空壳+pending;本机条目=真实 HDROP)。
            // 位图 DIB blob 缺失 → None = 静默跳过(引擎入账不受扰)。
            match write_cmd_for(&state.clipboard(), &entry) {
                Some(cmd) => {
                    tracing::info!(id = %entry.id, origin = ?origin, files = entry.is_files, "自动同步:最新条目写入系统剪切板");
                    state.clip_cmd_send(cmd);
                }
                None => {
                    tracing::debug!(id = %entry.id, "自动同步:位图 DIB blob 缺失,写板跳过")
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R2 实机修钉面:mac 零预下载门矩阵(纯函数;仅 macos 编入生产面,
    /// 判定语义跨平台钉死)——RemotePush × 远端源文件 = 拒;显式置顶 /
    /// 本机源 / "local" 字面 / 非文件 / 同源 = 放行。
    #[test]
    fn mac_gate_matrix_pins_zero_predownload() {
        // 主判:RemotePush × 远端源文件 → 拒
        assert!(
            mac_gate_blocks(ClipChangeOrigin::RemotePush, true, "dev-b", Some("dev-a")),
            "远端源文件 RemotePush = 拒自动入板(零预下载)"
        );
        // 显式置顶(MakeNewest)放行:用户显式动作,按需下载可接受
        assert!(
            !mac_gate_blocks(ClipChangeOrigin::MakeNewest, true, "dev-b", Some("dev-a")),
            "显式置顶不在门内"
        );
        // 本机源(自机 id)与 "local" 字面放行:无下载发生
        assert!(!mac_gate_blocks(ClipChangeOrigin::RemotePush, true, "dev-a", Some("dev-a")));
        assert!(!mac_gate_blocks(ClipChangeOrigin::RemotePush, true, "local", Some("dev-a")));
        // 非文件条目(文字/位图)放行:写板零下载
        assert!(!mac_gate_blocks(ClipChangeOrigin::RemotePush, false, "dev-b", Some("dev-a")));
        // 未登录(None 自机 id):origin 非 local → 仍拒(远端面)
        assert!(mac_gate_blocks(ClipChangeOrigin::RemotePush, true, "dev-b", None));
    }

    /// 决策核矩阵(纯函数;模块注语义逐臂钉死):
    /// 开关关全 no-op;边沿同 newest 不重放;可写来源两臂写;豁免来源
    /// 两臂只入账;空仓无可写。
    #[test]
    fn decision_matrix_pins_r1_semantics() {
        let id_a = "aaaa".to_string();
        let remembered = Some(id_a.clone());
        // 开关关:任何来源都 no-op,remembered 不动(重开后首个变更按
        // 边沿判一次的入账口径)
        for origin in [
            ClipChangeOrigin::LocalCapture,
            ClipChangeOrigin::RemotePush,
            ClipChangeOrigin::MakeNewest,
            ClipChangeOrigin::LocalMutation,
        ] {
            let (w, r) = autosync_decision(false, origin, &remembered, Some("bbbb"));
            assert!(!w, "开关关({origin:?})不写");
            assert_eq!(r, remembered, "开关关({origin:?})不入账");
        }
        // 边沿:同 newest(重复捕获折叠/幂等重确认)不重放
        for origin in [
            ClipChangeOrigin::RemotePush,
            ClipChangeOrigin::MakeNewest,
            ClipChangeOrigin::LocalCapture,
        ] {
            let (w, r) = autosync_decision(true, origin, &remembered, Some("aaaa"));
            assert!(!w, "同 newest({origin:?})不重放");
            assert_eq!(r, Some("aaaa".to_string()));
        }
        // 可写来源:RemotePush / MakeNewest 变更 newest → 写 + 入账
        for origin in [ClipChangeOrigin::RemotePush, ClipChangeOrigin::MakeNewest] {
            let (w, r) = autosync_decision(true, origin, &remembered, Some("bbbb"));
            assert!(w, "可写来源({origin:?})必须写");
            assert_eq!(r, Some("bbbb".to_string()), "写后入账新 newest");
        }
        // 豁免来源:LocalCapture / LocalMutation 变更 newest → 只入账
        for origin in [ClipChangeOrigin::LocalCapture, ClipChangeOrigin::LocalMutation] {
            let (w, r) = autosync_decision(true, origin, &remembered, Some("bbbb"));
            assert!(!w, "豁免来源({origin:?})不写");
            assert_eq!(r, Some("bbbb".to_string()), "入账新 newest(后续边沿基准)");
        }
        // 空仓(全删/轮换清空):任何来源都不写(无可写物),入账 None
        let (w, r) = autosync_decision(true, ClipChangeOrigin::RemotePush, &remembered, None);
        assert!(!w, "空仓不写");
        assert_eq!(r, None);
        // 空仓稳态(None→None):边沿不重放
        let (w, r) = autosync_decision(true, ClipChangeOrigin::RemotePush, &None, None);
        assert!(!w);
        assert_eq!(r, None);
    }

    /// 引擎端到端(R1 主用例,real DaemonState):播种不写 → 远端推翻
    /// newest → SetText 入命令缝;本地捕获豁免只入账;同 newest 边沿不
    /// 重放;开关关吞写。
    #[test]
    fn engine_remote_push_writes_capture_exempt_edge_holds() {
        use crate::clipboard::{text_entry_id, ClipEntry};

        let home = tempfile::tempdir().unwrap();
        let (events, _) = tokio::sync::broadcast::channel(16);
        let update = Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        let state = Arc::new(
            DaemonState::load(
                home.path(),
                home.path().join("inbox"),
                None,
                crate::inbox_dest::staging_dir(home.path()),
                false,
                false,
                Default::default(),
                Default::default(),
                crate::ctrl::ctrl_default_tuning(),
                events,
                update,
            )
            .expect("测试态装配"),
        );
        // 命令缝观察面:先领走接收端(测试态 tray=false,clipwin 不在),
        // 发送面的命令全数缓冲在此。
        let mut rx = state.clip_cmd_take().expect("单槽恰一次领取");
        // 开关开(自动同步默认关;前置开闸,关臂在文末专项)
        state.set_clipboard_sync_to_system(true).unwrap();

        let base = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mk = |text: &str, off: u64| ClipEntry {
            id: text_entry_id(text),
            is_files: false,
            text: text.to_string(),
            chars: 2,
            last_copied_ms: base + off,
            origin_ms: base + off,
            ..Default::default()
        };
        let store = state.clipboard();
        let id_a = text_entry_id("aaa");
        store.upsert(&mk("aaa", 100));
        // 启动播种:入账现行 newest 不写(重启不倒写)
        state.clipboard_autosync().seed(store.newest().map(|e| e.id.clone()));
        assert!(rx.try_recv().is_err(), "播种不产生写命令");

        // 远端推:bump 既有条目到更新时标(同 id 重放折叠,但 last_copied_ms
        // 翻新——模拟对端置顶回推)→ newest id 不变,边沿不重放
        let mut bumped = mk("aaa", 100);
        bumped.last_copied_ms = base + 500;
        assert!(store.upsert(&bumped), "折叠翻新时刻");
        let ids = [id_a.clone()];
        note_store_change(&state, ClipChangeOrigin::RemotePush, &ids);
        assert!(rx.try_recv().is_err(), "同 newest 边沿不重放");

        // 远端推新条目(时标越既有 newest):翻 newest → SetText 写入
        let id_b = text_entry_id("bbb");
        store.upsert(&mk("bbb", 600));
        let ids = [id_b.clone()];
        note_store_change(&state, ClipChangeOrigin::RemotePush, &ids);
        let cmd = rx.try_recv().expect("远端推翻 newest 必产生写命令");
        assert!(matches!(cmd, ClipCmd::SetText(ref t) if t == "bbb"), "文字条目 → SetText: {cmd:?}");

        // 本地捕获(新条目翻 newest):豁免——无命令,newest 入账
        let id_c = text_entry_id("ccc");
        store.upsert(&mk("ccc", 700));
        let ids = [id_c.clone()];
        note_store_change(&state, ClipChangeOrigin::LocalCapture, &ids);
        assert!(rx.try_recv().is_err(), "本地捕获豁免不写");
        // 捕获入账后,同 newest 的远端幂等重推:边沿不重放
        note_store_change(&state, ClipChangeOrigin::RemotePush, &ids);
        assert!(rx.try_recv().is_err(), "捕获入账后的同 newest 推送不重放");

        // 开关关:远端推新条目翻 newest → 全 no-op
        state.set_clipboard_sync_to_system(false).unwrap();
        let id_d = text_entry_id("ddd");
        store.upsert(&mk("ddd", 400));
        let ids = [id_d];
        note_store_change(&state, ClipChangeOrigin::RemotePush, &ids);
        assert!(rx.try_recv().is_err(), "开关关不写");

        // 重开 + make-newest RPC 面:置顶**另一条**翻 newest(remembered
        // 仍 = ccc,捕获面入账)→ 写(引擎逐变更读权威值)
        state.set_clipboard_sync_to_system(true).unwrap();
        let mut pinned = mk("bbb", 200);
        pinned.last_device = "self".into();
        pinned.last_copied_ms = base + 900;
        assert!(store.upsert(&pinned), "置顶翻时刻必变更");
        let ids = [id_b];
        note_store_change(&state, ClipChangeOrigin::MakeNewest, &ids);
        let cmd = rx.try_recv().expect("make-newest 翻 newest 必产生写命令");
        assert!(matches!(cmd, ClipCmd::SetText(ref t) if t == "bbb"), "置顶写新 newest: {cmd:?}");
        // 边沿收口:再无积压命令
        assert!(rx.try_recv().is_err(), "无多余命令");
    }

    /// 文件条目 → SetDeferredFiles(R1 裁定装配;R4b 曾钦定 autosync 跳
    /// 过文件,R4j 撤销——同臂直写,见引擎注)。
    #[test]
    fn engine_files_newest_writes_deferred_shell() {
        use crate::clipboard::{files_entry_id, ClipEntry, ClipFile};

        let home = tempfile::tempdir().unwrap();
        let (events, _) = tokio::sync::broadcast::channel(16);
        let update = Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        let state = Arc::new(
            DaemonState::load(
                home.path(),
                home.path().join("inbox"),
                None,
                crate::inbox_dest::staging_dir(home.path()),
                false,
                false,
                Default::default(),
                Default::default(),
                crate::ctrl::ctrl_default_tuning(),
                events,
                update,
            )
            .expect("测试态装配"),
        );
        let mut rx = state.clip_cmd_take().expect("单槽恰一次领取");
        state.set_clipboard_sync_to_system(true).unwrap();

        let base = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let files = vec![ClipFile {
            path: r"C:\a\报告.pdf".into(),
            name: "报告.pdf".into(),
            size: 3,
            mtime: 1,
        }];
        let id = files_entry_id("dev-a", &files);
        let entry = ClipEntry {
            id: id.clone(),
            is_files: true,
            files,
            total_size: 3,
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: base,
            origin_ms: base,
            ..Default::default()
        };
        state.clipboard().upsert(&entry);
        note_store_change(&state, ClipChangeOrigin::RemotePush, std::slice::from_ref(&id));
        // R4j 撤 R4b 跳过:文件 newest → SetDeferredFiles(远端空壳+pending,
        // Ctrl+V 才拉取——「A 复制,B 直接粘贴」的用户钦定语义)。
        let cmd = rx.try_recv().expect("文件 newest 必产写命令(R4j 撤跳过)");
        assert!(
            matches!(cmd, ClipCmd::SetDeferredFiles { ref entry_id } if entry_id == &id),
            "文件 newest 写延迟壳: {cmd:?}"
        );
        let tid = crate::clipboard::text_entry_id("after-file-text");
        let tentry = crate::clipboard::ClipEntry {
            id: tid.clone(),
            is_files: false,
            text: "after-file-text".into(),
            chars: 16,
            last_device: "dev-a".into(),
            origin_device: "dev-a".into(),
            last_copied_ms: base + 1,
            origin_ms: base + 1,
            ..Default::default()
        };
        state.clipboard().upsert(&tentry);
        note_store_change(&state, ClipChangeOrigin::RemotePush, &[tid]);
        let cmd = rx.try_recv().expect("文字 newest 照写");
        assert!(
            matches!(cmd, ClipCmd::SetText(ref t) if t == "after-file-text"),
            "文件跳过不伤文字臂: {cmd:?}"
        );
    }
}
