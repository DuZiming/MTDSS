//! 剪切板合并规则与 digest(纯函数,无 IO;V4-2 T4)。
//!
//! 四面(store 写路径与 serve 对账共用):
//! - [`fold_entry`]:同 id 条目合并 max-wins——incoming 时刻**严格更新**
//!   才接管 last_copied_ms 与 last_device(平局/更早不动),origin 字段
//!   不可变;返回是否变更(调用方不空写);
//! - [`tomb_wins`]:墓碑 vs 条目——条目 last_copied_ms **严格晚于**删除
//!   时刻 = 条目胜(确定复活),否则墓碑胜(迟到复制压制);
//! - [`rotate`]:90 天 TTL/200 条帽(R5 用户钦定)/保险丝三闸,一律按 last_copied_ms
//!   最老退役(平局按 id,确定性);退役是本地策略,不传播;
//! - [`fold_hash`]:集合内容指纹(顺序不敏感),serve digest 臂的快速
//!   对账原料。
//!
//! **保险丝双段核算**(T3 评审携带缺口收口):serde_json 对控制字符逐
//! 字节 `\u00XX` 转义(1B→6B),纯算术估算对转义密集镜像系统性低估——
//! 估算读「线下」而实际超线。收口:估算进入 `budget/8` 水位(最坏扩张
//! 6× 的高危带)即切逐条真实序列化精算;远离水位的常规面仍走廉价估算
//! (见 [`FUSE_EXACT_WATERMARK_DIV`] 注)。

use super::{ClipEntry, ClipTomb, HISTORY_KEEP, HISTORY_TTL_MS};

/// 镜像包络字节的富余估计:估算只计条目面(墓碑走 30 天 TTL 有界,KB
/// 量级,由包络吸收),包络须 ≥ 实际包络(键名/括号/逗号 ≈ 30B)+ 富余,
/// 保证「核算 ≥ 实际」——保险丝方向安全(宁多退一条,不超线)。
const DUMP_ENVELOPE_BYTES: u64 = 64;

/// 保险丝精确核算水位分母:估算进入 `budget/8` 即切逐条真实序列化。
/// 依据:转义最坏扩张 = 控制字符 `\u00XX`(1B→6B),普通转义(`\"`
/// `\\` `\n` 等)至多 2×——估算低于水位时,即使逐字节全转义,实际也
/// 不可能越过预算(6 × 1/8 = 3/4 < 1)。远离水位的常规面保持廉价估算,
/// 不做逐条序列化。
const FUSE_EXACT_WATERMARK_DIV: u64 = 8;

/// FNV-1a 64 位偏移基与素数([`fold_hash`] 折叠基元)。
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// 同 id 条目合并(max-wins,spec §3):incoming 的 last_copied_ms **严
/// 格更新** → 接管 last_copied_ms 与 last_device(最近「放进去」的设备);
/// 平局/更早一律不动(origin 字段永不可变);其余内容字段同 id 同内容
/// (哈希面),不动。返回是否变更(无变更时调用方不空写)。
pub(crate) fn fold_entry(existing: &mut ClipEntry, incoming: &ClipEntry) -> bool {
    if incoming.last_copied_ms > existing.last_copied_ms {
        existing.last_copied_ms = incoming.last_copied_ms;
        existing.last_device = incoming.last_device.clone();
        true
    } else {
        false
    }
}

/// 墓碑 vs 条目(spec §3):条目 last_copied_ms **严格晚于**删除时刻 =
/// 条目胜(返回 false,确定复活);相等或更早 = 墓碑胜(返回 true,
/// 迟到复制压制)。相等归墓碑:同毫秒的「复制后即删」按删除者意图收场。
pub(crate) fn tomb_wins(tomb: &ClipTomb, e: &ClipEntry) -> bool {
    e.last_copied_ms <= tomb.deleted_ms
}

