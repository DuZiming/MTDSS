//! 自写回声表纯模块(V4-3 T8,自 clipwin 16 深语义抽出):剪切板平台层
//! 「写系统剪切板 → 系统回声事件 → 不得再捕获成新复制」的有界记账面。
//!
//! **形态**:HashSet 判成员 + VecDeque 保插入序做 FIFO 逐出,双结构一致
//! 由 [`SelfWrites::remember`] 单点维护——与 clipwin 原实现逐字同语义,
//! 泛化 key 类型以跨平台共用:
//! - Windows clipwin:key = 写后剪贴板 seq(u32,GetClipboardSequenceNumber);
//! - Linux clipx11:key = 写回条目 id(String,内容寻址——他方内容相同时
//!   捕获产得同 id,命中即吞);
//! - T10 macOS 层:同 clipx11 形态复用。
//!
//! 命中**不清除**(16 深度远超人手速回声窗口,同 clipwin 原注);表有界
//! 防长跑膨胀。纯数据结构零 IO,跨平台编译、内联单测跨平台跑(T10 复用
//! 前的锚点测试)。

use std::collections::{HashSet, VecDeque};
use std::hash::Hash;

/// 自写记录容量:最近 16 次写(人手速确认事件,16 深度远超任何回声
/// 窗口;有界防长跑膨胀)。clipwin 原值原语义(T8 抽出,T10 复用)。
pub(crate) const SELF_WRITES_CAP: usize = 16;

/// 自写有界记录:写系统剪切板后 [`SelfWrites::remember`],回声事件到达
/// 时 [`SelfWrites::contains`] 命中即吞(不把自家写捕回条目)。
#[derive(Debug)]
pub(crate) struct SelfWrites<K: Eq + Hash + Clone> {
    set: HashSet<K>,
    order: VecDeque<K>,
}

impl<K: Eq + Hash + Clone> Default for SelfWrites<K> {
    fn default() -> Self {
        Self {
            set: HashSet::new(),
            order: VecDeque::new(),
        }
    }
}

impl<K: Eq + Hash + Clone> SelfWrites<K> {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 记一次写(重复记同 key 不扩位不逐人;超帽挤最老,FIFO)。
    pub(crate) fn remember(&mut self, key: K) {
        if self.set.insert(key.clone()) {
            self.order.push_back(key);
        }
        // 有界收口:超帽挤最老(重复记同 key 不扩位不逐人)
        while self.order.len() > SELF_WRITES_CAP {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            self.set.remove(&old);
        }
    }

    /// 回声判定(命中不清除——16 深度即生命周期)。
    pub(crate) fn contains(&self, key: &K) -> bool {
        self.set.contains(key)
    }
}

#[cfg(test)]
mod tests {
    use super::{SelfWrites, SELF_WRITES_CAP};

    /// 自写记录有界:FIFO 逐出(>16 挤最老)、重复记同 key 不重复占位
    /// (clipwin 原单测随抽出迁入,跨平台跑)。
    #[test]
    fn self_writes_bounded_fifo() {
        let mut w: SelfWrites<u32> = SelfWrites::new();
        for seq in 0..(SELF_WRITES_CAP as u32) {
            w.remember(seq);
        }
        assert!(w.contains(&0), "帽内最老在场");
        assert!(w.contains(&(SELF_WRITES_CAP as u32 - 1)), "帽内最新在场");
        // 第 17 记:挤掉最老 0
        w.remember(100);
        assert!(w.contains(&100), "最新在场");
        assert!(!w.contains(&0), "最老被逐出(有界 16)");
        assert!(w.contains(&1), "次老仍在(只挤最老一个)");
        // 重复记同 key:不扩位不挤人
        w.remember(100);
        assert!(w.contains(&1), "重复记不得逐出他人");
        assert!(w.contains(&100), "重复记自身仍在");
        // 空表零误伤
        let e: SelfWrites<u64> = SelfWrites::new();
        assert!(!e.contains(&0), "空表不误伤");
        // String key 形态(clipx11/T10 的 key 域)
        let mut s: SelfWrites<String> = SelfWrites::new();
        s.remember("abc".into());
        assert!(s.contains(&"abc".to_string()));
        assert!(!s.contains(&"abd".to_string()));
    }

    /// 帽值钉死(T8 抽出不改值;clipwin 原注:16 深度远超人手速回声窗)。
    #[test]
    fn cap_is_16() {
        assert_eq!(SELF_WRITES_CAP, 16);
    }
}
