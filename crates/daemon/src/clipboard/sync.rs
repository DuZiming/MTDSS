//! 剪切板同步 actor(V4-2 T6):连接即对账 + 在线增量广播 + 旧端跳过。
//!
//! 三面(plan/spec §4 的发起端编排;响应端三臂归 T5 serve):
//! - **连接即对账**([`on_peer_ready`]):ctrl.rs 的连接建立钩点(发起端
//!   拨号入池直连 = [`crate::ctrl`] `spawn_initiator_serve` 缝;中继条目
//!   = request 拨号臂的入池点;被动侧 accept = respond_session 入池点)
//!   触发对端 reconcile——digest 一致即止,不一致 fetch 流式拉全量(重组
//!   契约见 [`FETCH_REASSEMBLY_CAP`] 注)经 serve 同一应用面落库,再把
//!   比对端 max_last_copied_ms 新的本机条目尾推回去(单侧对账即双向收敛;
//!   per-device 5s 冷却 + 单飞在 actor 内收口,多钩点并发触发幂等);
//! - **在线增量**([`broadcast_mutation`] + [`note_dirty`]):本机 store
//!   变更后(import/capture/confirm/delete 调用面归 T7/T8/T9/T10 接线)
//!   向池内活连接的在线对端发 clipboard_push(脏集按 id 记账,broadcast
//!   排干一次;载荷按 id 从 store 现读,含删除 id 的墓碑);推失败按
//!   [`PushFail`] 分派([`on_push_failed`]):旧端记跳过集,其余(连通但
//!   超时/被拒)**脏集回队**待下程广播重试——长命池内对端不靠连接事件
//!   收敛;
//! - **旧端跳过**:对端回「缺 body INTERNAL」形态(旧端不识剪切板变体,
//!   prost 未知变体落 body=None → 既有缺 body 臂,判定缝
//!   [`is_old_peer_form`])→ 记入本代际跳过集,增量推不再发(计数照记),
//!   直至下次对账成功清出([`on_peer_ready`] 的收尾缝)。
//!
//! 状态面:per-DaemonState 单份([`ClipboardSyncActor`],state.rs 持
//! Arc),簿记一把 std 锁(冷却/单飞/脏集/跳过集),计数走原子量(测试
//! 断言面,`Daemon::clipboard_sync_stats` 透出;生产零消费)。
//!
//! 尾推启发式的漏面(钉档):只推比对端 max 新的条目——本机**较旧**的独有
//! 条目(≤对端 max)漏推,由对端自己的对账 fetch 全量自愈;墓碑不随尾推
//! (fetch 已携带全量墓碑,且陈旧墓碑推回会在 store.delete 的无仲裁摘除
//! 面误删对端较新条目——该仲裁面本任务已在 store 边界收口,见 store 注)。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mtdss_proto::ctrl::{
    ctrl_request, ctrl_response, ClipboardBatch, ClipboardDigest, ClipboardFetch, ClipboardPush,
    CtrlRequest,
};
use prost::Message as _;

use crate::clipboard::{to_proto, ClipEntry};
use crate::ctrl::CtrlErr;
use crate::state::DaemonState;

/// 同一对端两次对账的最小间隔(冷却):连接风暴(warmer 重打/被动 accept
/// /浏览拨号多钩点)与双侧同拍触发下的去抖闸——同拍只跑一程,余触发静默。
const RECONCILE_COOLDOWN: Duration = Duration::from_secs(5);

/// fetch 流重组字节上限(协议错误闸):store 保险丝 32 MiB 的 2× 余量。
/// 超限 = 对端破约/不可信载荷,中止对账(内存有界,不吃满进程)——发起
/// 端先全量缓冲再切帧(线上契约:DataChunk 拼接 = `[u32 LE len][批]` 帧序
/// 列,泵拆帧不破批),缓冲面是唯一的无界风险点,在此收口。
const FETCH_REASSEMBLY_CAP: usize = 64 * 1024 * 1024;