/// 轮换三闸(写路径收口,spec §2):①90 天 TTL 超龄退役;②条数帽
/// [`HISTORY_KEEP`] 超限退役最老;③总额保险丝——条目面核算(镜像
/// JSON 序列化 + 位图 DIB 有效负载,终审修口径)超过
/// `budget_bytes` 时按最老退役直至线下(条数远小于帽也触发)。一律按
/// last_copied_ms 最老退役(平局按 id,确定性)。退役是本地策略,调用
/// 方(store 差集面)清产物 blob/clip-cache,不传播。
///
/// ③ 双段核算(见 [`FUSE_EXACT_WATERMARK_DIV`] 注):估算远低于水位走
/// 算术估算;进入水位即逐条 `serde_json::to_vec` 精算,封死转义密集镜像
/// 「估算读线下、实际超线」的缺口。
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
    // ③ 保险丝:先算术估算(廉价面);进入精确水位即逐条真实序列化
    //    精算,超预算退役最老直至线下
    let mut sizes: Vec<u64> = entries.iter().map(entry_bytes_estimate).collect();
    let mut total = mirror_bytes(DUMP_ENVELOPE_BYTES, &sizes);
    if total > budget_bytes / FUSE_EXACT_WATERMARK_DIV {
        for (sz, e) in sizes.iter_mut().zip(entries.iter()) {
            // 纯数据面序列化不可失败;失败(理论不可达)记 u64::MAX,
            // 方向安全:保险丝宁全退,不超线。位图条目另加 DIB 有效负载
            // (blob 在盘、镜像只持引用——精算含载荷,与估算同口径,防
            // 精算段把位图条目算小回估,终审修)。
            *sz = serde_json::to_vec(e).map_or(u64::MAX, |v| v.len() as u64)
                + dib_payload_bytes(e);
        }
        total = mirror_bytes(DUMP_ENVELOPE_BYTES, &sizes);
    }
    let mut retire = 0usize;
    while total > budget_bytes && retire < entries.len() {
        total = total.saturating_sub(sizes[retire].saturating_add(1)); // +1 = 数组逗号
        retire += 1;
    }
    if retire > 0 {
        entries.drain(..retire);
    }
}

/// 集合内容指纹(对账 digest,spec §3):条目 (id, last_copied_ms) 对与
/// 墓碑 (id, deleted_ms) 对逐条 FNV-1a,再按 wrapping 加法折叠——加法
/// 交换,顺序不敏感;任一 id/时刻变化即换指纹。条目/墓碑域标签分离,
/// 同值 (id, ms) 不互消;id 带长前缀,跨字段拼接无歧义。digest 相等 =
/// 两端视为一致(快速对账跳过全量),不等 = 触发全量对账;64 位便利
/// 面指纹(配对设备信任模型),非完整性证明。
///
/// 消费面:store::digest(T5 接线)。
pub(crate) fn fold_hash(entries: &[ClipEntry], tombs: &[ClipTomb]) -> u64 {
    let mut acc = 0u64;
    for e in entries {
        acc = acc.wrapping_add(item_hash(0x01, &e.id, e.last_copied_ms));
    }
    for t in tombs {
        acc = acc.wrapping_add(item_hash(0x02, &t.id, t.deleted_ms));
    }
    acc
}

/// 单条折叠基元:FNV-1a over(域标签 + id 长前缀 + id + 时刻 LE)。
/// 长前缀封「id A 尾接时刻 B 头」的拼接歧义;域标签封条目/墓碑同值互消。
fn item_hash(tag: u8, id: &str, ms: u64) -> u64 {
    let mut h = FNV_OFFSET_BASIS;
    let mut step = |b: u8| {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    };
    step(tag);
    for b in (id.len() as u64).to_le_bytes() {
        step(b);
    }
    for b in id.bytes() {
        step(b);
    }
    for b in ms.to_le_bytes() {
        step(b);
    }
    h
}

/// 镜像条目面字节:包络 + 逐条 + 每条记一个逗号(尾逗号多算一个,括号
/// 在包络内)——恰为逐条对象长之和时与真实数组长度差 ±1B,与包络富余
/// 同量级,方向安全。
fn mirror_bytes(envelope: u64, sizes: &[u64]) -> u64 {
    envelope + sizes.iter().sum::<u64>() + sizes.len() as u64
}

