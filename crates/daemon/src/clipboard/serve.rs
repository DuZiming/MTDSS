//! ctrl 响应端剪切板三臂(V4-2 T5)。
//!
//! [`handle_ctrl_request_reply`] 是 serve 面三臂(裸 serve_pooled 非_mux 臂、
//! mux TAG_CTRL、中继响应端裸 serve——V4-1 field 修复钉死的「第四处 serve
//! 面」)统一链头的分派缝:版本吻合的 `ClipboardDigest`/
//! `ClipboardFetch`/`ClipboardPush` 三变体就地消化(纯本店面:内存权威
//! 快照 + blob 落取,毫秒级,先于 preview 缝——预览的限流/源桥路由不为
//! 剪切板买单),返回 None 落 `preview::handle_ctrl_request_reply`(再落
//! 既有单帧分发,线上字节逐字节不变)。授权守卫缝对三组直通(无本机路径
//! 面,ctrl.rs 守卫臂),本模块不再过 guard。
//!
//! 三臂形态(spec §3,Task 1 proto 契约):
//! - **digest**(单帧):store digest 直取(count/fold/max_last_copied_ms,
//!   `clipboard::store::digest`);
//! - **push**(单帧):逐条应用——条目先把线上 thumbs(真实 JPEG 字节)
//!   与位图 DIB(终审修)落本地 blob([`put_thumb`]/[`put_dib`])拿引用
//!   再 `from_proto` 转**本地形态**
//!   (upsert 前必物化,条目绝不引用不存在的 blob),`store.upsert`
//!   (max-wins 折叠 + 墓碑压制 + 轮换三闸全在 store 边界内收口);墓碑
//!   `store.delete`(产物同步清);applied = 变更条数(无变更不计数);
//!   有变更即广播 IPC 事件 `event.clipboard_changed`{ids:[applied ids]}
//!   (Task 7 的 UI 消费先接线;payload 粒度归 sync 波细化)。整段应用
//!   在阻塞池收口(blob 写/退役清都是盘面,预览面 spawn_blocking 同款
//!   纪律);
//! - **fetch**(流式):快照 entries+tombstones 装 ClipboardBatch,批打包
//!   后以**长度前缀帧**入流(见 [`BATCH_TARGET_BYTES`] 与下注)。
//!   **线上契约(评审 Ruling,替代 T1 的「每 DataChunk 恰一批」)**:
//!   fetch 流的 DataChunk 拼接字节 = `[u32 LE len][ClipboardBatch]` 帧序
//!   列,发起端重组至 DataEnd 后按长度前缀切批解码——transport 泵把生产
//!   者超 `STREAM_CHUNK_CAP` 的缓冲拆成多个 DataChunk,拆帧不破批(拼接
//!   无损还原帧序列)。批打包目标 2 MiB;单条自身越界仍自成一批(上游
//!   捕获帽:文字 1 MiB + thumbs 4×64 KiB + meta ≈ 1.3 MiB,远低于
//!   16 MiB CtrlResponse 帧帽)。空快照零帧收尾(begin+end,空段零帧纪
//!   律,preview 缝同款口径)。thumbs 由 `store.thumb_bytes` 读出(悬空
//!   /退役引用 → 空字节,条目照常,UI 无封面)。
//!
//! 错误面:三臂无错误帧路径(digest 纯内存读;push 的 applied 恒有定义,
//! 0 = 全部被压制/无变更;fetch 的流中装配不可失败——纯数据面),仅
//! spawn_blocking 收尾异常以 INTERNAL 单帧回执(理论不可达防线)。

/// 批打包目标(累计编码;评审 Ruling 定值 2 MiB,spec §2 预算 4 MiB 内
/// 收敛):逐条打包至越界即止,末项回落下一批;**单条自身越界仍自成一批**
/// (评审否决了「拒收 >256KiB 条目」的 ingest 闸——那会把本地历史与同步
/// 历史劈叉,违 spec §4.1 完整历史互通,而 §2 允许 1 MiB 文字条目)。
/// 一帧 = `[u32 LE len][批编码]`,泵按 `STREAM_CHUNK_CAP` 拆帧不破批
/// (发起端重组后按长度前缀切批解码,见模块注)。
const BATCH_TARGET_BYTES: usize = 2 * 1024 * 1024;

/// fetch 生产端通道窗口(批数):批打包目标 2 MiB([`BATCH_TARGET_BYTES`],
/// 单条越界批可再大),4 批通道窗口 ≈ 8 MiB、单条越界批满窗的最坏在飞
/// ~10 MiB 量级——消费慢即经泵的 write_all 与 QUIC 流控逐级回压(T2 泵
/// 链同款)。
const BATCH_WINDOW: usize = 4;

