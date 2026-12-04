//! 剪切板合并规则(纯函数,无 IO)。**临时桩:Task 4 落地完整实现与
//! 测试**——本文件当前只承载 store(T3)写路径引用的最小可用语义:
//! - [`fold_entry`]:同 id 合并 max-wins(时刻与最近设备;origin 不可变),
//!   返回是否变更;
//! - [`tomb_wins`]:墓碑 vs 条目的时刻比较(条目晚于删除 = 条目胜);
//! - [`rotate`]:条数帽/90 天 TTL/保险丝三闸,一律按 last_copied_ms 退役
//!   最老。
//!
//! 语义与 Task 4 完整实现一致(计划执行注:桩先行,Task 4 落地后 store
//! 测试自动升级为真合并语义,Task 4 测试另含「经 store.upsert 的双源合
//! 并」回归);`fold_hash`(digest 折叠哈希)归 Task 4 新增。Task 4 落地
//! 时整体重写本文件并补齐测试面。
//!
//! 桩的已知简化(留 Task 4 收口):保险丝按算术式估算条目字节(见
//! [`entry_bytes_estimate`]),对大量转义字符的内容会低估——保险丝是
//! 活力熔断不是硬预算,Task 4 落地时按真实序列化或增量水位法收口。

use super::{ClipEntry, ClipTomb, HISTORY_KEEP, HISTORY_TTL_MS};

/// 镜像包络字节的富余估计:估算只计条目面(墓碑走 30 天 TTL 有界,KB
/// 量级,由包络吸收),包络须 ≥ 实际包络(键名/括号/逗号 ≈ 30B)+ 富余,
/// 保证「估算 ≥ 实际」——保险丝方向安全(宁多退一条,不超线)。
const DUMP_ENVELOPE_BYTES: u64 = 64;

/// 同 id 条目合并(max-wins,spec §3):incoming 的 last_copied_ms 更新
/// → 接管 last_copied_ms 与 last_device(最近「放进去」的设备);origin
/// 字段不可变;其余内容字段同 id 同内容(哈希面),不动。返回是否变更
/// (平局/更早 = 无变更,调用方不空写)。
pub(crate) fn fold_entry(existing: &mut ClipEntry, incoming: &ClipEntry) -> bool {
    if incoming.last_copied_ms > existing.last_copied_ms {
        existing.last_copied_ms = incoming.last_copied_ms;
        existing.last_device = incoming.last_device.clone();
        true
    } else {
        false
    }
}

/// 墓碑 vs 条目(spec §3):条目 last_copied_ms **晚于**删除时刻 = 条目
/// 胜(确定复活);否则墓碑胜(迟到复制,压制)。
pub(crate) fn tomb_wins(tomb: &ClipTomb, e: &ClipEntry) -> bool {
    e.last_copied_ms <= tomb.deleted_ms
}

/// 轮换三闸(写路径收口,spec §2):①90 天 TTL 超龄退役;②条数帽
/// [`HISTORY_KEEP`] 超限退役最老;③总额保险丝——条目面序列化估算超
/// `budget_bytes` 时按最老退役直至线下(条数远小于帽也触发)。一律按
/// last_copied_ms 最老退役(平局按 id,确定性)。退役是本地策略,调用
/// 方(store 差集面)清产物 blob/clip-cache,不传播。
pub(crate) fn rotate(entries: &mut Vec<ClipEntry>, now_ms: u64, budget_bytes: u64) {
    // ① TTL:超龄一律退役(与帽/保险丝同键:最老优先)
    entries.retain(|e| now_ms.saturating_sub(e.last_copied_ms) < HISTORY_TTL_MS);
    // ②③ 同键最老退役:升序整形后头部即最老
    entries.sort_unstable_by(|a, b| {
        a.last_copied_ms
            .cmp(&b.last_copied_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    if entries.len() > HISTORY_KEEP {
        entries.drain(..entries.len() - HISTORY_KEEP);
    }
    // ③ 保险丝:单条镜像字节算术估算(见 [`entry_bytes_estimate`]),超
    //    预算退役最老直至线下
    let sizes: Vec<u64> = entries.iter().map(entry_bytes_estimate).collect();
    let mut total = DUMP_ENVELOPE_BYTES + sizes.iter().sum::<u64>() + entries.len() as u64;
    let mut retire = 0usize;
    while total > budget_bytes && retire < entries.len() {
        total -= sizes[retire] + 1; // +1 = 数组逗号
        retire += 1;
    }
    if retire > 0 {
        entries.drain(..retire);
    }
}

/// 单条目镜像字节估算(桩面算术式,避免逐条序列化的 O(总量) 开销):
/// 标量/键名基座富余 + 字符串字段线性计(id 64 hex、text、设备名、文件
/// 表、blob 引用)。对常规内容估算 ≥ 实际(键名与标量开销全在基座内);
/// 大量转义字符的文本会低估——保险丝是活力熔断不是硬预算,KB 级偏差
/// 方向可接受;Task 4 落地时按真实序列化或增量水位法收口。
fn entry_bytes_estimate(e: &ClipEntry) -> u64 {
    128 + e.id.len() as u64
        + e.text.len() as u64
        + e.origin_device.len() as u64
        + e.last_device.len() as u64
        + e.files
            .iter()
            .map(|f| 64 + 2 * (f.path.len() + f.name.len()) as u64)
            .sum::<u64>()
        + e.thumbs.iter().map(|t| 32 + t.file.len() as u64).sum::<u64>()
}