/// 单条目镜像字节估算(廉价面算术式,避免逐条序列化的 O(总量) 开销):
/// 标量/键名基座富余 + 字符串字段线性计(id 64 hex、text、设备名、文件
/// 表、blob 引用)。**位图条目的 DIB 按真实字节长计入**(终审修:载荷
/// 住 blob、镜像只持引用,但保险丝预算核算「镜像 JSON + 位图 DIB 载荷」
/// 的总量,见 [`dib_payload_bytes`]——此前估算全盲于内联 DIB,单截图
/// 可把镜像静默撑到 ~55MiB)。对常规内容估算 ≥ 实际(键名与标量开销全
/// 在基座内);转义密集内容会低估(控制字符 `\u00XX` 1B→6B)——低估面
/// 由 [`rotate`] 的精确水位切换兜住,本估算只在水位以下的常规件面作准。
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
        + dib_payload_bytes(e)
}

/// 位图条目的 DIB 有效负载字节(真实面;非位图恒 0):blob 虽在盘、镜
/// 像只持引用,但 32MiB 保险丝预算按「镜像 JSON + 位图 DIB 载荷」总量
/// 核算(终审修口径)。total_size 在位图条目恒 = DIB 字节长(捕获
/// build_image_entry 与入线 from_proto 同源落定),估算与精算两段共用本
/// 基元,口径恒一致。
fn dib_payload_bytes(e: &ClipEntry) -> u64 {
    if e.is_image { e.total_size } else { 0 }
}

#[cfg(test)]
mod tests {
    use std::slice::from_ref;

    use super::*;
    use crate::clipboard::{text_entry_id, DibBlob, ThumbRef};

    /// 文字条目速造(id 随文;merge 测试面共用)。
    fn text_entry(text: &str, ts: u64, dev: &str) -> ClipEntry {
        ClipEntry {
            id: text_entry_id(text),
            is_files: false,
            text: text.to_string(),
            chars: text.chars().count() as u32,
            origin_device: dev.into(),
            last_device: dev.into(),
            last_copied_ms: ts,
            origin_ms: ts,
            ..Default::default()
        }
    }

    /// ①(brief)双源同 id 合并 max-wins:incoming 严格更新才翻新——
    /// 接管 last_copied_ms 与 last_device;origin 字段不可变(对端视角
    /// 的 origin 不同也不写入);平局(含异 last_device)与更早一律
    /// 无变更且返回 false。
    #[test]
    fn fold_entry_max_wins_pinned() {
        let mut existing = text_entry("hello", 1000, "dev-a");
        // 双源:dev-b 更晚复制同一内容(同 id),其对端视角 origin 不同
        let mut incoming = text_entry("hello", 2000, "dev-b");
        incoming.origin_device = "dev-z".into();
        incoming.origin_ms = 1999;
        assert!(fold_entry(&mut existing, &incoming), "严格更新 = 变更");
        assert_eq!(existing.last_copied_ms, 2000, "接最近时刻");
        assert_eq!(existing.last_device, "dev-b", "接最近设备");
        assert_eq!(existing.origin_device, "dev-a", "origin 不可变");
        assert_eq!(existing.origin_ms, 1000, "origin 不可变");
        // 平局:即使 last_device 不同也无变更
        let tie = text_entry("hello", 2000, "dev-c");
        assert!(!fold_entry(&mut existing, &tie), "平局不翻新");
        assert_eq!(existing.last_device, "dev-b", "平局不换设备");
        assert_eq!(existing.last_copied_ms, 2000);
        // 更早:不翻新
        let older = text_entry("hello", 1999, "dev-d");
        assert!(!fold_entry(&mut existing, &older), "更早不翻新");
        assert_eq!(existing.last_device, "dev-b");
        assert_eq!(existing.last_copied_ms, 2000);
    }

    /// ②(brief)墓碑 vs 条目边界:条目严格晚于删除 = 条目胜(确定
    /// 复活);相等或更早 = 墓碑胜(迟到复制压制)。
    #[test]
    fn tomb_wins_boundary_pinned() {
        let e = text_entry("hello", 1000, "dev-a");
        let mk_tomb = |ms: u64| ClipTomb {
            id: e.id.clone(),
            deleted_ms: ms,
            deleted_by: "dev-b".into(),
        };
        assert!(!tomb_wins(&mk_tomb(999), &e), "条目晚于删除 → 条目胜");
        assert!(tomb_wins(&mk_tomb(1000), &e), "相等 → 墓碑胜");
        assert!(tomb_wins(&mk_tomb(1001), &e), "条目早于删除 → 墓碑胜");
    }

