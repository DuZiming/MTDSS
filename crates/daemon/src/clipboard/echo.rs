//! 跨端回声抑制(V4-2 R4,用户钦定 3s 窗):远端桌面工具(向日葵/ToDesk)
//! 的双向**文字**同步会把 A 的复制瞬时转写进 B 的系统剪切板——B 捕获后
//! 按同 id 折叠 max-wins,归属/时间戳翻到 B(现场实锚:文字条目
//! `origin=A last=B` 恒错乱;文件 HDROP 远端工具不同步,故文件条目恒对)。
//!
//! 抑制规则:远端推送/对账**应用条目 X 后 3 秒内**,本机捕获产生**同 id**
//! 条目 = 同步回声——跳过本次 upsert(条目已在场且内容同 id 必同,
//! 折叠本是 no-op,跳过即「入库不翻归属」的等价实现)。真人在窗内再复制
//! 同内容会被吞一次归属(极边角,钦定接受);不同内容 id 不同,不受影响。
//!
//! 记录面:远端条目到达的两个口(serve push 应用臂 + sync 对账 fetch 应用
//! 臂)都记;3s 过期惰性清扫(随查随清,无定时器——「不空转」界)。

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// 回声窗(用户钦定 3s:远端桌面工具剪贴板同步的典型往返上界)。
pub(crate) const REMOTE_ECHO_MS: u64 = 3000;

/// 远端应用记录 + 本地捕获记录(进程内;重启即空 = 无历史回声面)。
/// 两张表合成**双向**回声判定:
/// - 远端应用表 → 捕获侧抑制(先推送后捕获序:窗内同 id 捕获=转写,跳过);
/// - 本地捕获表 → 应用侧采纳(先捕获后推送序——向日葵比推送快时,
///   本地先建了同 id 条目;推送后到,近同时双捕=回声对,**采纳推送方
///   归属**(推送方=真复制者,本地那条是向日葵转写)——max-wins 单看
///   时间戳会把归属判给转写方,现场实锚:文字恒显 B)。
pub(crate) struct ClipboardEcho {
    inner: Mutex<Vec<(String, Instant)>>,
    local_captures: Mutex<Vec<(String, Instant)>>,
}

impl ClipboardEcho {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(Vec::new()),
            local_captures: Mutex::new(Vec::new()),
        }
    }

    /// 本地捕获记账(clipwin 捕获臂过回声检查后调;测试缝同记)。
    pub(crate) fn note_local_captured(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut g = self.local_captures.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|(_, t)| now.duration_since(*t) < Duration::from_millis(REMOTE_ECHO_MS));
        for id in ids {
            g.push((id.clone(), now));
        }
    }

    /// 应用侧回声对判定:本地 3s 内捕获过同 id(近同时双捕)。
    pub(crate) fn is_recent_local_capture(&self, id: &str) -> bool {
        let now = Instant::now();
        let mut g = self.local_captures.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|(_, t)| now.duration_since(*t) < Duration::from_millis(REMOTE_ECHO_MS));
        g.iter().any(|(i, _)| i == id)
    }

    /// 远端条目应用记账(serve push / sync fetch 两口调;ids 为空零开销)。
    pub(crate) fn note_remote_applied(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut g = self.lock();
        g.retain(|(_, t)| now.duration_since(*t) < Duration::from_millis(REMOTE_ECHO_MS));
        for id in ids {
            g.push((id.clone(), now));
        }
    }

    /// 捕获回声判定:同 id 在窗内 = 回声(抑制 upsert)。
    /// 消费面 = clipwin 捕获臂(Windows);非 Windows lib 面无消费者,
    /// CI clippy 1.100 -D 实红——沿 build_hdrop_bytes cfg_attr 门先例。
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn is_remote_echo(&self, id: &str) -> bool {
        let now = Instant::now();
        let mut g = self.lock();
        g.retain(|(_, t)| now.duration_since(*t) < Duration::from_millis(REMOTE_ECHO_MS));
        g.iter().any(|(i, _)| i == id)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<(String, Instant)>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_window_semantics() {
        let e = ClipboardEcho::new();
        e.note_remote_applied(&["abc".into()]);
        assert!(e.is_remote_echo("abc"), "窗内同 id = 回声");
        assert!(!e.is_remote_echo("other"), "异 id 不抑制");
        // 过期:直接构造超窗记录(避免真睡 3s)
        {
            let mut g = e.lock();
            g.clear();
            g.push(("old".into(), Instant::now() - Duration::from_millis(REMOTE_ECHO_MS + 100)));
        }
        assert!(!e.is_remote_echo("old"), "超窗过期清扫,不抑制");
        // 空ids零开销 + 查询即清扫(过期项被 retain 移除)
        e.note_remote_applied(&[]);
        assert!(e.lock().is_empty() || e.lock().iter().all(|(i, _)| i != "old"));
    }
}