/// 剪切板错误的两臂分类(增量推的错误处置面):旧端形态记跳过集,其余
/// debug 留痕(下一程对账自愈,不重试风暴)。
enum PushFail {
    /// 旧端「缺 body INTERNAL」形态:记跳过集,info 一条(预期形态,非错)。
    OldPeer(String),
    /// 其余:连通性/协议/对端拒——debug 一条,靠下一程对账自愈。
    Other(String),
}

/// per-DaemonState 同步 actor(见模块注)。锁内字段不跨 await(判定与
/// 标记同临界区收口);计数原子量免锁读。
pub(crate) struct ClipboardSyncActor {
    /// 冷却/单飞/脏集/跳过集簿记。
    inner: Mutex<ActorInner>,
    /// 对账发起计数(含被对端拒的程次;on_peer_ready 判定过闸即 +1,
    /// 测试断言「触发了几程」的面)。
    reconciles: AtomicU64,
    /// 增量推发送计数(broadcast 排干后逐对端 spawn 前 +1)。
    push_sends: AtomicU64,
    /// 增量推拦截面计数(跳过集命中即 +1,发送不发生)。
    push_skips: AtomicU64,
}

impl ClipboardSyncActor {
    /// 清某对端冷却(测试直驱缝专用:显式驱动须确定性生效——结算窗内
    /// 连接抖动会重布冷却,CI 慢机重连周期与 5s 冷却叠出首轮 CI 红;
    /// 单飞仍在途语义保留,生产钩点不走此面)。
    pub(crate) fn clear_cooldown(&self, device: &str) {
        self.inner.lock().unwrap().last_reconcile.remove(device);
    }
}

#[derive(Default)]
struct ActorInner {
    /// 对端 → 上次对账发起时刻(冷却窗基准)。
    last_reconcile: HashMap<String, Instant>,
    /// 对端 → 在途对账标记(单飞;spawn 任务收尾摘除)。
    in_flight: HashSet<String>,
    /// 待广播的 store 变更 id 集(条目 id 与墓碑 id 同域,按 id 记账)。
    dirty: HashSet<String>,
    /// 旧端跳过集(对账成功清出;成员的增量推被拦)。
    skip: HashSet<String>,
}

impl ClipboardSyncActor {
    pub(crate) fn new() -> Self {
        Self {
            inner: Mutex::new(ActorInner::default()),
            reconciles: AtomicU64::new(0),
            push_sends: AtomicU64::new(0),
            push_skips: AtomicU64::new(0),
        }
    }

    /// 计数快照(测试断言面后端)。
    pub(crate) fn counters(&self) -> (u64, u64, u64) {
        (
            self.reconciles.load(Ordering::Relaxed),
            self.push_sends.load(Ordering::Relaxed),
            self.push_skips.load(Ordering::Relaxed),
        )
    }

    /// 跳过集在册直读(测试断言面后端)。
    pub(crate) fn is_skipped(&self, device: &str) -> bool {
        self.inner.lock().unwrap().skip.contains(device)
    }
}

/// 一程对账的终态(收尾缝按臂分派;[From\<String>] 供 `?` 透传失败)。
enum ReconcileOutcome {
    /// 对账收口(digest 一致即止或全量同步完成):成功清跳过集。
    Done,
    /// 旧端止步(缺 body INTERNAL,跳过集已记):**保持**跳过集至下程
    /// 成功对账——收尾若按 Ok 清集会把本程刚记的跳过立即撤销。
    OldPeerMarked,
    /// 失败(debug 留痕;跳过集不动,连接事件是重试源)。
    Failed(String),
}

impl From<String> for ReconcileOutcome {
    fn from(e: String) -> Self {
        ReconcileOutcome::Failed(e)
    }
}