    /// ③(brief)rotate 三闸各自触发:TTL 闸(恰满退役、差一毫秒保留,
    /// 边界钉死)、条数闸(超帽退役最老)、保险丝闸(条数远小于帽按
    /// 体积退役最老)。
    #[test]
    fn rotate_gates_ttl_count_budget() {
        // TTL 闸:now - TTL = 退役;now - TTL + 1 = 保留
        let now = 1u64 << 40;
        let mut es = vec![
            text_entry("edge", now - HISTORY_TTL_MS, "dev-a"),
            text_entry("fresh", now - HISTORY_TTL_MS + 1, "dev-a"),
        ];
        rotate(&mut es, now, u64::MAX / 2);
        assert_eq!(es.len(), 1, "恰满 TTL 退役");
        assert_eq!(es[0].id, text_entry_id("fresh"), "差一毫秒保留");

        // 条数闸:1001 条收敛到帽,最老退役、最新保留
        let now2 = 1u64 << 41;
        let mut es: Vec<ClipEntry> = (0..=HISTORY_KEEP as u64)
            .map(|i| text_entry(&format!("c{i}"), now2 - 10_000 + i, "dev-a"))
            .collect();
        rotate(&mut es, now2, u64::MAX / 2);
        assert_eq!(es.len(), HISTORY_KEEP, "条数闸收敛到帽");
        assert!(
            !es.iter().any(|e| e.id == text_entry_id("c0")),
            "最老退役"
        );
        assert!(
            es.iter()
                .any(|e| e.id == text_entry_id(&format!("c{HISTORY_KEEP}"))),
            "最新保留"
        );

        // 保险丝闸:3 × 1MiB 文字,budget 2MB → 退役到线下,最新保留
        let now3 = 1u64 << 42;
        let big = "a".repeat(1024 * 1024);
        let mut es: Vec<ClipEntry> = (0..3u64)
            .map(|i| text_entry(&format!("{i}{big}"), now3 + i, "dev-a"))
            .collect();
        rotate(&mut es, now3 + 3, 2_000_000);
        assert!(es.len() < 3, "保险丝闸触发: {}", es.len());
        assert!(
            es.iter()
                .all(|e| e.id != text_entry_id(&format!("0{big}"))),
            "最老先退役"
        );
        assert!(
            es.iter()
                .any(|e| e.id == text_entry_id(&format!("2{big}"))),
            "最新保留"
        );
    }

    /// ④(brief)fold_hash:顺序不敏感(任意重排同哈希);对任一
    /// last_copied_ms / deleted_ms / id 变化敏感;条目/墓碑域分离;确定性。
    #[test]
    fn fold_hash_order_insensitive_change_sensitive() {
        let es = [
            text_entry("alpha", 100, "dev-a"),
            text_entry("beta", 200, "dev-b"),
            text_entry("gamma", 300, "dev-c"),
        ];
        let ts = [
            ClipTomb { id: "t1".into(), deleted_ms: 150, deleted_by: "dev-a".into() },
            ClipTomb { id: "t2".into(), deleted_ms: 250, deleted_by: "dev-b".into() },
        ];
        let h = fold_hash(&es, &ts);
        assert_eq!(fold_hash(&es, &ts), h, "确定性");
        // 顺序不敏感:条目与墓碑各自任意重排,同哈希
        let mut es_rev = es.to_vec();
        es_rev.reverse();
        let mut ts_rev = ts.to_vec();
        ts_rev.reverse();
        assert_eq!(fold_hash(&es_rev, &ts_rev), h, "倒序不敏感");
        let mut es_rot = es.to_vec();
        es_rot.rotate_left(1);
        assert_eq!(fold_hash(&es_rot, &ts), h, "循环移位不敏感");
        // 敏感面:任一 last_copied_ms 变化
        let mut mixed = es.to_vec();
        mixed[1].last_copied_ms += 1;
        assert_ne!(fold_hash(&mixed, &ts), h, "last_copied_ms 变化必须变哈希");
        // 墓碑 deleted_ms 变化
        let mut ts2 = ts.to_vec();
        ts2[0].deleted_ms += 1;
        assert_ne!(fold_hash(&es, &ts2), h, "deleted_ms 变化必须变哈希");
        // id 变化
        let mut es3 = es.to_vec();
        es3[2].id = "different".into();
        assert_ne!(fold_hash(&es3, &ts), h, "id 变化必须变哈希");
        // 集合差:少一条 / 少一墓碑
        assert_ne!(fold_hash(&es[..2], &ts), h, "少一条目必须变哈希");
        assert_ne!(fold_hash(&es, &ts[..1]), h, "少一墓碑必须变哈希");
        // 空集 vs 非空
        assert_ne!(fold_hash(&[], &[]), h);
        assert_ne!(fold_hash(&[], &[]), fold_hash(&es, &[]));
        // 条目/墓碑同值 (id, ms) 不互消(域标签分离)
        let ce = ClipEntry { id: "x".into(), last_copied_ms: 7, ..Default::default() };
        let ct = ClipTomb { id: "x".into(), deleted_ms: 7, deleted_by: String::new() };
        assert_ne!(fold_hash(from_ref(&ce), &[]), fold_hash(&[], from_ref(&ct)), "域分离");
        assert_ne!(fold_hash(&[ce], &[ct]), fold_hash(&[], &[]), "同值不互消");
    }