use mtdss_core::transport::ctrl::{CtrlChunk, CtrlReply, CtrlStreamOut};
use mtdss_proto::ctrl::{ctrl_response, ClipboardBatch, CtrlRequest, CtrlResponse};
use prost::Message as _;
use std::sync::Arc;

use super::{from_proto, to_proto, ClipEntry, ClipboardStore};
use crate::state::DaemonState;

/// ctrl 请求的剪切板分派缝(serve 面三臂统一链头,模块注):剪切板三变
/// 体就地消化,其余(含版本不符)返回 None 落既有链。
pub(crate) async fn handle_ctrl_request_reply(
    state: &Arc<DaemonState>,
    req: CtrlRequest,
) -> Option<CtrlReply> {
    use mtdss_proto::ctrl::ctrl_request::Body as Req;
    // 版本闸:不符不接(preview 缝同纪律)——落既有链回
    // UNSUPPORTED_VERSION 单帧。
    if req.version != mtdss_proto::CTRL_VERSION {
        return None;
    }
    // 旧端形态注错(V4-2 T6 e2e 专用,生产恒 false):置位即三臂回
    // 「缺 body INTERNAL」单帧——旧端不识剪切板变体的线上形态(prost
    // 未知变体落 body None → 既有缺 body 臂),sync 跳过集的 e2e 断言面。
    if state.clipboard_old_peer_fault() {
        return Some(CtrlReply::Frame(crate::ctrl::err_response(
            "INTERNAL",
            "ctrl 请求缺 body".into(),
        )));
    }
    match req.body {
        Some(Req::ClipboardDigest(_)) => Some(CtrlReply::Frame(ok_frame(
            ctrl_response::Body::ClipboardDigestResp(digest_body(state)),
        ))),
        Some(Req::ClipboardPush(p)) => {
            Some(CtrlReply::Frame(match push_body(state, p).await {
                Ok(r) => ok_frame(ctrl_response::Body::ClipboardPushResp(r)),
                Err(msg) => crate::ctrl::err_response("INTERNAL", msg),
            }))
        }
        Some(Req::ClipboardFetch(_)) => Some(fetch_stream(state).await),
        _ => None, // 非剪切板变体:落 preview 缝 → 既有单帧分发
    }
}

/// ok 单帧(version 回本端,err_response 同款面)。
fn ok_frame(body: ctrl_response::Body) -> CtrlResponse {
    CtrlResponse {
        version: mtdss_proto::CTRL_VERSION,
        ok: true,
        body: Some(body),
    }
}

/// digest 臂(单帧体;serve 缝与 ctrl.rs 直驱遗留臂共用——同源,行为
/// 一致):store digest 直取,纯内存面。
pub(crate) fn digest_body(state: &Arc<DaemonState>) -> mtdss_proto::ctrl::ClipboardDigestResp {
    state.clipboard().digest()
}

/// push 臂(单帧体;消费面同 [`digest_body`]):条目 thumbs 物化(blob
/// 落盘拿引用)→ from_proto 转本地形态 → store.upsert;墓碑 store.delete
/// ——折叠/压制/轮换全在 store 边界内。applied = 变更条数;有变更即广播
/// `event.clipboard_changed`{ids}(ids = 全部 applied id,Task 7 细化)。
/// 整段应用在阻塞池收口(blob 写/退役清都是盘面);Err = 任务收尾异常
/// (INTERNAL 词,理论不可达防线)。
pub(crate) async fn push_body(
    state: &Arc<DaemonState>,
    p: mtdss_proto::ctrl::ClipboardPush,
) -> Result<mtdss_proto::ctrl::ClipboardPushResp, String> {
    let store = state.clipboard();
    let echo = state.clipboard_echo();
    let applied_ids = tokio::task::spawn_blocking(move || apply_batch(&store, &echo, p))
        .await
        .map_err(|join| format!("剪切板 push 任务收尾失败: {join}"))?;
    if !applied_ids.is_empty() {
        // 变更才广播(幂等重推/压制静默);广播失败无消费方,不拦应答。
        // 发射点单源化(T7):cmd::emit_changed 为唯一出口,api 臂同帧形。
        super::cmd::emit_changed(state, &applied_ids);
        // 自动同步收口(R1):远端推送应用 = 可写来源——引擎再判边沿与
        // 开关,翻 newest 且开关开时自动写系统剪切板(被动收件即刻可粘)。
        // 跨端回声抑制记账(R4):远端应用时刻起 3s 窗,窗内本机同 id
        // 捕获=远端桌面工具同步回声(clipwin 捕获臂查)。
        state.clipboard_echo().note_remote_applied(&applied_ids);
        super::autosync::note_store_change(
            state,
            super::autosync::ClipChangeOrigin::RemotePush,
            &applied_ids,
        );
    }
    let applied = u32::try_from(applied_ids.len()).unwrap_or(u32::MAX);
    Ok(mtdss_proto::ctrl::ClipboardPushResp { applied })
}