/// 连接即对账(连接建立钩点的统一入口,ctrl.rs 三处调用):per-device
/// 冷却 + 单飞过闸即 spawn reconcile 任务。闸判定与标记同 std 锁临界区,
/// 并发触发恰一程胜出(两程 on_peer_ready 快速连发 → 一程 reconcile);
/// 收尾摘单飞,Done 清跳过集(「直至下次对账重试」的出口),其余臂留
/// 痕不重试(连接事件是重试源,不空转)。
pub(crate) fn on_peer_ready(state: &Arc<DaemonState>, device: &str) {
    let actor = state.clipboard_sync();
    {
        let mut g = actor.inner.lock().unwrap();
        if g.in_flight.contains(device) {
            return; // 单飞:在途对账吞并发触发
        }
        if g.last_reconcile
            .get(device)
            .is_some_and(|t| t.elapsed() < RECONCILE_COOLDOWN)
        {
            return; // 冷却:同一对端 5s 内不重复对账
        }
        g.in_flight.insert(device.to_string());
        g.last_reconcile.insert(device.to_string(), Instant::now());
    }
    actor.reconciles.fetch_add(1, Ordering::Relaxed);
    let st = Arc::clone(state);
    let dev = device.to_string();
    tokio::spawn(async move {
        let outcome = reconcile(&st, &dev).await;
        let actor = st.clipboard_sync();
        let mut g = actor.inner.lock().unwrap();
        g.in_flight.remove(&dev);
        match outcome {
            ReconcileOutcome::Done => {
                if g.skip.remove(&dev) {
                    tracing::info!(device = %dev, "剪切板对账成功,解除旧端跳过");
                }
            }
            ReconcileOutcome::OldPeerMarked => {}
            ReconcileOutcome::Failed(err) => {
                tracing::debug!(device = %dev, err = %err, "剪切板对账未完成(下一连接事件重试)")
            }
        }
    });
}

/// 记一笔 store 变更进脏集(T7/T8/T9/T10 的调用面与本任务的测试缝共用;
/// id 域 = 条目 id,删除面的墓碑同 id 记账)。空表零开销。
pub(crate) fn note_dirty(state: &Arc<DaemonState>, ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    let actor = state.clipboard_sync();
    actor.inner.lock().unwrap().dirty.extend(ids.iter().cloned());
}

/// 在线增量广播(本机 store 变更后调;调用面归 T7/T8/T9/T10 接线):排干
/// 脏集(整集 take,原子无丢——排干后新变更入新集,下程广播覆盖),对
/// 池内活连接的每个在线对端 spawn 一程 clipboard_push(载荷按 id 从 store
/// 现读,含删除 id 的墓碑)。发送前查跳过集:命中即拦(计数照记,不发送
/// ——无重试风暴);发送失败按 [`PushFail`] 分类处置。无对端/无变更静默。
pub(crate) fn broadcast_mutation(state: &Arc<DaemonState>) {
    let ids: Vec<String> = {
        let actor = state.clipboard_sync();
        let mut g = actor.inner.lock().unwrap();
        std::mem::take(&mut g.dirty).into_iter().collect()
    };
    if ids.is_empty() {
        return;
    }
    for device in state.ctrl().pooled_online_peers() {
        let actor = state.clipboard_sync();
        {
            let g = actor.inner.lock().unwrap();
            if g.skip.contains(&device) {
                actor.push_skips.fetch_add(1, Ordering::Relaxed);
                continue; // 旧端跳过集:不发送(直至下次对账成功清出)
            }
        }
        actor.push_sends.fetch_add(1, Ordering::Relaxed);
        let st = Arc::clone(state);
        let dev = device.clone();
        let ids = ids.clone();
        tokio::spawn(async move {
            if let Err(fail) = push_ids_to(&st, &dev, &ids).await {
                on_push_failed(&st, &dev, &ids, fail);
            }
        });
    }
}