    /// 位图 DIB 有效负载计入保险丝核算(终审修):估算含 DIB 真实字节
    /// (此前全盲——单个 ~15MiB 截图静默把镜像撑到 ~55MiB 无人过问);
    /// 保险丝闸按含载荷的核算退役最老、最新保留;文字条目不受位图载荷
    /// 影响(非位图恒 0)。
    #[test]
    fn fuse_counts_dib_payload() {
        let now = 1u64 << 44;
        let dib_len = 15u64 * 1024 * 1024; // 常规窗口截图量级
        let mk_img = |ts: u64| ClipEntry {
            id: format!("img-{ts:x}"),
            is_image: true,
            total_size: dib_len,
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: ts,
            origin_ms: ts,
            image_dib: Some(DibBlob::Ref(ThumbRef { file: "a.dib".into() })),
            ..Default::default()
        };
        // 估算面:位图条目 ≥ DIB 真实字节;文字条目同字节不涨。
        let img = mk_img(now);
        let estimate = entry_bytes_estimate(&img);
        assert!(
            estimate >= dib_len,
            "估算必须计入 DIB 真实字节: {estimate} < {dib_len}"
        );
        let plain = text_entry("plain", now, "dev-a");
        let mut with_size = plain.clone();
        with_size.total_size = 9_999_999;
        assert_eq!(
            entry_bytes_estimate(&plain),
            entry_bytes_estimate(&with_size),
            "非位图条目核算不受 total_size 影响(载荷基元只看 is_image 位)"
        );
        // 保险丝闸:两张 15MiB 位图 + budget 20MiB(预算收紧钉闸面;
        // STORE_FUSE_BYTES 32MiB 下两图恰线下,同语义)→ 最老退役、最新
        // 保留(载荷住 blob 不豁免核算)。
        let mut es = vec![mk_img(now), mk_img(now + 1)];
        rotate(&mut es, now + 2, 20 * 1024 * 1024);
        assert_eq!(es.len(), 1, "超预算最老位图退役: {}", es.len());
        assert_eq!(es[0].id, format!("img-{:x}", now + 1), "最新保留");
    }

    /// 保险丝转义缺口(T3 评审携带收口):控制字符密集的文本被 serde_json
    /// 逐字节 `\u00XX` 转义(1B→6B),算术估算读「线下」时实际超线——
    /// 必须按精确核算退役;同样字节的普通文本不误伤。
    #[test]
    fn fuse_exact_accounting_closes_control_char_gap() {
        let now = 1u64 << 43;
        let budget = 2_000_000u64;
        // 1MiB 控制字符:估算 ≈1.0002MB < budget(纯估算会放行),
        // 精确序列化 ≈6MB 超线 → 必须退役
        let ctrl = "\u{1}".repeat(1_000_000);
        let mut es = vec![text_entry(&ctrl, now, "dev-a")];
        rotate(&mut es, now, budget);
        assert!(es.is_empty(), "转义密集镜像必须按精算退役,不得超线存活");

        // 同字节普通文本:精算 ≈1MB ≤ budget,不误伤
        let plain = "a".repeat(1_000_000);
        let mut es = vec![text_entry(&plain, now, "dev-a")];
        rotate(&mut es, now, budget);
        assert_eq!(es.len(), 1, "普通文本同字节不误伤");
    }
}