/// 批应用本体(阻塞池内跑):条目 thumbs 物化先行 → 本地形态 → upsert;
/// 墓碑 delete。返回 applied 条目的 id 序(条目/墓碑按载荷序混排)。
fn apply_batch(
    store: &ClipboardStore,
    echo: &std::sync::Arc<crate::clipboard::echo::ClipboardEcho>,
    p: mtdss_proto::ctrl::ClipboardPush,
) -> Vec<String> {
    let mut applied_ids = Vec::new();
    for entry in p.entries {
        // 物化先行:线上 thumbs 是真实 JPEG 字节,先落本地 blob 拿引用,
        // 再转本地形态——upsert 前必物化(条目绝不引用不存在的 blob)。
        // 单张落败不拦条目(引用悬空 = 取图 None,UI 无封面,store 注)。
        let refs: Vec<_> = entry.thumbs.iter().map(|jpeg| store.put_thumb(jpeg)).collect();
        // 位图 DIB 同法物化(终审修:线上字节 → blob 换引用;空字节 =
        // 对端引用悬空,不落,本地条目照常——写回/推线降级臂)。
        let dib_ref = (entry.is_image && !entry.image_dib.is_empty())
            .then(|| store.put_dib(&entry.image_dib));
        let mut local: ClipEntry = from_proto(entry, refs.clone(), dib_ref.clone());
        // 应用侧回声对采纳(R4b 归属双向抑制的另半边):本地 3s 内刚捕获
        // 过同 id 且归属相异 = 近同时双捕(向日葵转写比推送快,本地先建
        // 了转写条目)→ 采纳推送方归属(=真复制者)。时刻面取 max(壳序
        // 稳定——B 侧钟慢时推送 ts 偏老,直接采纳会把条目沉底)。
        if echo.is_recent_local_capture(&local.id) {
            if let Some(existing) = store.get(&local.id) {
                if existing.last_device != local.last_device {
                    // 时刻取 max 再 +1:fold_entry 严格大于才更新——恰等时
                    // 采纳会被 no-op 吞掉(applied=0,现场实锚);+1ms 使
                    // 采纳必然生效,壳序影响可忽略。
                    local.last_copied_ms = local.last_copied_ms.max(existing.last_copied_ms) + 1;
                    tracing::info!(
                        id = %local.id,
                        from = existing.last_device,
                        adopt = local.last_device,
                        "近同时双捕回声对:采纳推送方归属(时刻取 max)"
                    );
                }
            }
        }
        if store.upsert(&local) {
            applied_ids.push(local.id);
        } else {
            // 压制/无变更(upsert false:墓碑胜或时刻不更新)→ 本调用
            // 刚落的 blob(thumbs 与 DIB,终审修)必无人引用,即撤(孤儿
            // 稳态泄漏半边收口,评审修 4;put 恒换新名,撤的是本次新件,
            // 不伤已存条目的引用)。**余下半边为 store 级缓债**:upsert
            // true 但走 fold_entry 更新臂时,既有条目保留自己的旧 refs、
            // 本次新落 refs 被弃成孤儿——serve 侧无法区分「新插入」与「折
            // 叠弃 ref」,须 store 接口面(如 upsert 返回 refs 去留)承载,
            // 归 sync 波一并清(sweep_orphan_thumbs 差集面已收)。
            for r in &refs {
                store.remove_thumb(r);
            }
            if let Some(r) = &dib_ref {
                store.remove_dib(r);
            }
        }
    }
    for tomb in p.tombstones {
        let t: super::ClipTomb = tomb.into();
        if store.delete(&t) {
            applied_ids.push(t.id);
        }
    }
    applied_ids
}

/// fetch 臂(流式):快照(内存权威面克隆,store 确定性整形)→ 有界
/// 通道 + 生产任务(Sender 不出任务;泵亡即 send 败自收,preview 缝同款
/// 纪律)。
async fn fetch_stream(state: &Arc<DaemonState>) -> CtrlReply {
    let store = state.clipboard();
    let entries = store.entries();
    let tombs = store.tombstones();
    let (tx, rx) = tokio::sync::mpsc::channel::<CtrlChunk>(BATCH_WINDOW);
    tokio::spawn(produce_batches(store, entries, tombs, tx));
    CtrlReply::Stream(CtrlStreamOut { chunks: rx })
}