/// 增量推失败处置(广播 spawn 任务收尾;终审修两臂分派):
/// - OldPeer 臂([`PushFail::OldPeer`]):记跳过集(本代际不再推,对账
///   成功清出)——跳过集语义不变;
/// - Other 臂([`PushFail::Other`]):连通但超时/被拒——排干的 id **回填
///   脏集**,待下程广播(任一新 store 变更触发)重试。此前排干即弃,长
///   命池内对端只能等下一连接事件的对账兜底,可无限期滞后;回队后重发
///   幂等(upsert max-wins),脏集按 id 记账不增长,重试由事件驱动无风
///   暴。
fn on_push_failed(state: &Arc<DaemonState>, device: &str, ids: &[String], fail: PushFail) {
    match fail {
        PushFail::OldPeer(m) => {
            let actor = state.clipboard_sync();
            actor.inner.lock().unwrap().skip.insert(device.to_string());
            tracing::info!(device = %device, "对端为旧端(缺 body INTERNAL),记入跳过集,增量推停发: {m}");
        }
        PushFail::Other(m) => {
            let actor = state.clipboard_sync();
            actor.inner.lock().unwrap().dirty.extend(ids.iter().cloned());
            tracing::debug!(device = %device, err = %m, "剪切板增量推未达,脏集回队待下程广播");
        }
    }
}

/// 对账一程(单飞任务体内):digest 往返 → 一致即止;不一致 fetch 流式
/// 拉全量(重组 → serve 同一应用面逐批落库)→ 尾推比对端 max 新的本机
/// 条目(漏面见模块注)→ 孤儿缩略图清扫收口。每程恰一条 info 收尾
/// (一致/全量/旧端止步三形态)。
async fn reconcile(state: &Arc<DaemonState>, device: &str) -> ReconcileOutcome {
    let store = state.clipboard();
    // ① digest 往返(count/fold/max 同帧;一致性判定取 count+fold——
    //    max 是同一条目集的派生量,fold 相等则 max 必相等)
    let local = store.digest();
    let resp = match state
        .ctrl()
        .clipboard_request(state, device, digest_req())
        .await
    {
        Ok(r) => r,
        Err(e) => return ReconcileOutcome::Failed(format!("digest 往返失败: {}", e.rpc().1)),
    };
    if !resp.ok {
        if let Some(ctrl_response::Body::Error(e)) = resp.body.as_ref() {
            if is_old_peer_form(&e.code, &e.message) {
                // 旧端形态:记跳过集(增量推停发),本程 info 收尾;
                // OldPeerMarked 臂保集不清(收尾缝注)
                let actor = state.clipboard_sync();
                actor.inner.lock().unwrap().skip.insert(device.to_string());
                tracing::info!(device = %device, "对端为旧端(缺 body INTERNAL),记入跳过集,对账止步");
                return ReconcileOutcome::OldPeerMarked;
            }
            return ReconcileOutcome::Failed(format!("digest 被拒({}): {}", e.code, e.message));
        }
        return ReconcileOutcome::Failed(format!("digest 应答形态不符: {resp:?}"));
    }
    let peer = match resp.body {
        Some(ctrl_response::Body::ClipboardDigestResp(d)) => d,
        _ => return ReconcileOutcome::Failed(format!("digest 应答体不符: {resp:?}")),
    };
    if peer.count == local.count && peer.fold == local.fold {
        // 孤儿缩略图清扫(终审修 1a):**每程对账完成都扫**,一致早返臂
        // 照扫——此前只在 fetch 全量臂收口,fold 弃片的孤儿在 digest 相等
        // 的纯稳态(无差异触发全量)永远滞留;扫除幂等廉价(差集面,
        // store 注),OldPeerMarked/失败臂不扫(未到应用面,无新弃片)。
        let swept = store.sweep_orphan_thumbs();
        tracing::info!(
            device = %device,
            count = local.count,
            swept_thumbs = swept,
            "剪切板对账:digest 一致,无需同步"
        );
        return ReconcileOutcome::Done;
    }
    // ② fetch 流式拉全量(长度前缀帧序重组,契约见 FETCH_REASSEMBLY_CAP 注)
    let outcome = match state
        .ctrl()
        .clipboard_fetch_stream(state, device, fetch_req())
        .await
    {
        Ok(o) => o,
        Err(e) => return ReconcileOutcome::Failed(format!("fetch 发起失败: {}", e.rpc().1)),
    };
    let batches = match reassemble_batches(outcome).await {
        Ok(b) => b,
        Err(e) => return ReconcileOutcome::Failed(e),
    };
    // ③ 逐批经 serve 同一应用面落库(fold/压制/轮换/事件广播全在边界内;
    //    重复条目重放幂等,upsert false 不空写)
    let mut applied = 0usize;
    for b in batches {
        let resp = match crate::clipboard::serve::push_body(
            state,
            ClipboardPush {
                entries: b.entries,
                tombstones: b.tombstones,
            },
        )
        .await
        {
            Ok(r) => r,
            Err(e) => return ReconcileOutcome::Failed(format!("fetch 批应用失败: {e}")),
        };
        applied += resp.applied as usize;
    }
    // ④ 尾推:比对端 max 新的本机条目(≤HISTORY_KEEP,轮换帽已收敛;
    //    装配含缩略图 blob 读,阻塞池收口)
    let tail = {
        let store2 = Arc::clone(&store);
        let max_peer = peer.max_last_copied_ms;
        match tokio::task::spawn_blocking(move || build_tail_push(&store2, max_peer)).await {
            Ok(v) => v,
            Err(e) => return ReconcileOutcome::Failed(format!("尾推装配任务收尾失败: {e}")),
        }
    };
    let mut pushed = 0usize;
    if let Some(push) = tail {
        let resp = match state
            .ctrl()
            .clipboard_request(state, device, tail_req(push))
            .await
        {
            Ok(r) => r,
            Err(e) => return ReconcileOutcome::Failed(format!("尾推往返失败: {}", e.rpc().1)),
        };
        if !resp.ok {
            return ReconcileOutcome::Failed(format!("尾推被拒: {resp:?}"));
        }
        if let Some(ctrl_response::Body::ClipboardPushResp(r)) = resp.body.as_ref() {
            pushed = r.applied as usize;
        }
    }
    // ⑤ 孤儿缩略图清扫(每程对账完成收口,一致臂同扫见早返臂注;缓债②,
    //    store 注)
    let swept = store.sweep_orphan_thumbs();
    tracing::info!(
        device = %device,
        applied,
        pushed,
        swept_thumbs = swept,
        "剪切板对账完成(fetch 全量 + 尾推)"
    );
    ReconcileOutcome::Done
}