/// fetch 生产任务:逐批装配(缩略图 blob 读是盘面 → spawn_blocking 收口
/// ——一批一次阻塞调用,内存同时只驻一批)→ 通道,每批一帧
/// `[u32 LE len][批编码]`(批可越 STREAM_CHUNK_CAP,泵拆帧无损,线上契
/// 约见模块注)。空快照零帧即收(通道关 = begin+end;transport 空段零
/// 帧纪律,发起端见良构流即知空仓,preview 缝同款口径);泵亡即 return
/// (Sender 恒不出任务)。
async fn produce_batches(
    store: Arc<ClipboardStore>,
    entries: Vec<ClipEntry>,
    tombs: Vec<super::ClipTomb>,
    tx: tokio::sync::mpsc::Sender<CtrlChunk>,
) {
    // 空快照:零批收尾(begin+end 良构流;装配任务不空转)
    if entries.is_empty() && tombs.is_empty() {
        return;
    }
    // 快照 Arc 化(spawn_blocking 的 'static 面要求:装配闭包借切片不得
    // 借任务栈,克隆 Arc 持快照)
    let entries = Arc::new(entries);
    let tombs = Arc::new(tombs);
    let (mut ei, mut ti) = (0usize, 0usize);
    loop {
        // 一批一阻塞调用:装配含 thumbs blob 读(批 ≤256 KiB + 单条越帽
        // 例外,内存有界)
        let store2 = Arc::clone(&store);
        let entries2 = Arc::clone(&entries);
        let tombs2 = Arc::clone(&tombs);
        let (ei_at, ti_at) = (ei, ti);
        let built = tokio::task::spawn_blocking(move || {
            build_batch(&store2, &entries2[ei_at..], &tombs2[ti_at..])
        })
        .await;
        let (batch, used_e, used_t) = match built {
            Ok(v) => v,
            Err(join) => {
                // 装配任务收尾失败(理论不可达):CtrlError 帧收尾,不再
                // 有 DataEnd(transport 泵的中途失败契约)。
                let _ = tx
                    .send(Err(mtdss_core::transport::ctrl::CtrlStreamError {
                        code: "INTERNAL".into(),
                        message: format!("剪切板 fetch 装配任务收尾失败: {join}"),
                    }))
                    .await;
                return;
            }
        };
        // 长度前缀帧([u32 LE len][批编码]):泵拆帧无损,发起端重组后
        // 按前缀切批解码(线上契约见模块注)
        let body = batch.encode_to_vec();
        let mut frame = Vec::with_capacity(4 + body.len());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(&body);
        if tx.send(Ok(frame)).await.is_err() {
            return; // 泵亡:流已收,任务自收
        }
        ei += used_e;
        ti += used_t;
        // 游标耗尽(含空快照首批)即收尾:通道关 = 泵发 DataEnd
        if ei >= entries.len() && ti >= tombs.len() {
            return;
        }
    }
}

/// 装配一批(阻塞池内跑):条目先行(快照降序)、墓碑随行(升序);批
/// 累计编码越 [`BATCH_TARGET_BYTES`] 即止帽前最后一项回退到下一批(整批
/// encoded_len 精确面,不做逐项累加的包络估算)——单条自身越界时「剩余
/// 一项」守卫放行,自成一批。返回(批, 消费的条目数, 消费的墓碑数)。
/// 前提:至少一片剩余(produce_batches 对空快照提前收尾,不再进来)——
/// 有剩余即消费 ≥1,循环必终止。
fn build_batch(
    store: &ClipboardStore,
    entries: &[ClipEntry],
    tombs: &[super::ClipTomb],
) -> (ClipboardBatch, usize, usize) {
    let mut batch = ClipboardBatch::default();
    let (mut ei, mut ti) = (0usize, 0usize);
    // 条目先行
    while ei < entries.len() {
        let e = &entries[ei];
        let jpegs: Vec<Vec<u8>> = e
            .thumbs
            .iter()
            .map(|r| store.thumb_bytes(r).unwrap_or_default())
            .collect();
        // 位图 DIB 同法现读(终审修;悬空引用 → 空字节,条目照常)
        let dib = store.entry_dib_bytes(e).unwrap_or_default();
        let wire = to_proto(e, &jpegs, &dib);
        batch.entries.push(wire);
        let total = batch.entries.len() + batch.tombstones.len();
        if batch.encoded_len() > BATCH_TARGET_BYTES && total > 1 {
            // 越帽:本项弹回(下一批首项),既有批收口
            batch.entries.pop();
            return (batch, ei, ti);
        }
        ei += 1;
    }
    // 墓碑随行(纯标量小条目,帽逻辑同面)
    while ti < tombs.len() {
        let t: mtdss_proto::ctrl::ClipboardTombstone = (&tombs[ti]).into();
        batch.tombstones.push(t);
        let total = batch.entries.len() + batch.tombstones.len();
        if batch.encoded_len() > BATCH_TARGET_BYTES && total > 1 {
            batch.tombstones.pop();
            return (batch, ei, ti);
        }
        ti += 1;
    }
    (batch, ei, ti)
}