/// digest 请求速构。
fn digest_req() -> CtrlRequest {
    CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::ClipboardDigest(ClipboardDigest {})),
    }
}

/// fetch 请求速构。
fn fetch_req() -> CtrlRequest {
    CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::ClipboardFetch(ClipboardFetch {})),
    }
}

/// 尾推请求速构。
fn tail_req(push: ClipboardPush) -> CtrlRequest {
    CtrlRequest {
        version: mtdss_proto::CTRL_VERSION,
        body: Some(ctrl_request::Body::ClipboardPush(push)),
    }
}

/// 旧端「缺 body INTERNAL」形态判定(对端 CtrlError 原样面):旧端不识
/// 剪切板变体,prost 未知变体落 body=None → 既有「ctrl 请求缺 body」
/// INTERNAL 臂( Distribute 与版本无关——CTRL_VERSION 未随剪切板升版,
/// proto3 加变体互通面)。code INTERNAL + 文案点名缺 body 的合取,不放
/// 大到任意 INTERNAL(真实内部错误不误记跳过)。
fn is_old_peer_form(code: &str, message: &str) -> bool {
    code == "INTERNAL" && message.contains("缺 body")
}

/// fetch 流重组至批序(线上契约,评审 Ruling):收齐 DataChunk 拼接字节
/// 至 DataEnd(累计超 [`FETCH_REASSEMBLY_CAP`] 即协议错误中止;流中
/// CtrlError 帧以 Err 透传),再按 `[u32 LE len][ClipboardBatch]` 切帧逐
/// 批解码。全路径真 Result(无 assert——e2e 辅助的 panic 语义不进生产):
/// 前缀残缺/帧体越界/批不可解码 = 协议错误,中止对账。
async fn reassemble_batches(
    outcome: mtdss_core::transport::ctrl::CtrlStreamOutcome,
) -> Result<Vec<ClipboardBatch>, String> {
    let mut s = match outcome {
        mtdss_core::transport::ctrl::CtrlStreamOutcome::Stream(s) => s,
        mtdss_core::transport::ctrl::CtrlStreamOutcome::Frame(r) => {
            // 单帧臂:典型 = 对端拒(旧端缺 body INTERNAL / 未接线桩)。
            return match r.body {
                Some(ctrl_response::Body::Error(e)) => {
                    Err(format!("fetch 被拒({}): {}", e.code, e.message))
                }
                _ => Err(format!("fetch 应答非流式形态: {r:?}")),
            };
        }
    };
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(item) = s.next_chunk().await {
        match item {
            Ok(chunk) => {
                if bytes.len() + chunk.len() > FETCH_REASSEMBLY_CAP {
                    return Err(format!(
                        "fetch 流重组超限(>{FETCH_REASSEMBLY_CAP}B),对端破约,中止对账"
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            Err(e) => return Err(format!("fetch 流中失败({}): {}", e.code, e.message)),
        }
    }
    decode_frames(&bytes)
}

/// 长度前缀切帧解码(纯函数,单测钉协议错误三臂):空字节 = 良构空流
/// (空仓零帧);前缀残缺/帧体越界/批不可解码 = 协议错误。
fn decode_frames(bytes: &[u8]) -> Result<Vec<ClipboardBatch>, String> {
    let mut out = Vec::new();
    let mut rest: &[u8] = bytes;
    while !rest.is_empty() {
        if rest.len() < 4 {
            return Err(format!(
                "fetch 流帧长前缀残缺(剩 {}B,协议错误)",
                rest.len()
            ));
        }
        let len = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
        rest = &rest[4..];
        if len > rest.len() {
            return Err(format!(
                "fetch 流帧体残缺(需 {len}B 剩 {}B,协议错误)",
                rest.len()
            ));
        }
        let batch =
            ClipboardBatch::decode(&rest[..len]).map_err(|e| format!("fetch 批解码失败: {e}"))?;
        out.push(batch);
        rest = &rest[len..];
    }
    Ok(out)
}

/// 尾推装配(阻塞池内跑):本机条目中比对端 max_last_copied_ms **严格更
/// 新**者(独有/置顶翻新的并集子集;≤HISTORY_KEEP,轮换帽已收敛),全量
/// 载荷(缩略图/位图 DIB blob 现读,悬空引用 → 空字节与 serve 同口径)。
/// 无推面返回 None(零往返)。墓碑不随尾推(漏面见模块注)。
fn build_tail_push(store: &crate::clipboard::ClipboardStore, max_peer: u64) -> Option<ClipboardPush> {
    let tail: Vec<ClipEntry> = store
        .entries()
        .into_iter()
        .filter(|e| e.last_copied_ms > max_peer)
        .collect();
    if tail.is_empty() {
        return None;
    }
    let entries = tail
        .iter()
        .map(|e| {
            let jpegs: Vec<Vec<u8>> = e
                .thumbs
                .iter()
                .map(|r| store.thumb_bytes(r).unwrap_or_default())
                .collect();
            // 位图 DIB 同法现读(终审修;悬空 → 空字节,线上照发)
            let dib = store.entry_dib_bytes(e).unwrap_or_default();
            to_proto(e, &jpegs, &dib)
        })
        .collect();
    Some(ClipboardPush {
        entries,
        tombstones: Vec::new(),
    })
}

/// 增量推一程(广播 spawn 任务体内):按 id 从 store 现读载荷——在场 =
/// 条目全量(thumb/DIB blob 现读,阻塞池收口);不在场且墓碑在场 = 墓碑
/// (删除 id 的传播面);双缺(已被轮换退役)静默跳过。空载荷零往返。
async fn push_ids_to(
    state: &Arc<DaemonState>,
    device: &str,
    ids: &[String],
) -> Result<(), PushFail> {
    let store = state.clipboard();
    let ids = ids.to_vec();
    let push = {
        let store2 = Arc::clone(&store);
        let ids2 = ids.clone();
        tokio::task::spawn_blocking(move || {
            let mut entries = Vec::new();
            let mut tombs = Vec::new();
            let all_tombs = store2.tombstones();
            for id in &ids2 {
                if let Some(e) = store2.get(id) {
                    let jpegs: Vec<Vec<u8>> = e
                        .thumbs
                        .iter()
                        .map(|r| store2.thumb_bytes(r).unwrap_or_default())
                        .collect();
                    // 位图 DIB 同法现读(终审修;悬空 → 空字节,线上照发)
                    let dib = store2.entry_dib_bytes(&e).unwrap_or_default();
                    entries.push(to_proto(&e, &jpegs, &dib));
                } else if let Some(t) = all_tombs.iter().find(|t| &t.id == id) {
                    tombs.push(mtdss_proto::ctrl::ClipboardTombstone::from(t));
                }
                // 双缺:轮换已退役,载荷无从读起;对端下程对账按 fold 收敛
            }
            ClipboardPush {
                entries,
                tombstones: tombs,
            }
        })
        .await
        .map_err(|e| PushFail::Other(format!("push 装配任务收尾失败: {e}")))?
    };
    if push.entries.is_empty() && push.tombstones.is_empty() {
        return Ok(());
    }
    let resp = state
        .ctrl()
        .clipboard_request(state, device, tail_req(push))
        .await
        .map_err(classify_ctrl_err)?;
    if !resp.ok {
        if let Some(ctrl_response::Body::Error(e)) = resp.body.as_ref() {
            if is_old_peer_form(&e.code, &e.message) {
                return Err(PushFail::OldPeer(format!("{}: {}", e.code, e.message)));
            }
            return Err(PushFail::Other(format!("push 被拒({}): {}", e.code, e.message)));
        }
        return Err(PushFail::Other(format!("push 应答形态不符: {resp:?}")));
    }
    Ok(())
}

/// CtrlErr 的两臂分类(增量推错误处置面;CtrlErr 是连通性/超时面,旧端
/// 形态只在 CtrlError 单帧体里到达,此处恒 Other)。
fn classify_ctrl_err(e: CtrlErr) -> PushFail {
    PushFail::Other(format!("push 往返失败: {}", e.rpc().1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// 测试态(独立临时 home;capture.rs tests 同款装配面)。
    fn test_state(home: &Path) -> Arc<DaemonState> {
        let (events, _) = tokio::sync::broadcast::channel(16);
        #[cfg(windows)]
        let update = Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
        #[cfg(not(windows))]
        let update = ();
        Arc::new(
            DaemonState::load(
                home,
                home.join("inbox"),
                None,
                crate::inbox_dest::staging_dir(home),
                false,
                false,
                Default::default(),
                Default::default(),
                crate::ctrl::ctrl_default_tuning(),
                events,
                update,
            )
            .expect("测试态装配"),
        )
    }

    /// 推送失败处置面(终审修):Other 臂脏集回队——长命池内对端不靠下
    /// 一连接事件收敛,排干的 id 回填待任一新变更的下程广播重试(重发幂
    /// 等,事件驱动无风暴);OldPeer 臂记跳过集、脏集不动(跳过集语义不
    /// 变)。
    #[test]
    fn push_fail_other_requeues_dirty_old_peer_marks_skip() {
        let home = tempfile::tempdir().unwrap();
        let state = test_state(home.path());
        // Other:回队,不记跳过集
        on_push_failed(
            &state,
            "dev-x",
            &["a".to_string(), "b".to_string()],
            PushFail::Other("push 往返失败: 超时".to_string()),
        );
        {
            let actor = state.clipboard_sync();
            let g = actor.inner.lock().unwrap();
            assert!(
                g.dirty.contains("a") && g.dirty.contains("b"),
                "Other 必回队脏集: {:?}",
                g.dirty
            );
            assert!(!g.skip.contains("dev-x"), "Other 不得记跳过集");
        }
        // OldPeer:记跳过集,脏集不动(既有的 Other 回队不受扰)
        on_push_failed(
            &state,
            "dev-y",
            &["c".to_string()],
            PushFail::OldPeer("INTERNAL: ctrl 请求缺 body".to_string()),
        );
        {
            let actor = state.clipboard_sync();
            let g = actor.inner.lock().unwrap();
            assert!(g.skip.contains("dev-y"), "OldPeer 记跳过集");
            assert!(!g.dirty.contains("c"), "OldPeer 不回队(跳过集语义不变)");
            assert!(
                g.dirty.contains("a") && g.dirty.contains("b"),
                "既有回队不受扰: {:?}",
                g.dirty
            );
        }
    }

    /// 旧端形态判定合取面:INTERNAL + 缺 body 才是旧端;其余 INTERNAL
    /// (真实内部错误)与其它 code 不误判。
    #[test]
    fn old_peer_form_pinned() {
        assert!(is_old_peer_form("INTERNAL", "ctrl 请求缺 body"));
        assert!(is_old_peer_form("INTERNAL", "远端些微变体也认: ctrl 请求缺 body"));
        assert!(!is_old_peer_form("INTERNAL", "预览数据面未接线"), "真实 INTERNAL 不误判");
        assert!(!is_old_peer_form("NOT_FOUND", "ctrl 请求缺 body"), "非 INTERNAL 不误判");
        assert!(!is_old_peer_form("UNSUPPORTED_VERSION", "unsupported ctrl version"));
    }

    /// 长度前缀切帧解码(协议错误三臂 + 空流/单批/多批):空字节 = 良构
    /// 空流(空仓);合法帧序逐批解出;前缀残缺/帧体越界/坏批编码 = Err。
    #[test]
    fn decode_frames_validates_prefix_body_and_decode() {
        use mtdss_proto::ctrl::{ClipboardBatch, ClipboardEntry};
        // 空流:良构空仓(零帧)
        assert!(decode_frames(&[]).unwrap().is_empty());
        // 单批:合法编码入帧
        let batch = ClipboardBatch {
            entries: vec![ClipboardEntry {
                id: "x".into(),
                text: "hi".into(),
                ..Default::default()
            }],
            tombstones: Vec::new(),
        };
        let body = batch.encode_to_vec();
        let mut frame = (body.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&body);
        let out = decode_frames(&frame).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].entries[0].id, "x");
        // 多批:两帧拼接解码
        let mut two = frame.clone();
        two.extend_from_slice(&frame);
        assert_eq!(decode_frames(&two).unwrap().len(), 2);
        // 前缀残缺:3 字节尾巴
        assert!(decode_frames(&[1, 2, 3]).is_err());
        // 帧体越界:声明 100B 实给 5B
        let mut over = 100u32.to_le_bytes().to_vec();
        over.extend_from_slice(&body);
        assert!(decode_frames(&over).is_err());
        // 帧体不可解码(合法前缀 + 垃圾体)
        let mut junk = 4u32.to_le_bytes().to_vec();
        junk.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
        assert!(decode_frames(&junk).is_err());
    }

    /// 尾推选择:严格新于对端 max 者入选,平局/更早不推;空选 = None
    /// (零往返)。墓碑不随尾推。时标用现实值(TTL 误触,store 单测同款
    /// 纪律)。
    #[test]
    fn tail_push_selects_strictly_newer() {
        use crate::clipboard::{text_entry_id, ClipEntry};
        let dir = tempfile::tempdir().unwrap();
        let store = crate::clipboard::ClipboardStore::start(dir.path());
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
        store.upsert(&mk("a", 100));
        store.upsert(&mk("b", 200));
        // 对端 max=base+200:无严格更新者 → None
        assert!(build_tail_push(&store, base + 200).is_none());
        // 对端 max=base+199:恰 b 入选
        let push = build_tail_push(&store, base + 199).unwrap();
        assert_eq!(push.entries.len(), 1);
        assert_eq!(push.entries[0].id, text_entry_id("b"));
        assert!(push.tombstones.is_empty(), "墓碑不随尾推");
        // 对端 max=0(空仓对端):全量入选
        assert_eq!(build_tail_push(&store, 0).unwrap().entries.len(), 2);
    }
}
