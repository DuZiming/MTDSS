//! 捕获构建纯核心(V4-2 T8):系统剪切板内容 → 剪切板条目的预算收口面。
//!
//! 三个入口(语义 brief 钉死):
//! - [`build_text_entry`]:文字条目。超 [`TEXT_CAPTURE_CAP`] 拒收(恰 1 MiB
//!   收;字节面比较);chars = UTF-16 码元数(Windows 剪切板语义,非
//!   `chars().count()`);total_size = UTF-8 字节长。
//! - [`build_files_entry`]:文件条目本机源(CF_HDROP 路径表)。存在性过滤
//!   (metadata ok 且 is_file;**目录剔除**——CF_HDROP 可携文件夹,本波只
//!   收文件,文件夹复制留待后续任务),剔空 None;先按 path 排序规范化
//!   再截 [`FILES_PER_ENTRY_CAP`] 帽(id 稳定面,store 边界同口径);截断
//!   时 `truncated_total = Some(post-filter 真实总数)`;前 ≤
//!   [`THUMBS_PER_ENTRY`] 张图片类文件(扩展名表)生缩略图。
//! - [`remote_thumbs`]:in-Synshu 远端复制(Task 10 note_copy 接线)的对
//!   端缩略图拉取——镜像 preview 的 ThumbRequest 发起缝
//!   ([`CtrlPool::preview_thumb`](crate::ctrl::CtrlPool::preview_thumb)),
//!   图片类扩展名过滤后至多 4 路径,错误/空字节跳过该张(少于 4 张合法);
//!   纯传输面,零 store 写。
//!
//! ## 缩略图预算(by construction,不靠运气)
//!
//! 单张恒 ≤[`THUMB_MAX_BYTES`],收口在 [`budget_thumb`]/[`encode_budgeted`]:
//! - 帽内字节**原样过**(零重编,字节保真——对端/Shell 产物不劣化);
//! - 超帽:解码 → 预缩到 [`THUMB_WIDTH`] 宽内 → 质量步降重编码(q=85 起,
//!   每轮 −10,地板 40;q=40 仍超 → 0.75× 降采样后从 85 重启;尺寸地板
//!   16px,再不可压 = 弃该张 None)。每轮产出一检查一,循环必有界(尺寸
//!   严格递减),输出超帽的字节**不可能**离开本函数。
//!
//! ## 结构拆分裁定(本文件核心形态)
//!
//! 纯核心 [`build_files_entry_with_thumbs`] + 薄包装 [`build_files_entry`]:
//! 核心收 id/total_size/排序/缩略图预算/store 落 blob(注入 store,零
//! 文件系统/COM 触碰),测试以合成缩略图字节直驱;包装只做存在性过滤、
//! 元数据读取与本机缩略图生成。**拆分原因**:本机缩略图后端是平台缝——
//! Windows 走 Shell COM(`thumb_win::shell_thumbnail`,覆盖图片/视频/
//! PDF/HEIC),非 Windows 走 image 解码;COM 面不适合作单测断言(实机
//! 冒烟波覆盖,preview/thumb*.rs 既有 COM 行为测试同口径),核心的预算
//! 与 id 语义才是本任务的契约,必须可直驱。
//!
//! 依赖注:`image`(jpeg 编解码)本就全平台进 daemon 依赖图(非
//! Windows 是缩略图后端;Windows 侧 V4-2 起补 jpeg 特性——预算重编需要
//! 进程内 JPEG 解码,Shell 产物/远端字节超帽时收口,零 C 依赖)。
//! 缩略图刻意**不走** preview 的 thumb-tmp LRU 缓存:捕获是人手速事件,
//! 重生成廉价,缓存属预览浏览面的收益面。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::runtime::Handle;

use super::{
    files_entry_id, text_entry_id, ClipEntry, ClipFile, DibBlob, ThumbRef,
    FILES_PER_ENTRY_CAP, TEXT_CAPTURE_CAP, THUMB_MAX_BYTES, THUMB_WIDTH, THUMBS_PER_ENTRY,
};
use super::ClipboardStore;
use crate::state::DaemonState;

/// 文字条目构建(见模块注):超帽 None,其余字段按捕获语义落定
/// (origin/last_device 同源,时刻 = now_ms)。
/// 生产消费面 = clipwin(Windows 消息窗)+ `api::clipboard_capture_text`
/// (v4p2m 移动端前台捕获入库面,全平台)——v4p2m 起非 Windows 也有生产
/// 消费,原 `cfg_attr(not(windows), allow(dead_code))` 门摘除(漏消费
/// 照常显红,autosync 枚举门同款收口)。单测面恒用。
pub(crate) fn build_text_entry(device: &str, text: &str, now_ms: u64) -> Option<ClipEntry> {
    // 帽在字节面(严格大于才拒;恰 1 MiB 收)。String 恒合法 UTF-8,无
    // 半字符面;截断不拒收的口径下超限 = 事件整体不入条(brief 钉死 None)。
    if text.len() > TEXT_CAPTURE_CAP {
        return None;
    }
    Some(ClipEntry {
        id: text_entry_id(text),
        is_files: false,
        text: text.to_string(),
        // Windows 剪切板语义:UTF-16 码元计数(≠ chars().count();代理对
        // 计 2)。
        chars: text.encode_utf16().count() as u32,
        total_size: text.len() as u64,
        origin_device: device.to_string(),
        last_device: device.to_string(),
        last_copied_ms: now_ms,
        origin_ms: now_ms,
        ..Default::default()
    })
}

/// 文件条目构建本机源(薄包装;语义见模块注)。剔空 None。
pub(crate) fn build_files_entry(
    store: &Arc<ClipboardStore>,
    origin_device: &str,
    paths: &[PathBuf],
    now_ms: u64,
) -> Option<ClipEntry> {
    // 存在性过滤:metadata ok 且 is_file(目录剔除——CF_HDROP 可携文件夹,
    // 本波只收文件,见模块注;缺席/StatError 路径静默剔除)。
    let mut files: Vec<ClipFile> = Vec::new();
    for p in paths {
        let Ok(meta) = std::fs::metadata(p) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        files.push(ClipFile {
            path: p.to_string_lossy().into_owned(),
            name: p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size: meta.len(),
            mtime: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_millis()).ok())
                .unwrap_or(0),
        });
    }
    // 截断面按 post-filter 真实总数计(brief 钉死口径):排序规范化先行
    // (id 稳定面,store 边界同口径),剔空 None,再截帽。
    files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let total = files.len();
    if total == 0 {
        return None;
    }
    files.truncate(FILES_PER_ENTRY_CAP);
    // 同内容重捕去重(终审修 1b):id 在截帽后的规范化表上铸(与核心同
    // 口径——核心对已排序表再排序不变,id 恒等);store 已有同 id 条目且
    // 带 thumbs → 整表复用既有引用,缩略图生成与落 blob 全跳过。否则 fold
    // 同 id 折叠只翻 last_*,本次新落 refs 被弃 → 每次同内容重复制都孤儿
    // 一批 blob(spec §1#9 去重是核心流,泄漏随重复制次数线性增长)。
    // 无 thumbs 的既有条目照常走生成臂(此前生成失败的合法重试面)。
    let id = files_entry_id(origin_device, &files);
    if let Some(existing) = store.get(&id) {
        if !existing.thumbs.is_empty() {
            let mut e = existing;
            e.last_copied_ms = now_ms;
            e.origin_ms = now_ms;
            e.last_device = origin_device.to_string();
            // 截断可见面照常重算(同 id 同集合,值恒等;显式赋值防漂移)
            e.truncated_total = (total > FILES_PER_ENTRY_CAP)
                .then(|| u32::try_from(total).unwrap_or(u32::MAX));
            return Some(e);
        }
    }
    // 缩略图:前 ≤4 张图片类文件(截帽后的保留面)本机生成。
    let thumb_paths: Vec<PathBuf> = files.iter().map(|f| PathBuf::from(&f.path)).collect();
    let thumbs: Vec<Vec<u8>> = pick_thumb_paths(&thumb_paths)
        .iter()
        .filter_map(|p| local_thumb_jpeg(p))
        .collect();
    let mut e = build_files_entry_with_thumbs(store, origin_device, files, thumbs);
    // 截断可见面与时刻面归包装(核心签名无 now/总数入参,拆分裁定)。
    e.truncated_total = (total > FILES_PER_ENTRY_CAP)
        .then(|| u32::try_from(total).unwrap_or(u32::MAX));
    e.last_copied_ms = now_ms;
    e.origin_ms = now_ms;
    Some(e)
}

/// 文件条目构建纯核心(brief 拆分裁定):files_meta 取已截帽的 ≤64 条
/// (超帽真实总数与时刻面由调用方补——truncated_total 语义归包装),缩略
/// 图传任意来源的 JPEG 字节,预算收口在本核心(见模块注)。
pub(crate) fn build_files_entry_with_thumbs(
    store: &Arc<ClipboardStore>,
    origin_device: &str,
    mut files_meta: Vec<ClipFile>,
    thumbs: Vec<Vec<u8>>,
) -> ClipEntry {
    // id 稳定面:排序规范化先行(乱序载荷同 id;store upsert 再兜一道)。
    files_meta.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let total_size = files_meta.iter().map(|f| f.size).sum();
    // 缩略图:张数帽 + 逐张预算收口(by construction ≤ THUMB_MAX_BYTES;
    // 不可压/解不开的弃张)→ store 落 blob 换引用。
    let refs: Vec<ThumbRef> = thumbs
        .into_iter()
        .take(THUMBS_PER_ENTRY)
        .filter_map(budget_thumb)
        .map(|jpeg| store.put_thumb(&jpeg))
        .collect();
    ClipEntry {
        id: files_entry_id(origin_device, &files_meta),
        is_files: true,
        // 文字面恒空(文件条目无文字,model 注)
        text: String::new(),
        chars: 0,
        files: files_meta,
        thumbs: refs,
        total_size,
        origin_device: origin_device.to_string(),
        last_device: origin_device.to_string(),
        // 时刻面与截断面由调用方补(包装);直驱方(Task 10)同规。
        last_copied_ms: 0,
        origin_ms: 0,
        truncated_total: None,
        is_image: false,
        image_dib: None,
    }
}

/// R5 位图条目捕获帽:DIB 原始字节上限(4K 全屏 RGBA ≈ 32 MiB 超帽
/// 跳过;常规窗口截图/画图拷图 1-8 MiB 远在帽内)。同步批量熔断 32 MiB
/// 同量级,单条目不破面。
// 位图捕获岛(R5 起,T10 扩全量):生产消费面 = clipwin CF_DIB 臂 +
// clipx11/clipwayland PNG 归一臂 + clipmac(T10)同臂——三平台 lib 面
// 皆有消费者。
pub(crate) const IMAGE_DIB_CAP: usize = 24 * 1024 * 1024;

/// R5 位图条目装配(CF_DIB 捕获;纯函数 + store 落缩略/DIB blob(终审
/// 修:载荷住 blob,条目持引用),FFI 读字节归 clipwin)。DIB 前置 BM 头
/// 借 `image` 的 bmp 解码器出真图(24/32
/// bpp 未压缩/RLE 均解),缩略走既有 encode_budgeted 管线(≤64 KiB 恒
/// 收口);id=sha256(DIB) 同图幂等。解不开/超帽 = None(不入库,按
/// 「无可捕获」落空)。
pub(crate) fn build_image_entry(
    store: &std::sync::Arc<crate::clipboard::ClipboardStore>,
    origin_device: &str,
    dib: Vec<u8>,
    now_ms: u64,
) -> Option<crate::clipboard::ClipEntry> {
    if dib.len() < 40 || dib.len() > IMAGE_DIB_CAP {
        return None;
    }
    // R2 实机修:先过规范式(恒 RGBA32)——Windows 应用 CF_DIB 任意形态
    // 与 Linux/mac 归一形态对同图字节不同,id=sha256(DIB) 逐跳漂移成
    // 跨端乒乓循环(见 clip_parse::canonical_dib 注)。规范式后同图同
    // 字节同 id,回声抑制(同 id)重新生效;幂等(Linux/mac 已是规范式,
    // 再过一次不变)。解不开 = None 语义不动。
    let dib = crate::clipboard::clip_parse::canonical_dib(&dib)?;
    // BMP 合成:BM 头 + 大小 + 保留 0 + 像素偏移 54(40 头 + 14 文件头,
    // 无调色板形——现代 24/32bpp 主流;带调色板的 8bpp DIB 偏移在头内
    // 而文件头不可得,该形态解不开按 None,诚实落空)。
    let mut bmp = Vec::with_capacity(dib.len() + 14);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((dib.len() + 14) as u32).to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&54u32.to_le_bytes());
    bmp.extend_from_slice(&dib);
    let img = image::load_from_memory(&bmp).ok()?;
    let thumb = encode_budgeted_within(
        img.thumbnail(IMAGE_RENDER_WIDTH, u32::MAX),
        IMAGE_RENDER_MAX_BYTES,
    )?;
    let tref = store.put_thumb(&thumb);
    // 终审修:DIB 载荷住 blob(与缩略图同纪律),条目只持引用——内联
    // 单截图 ~15MiB 会把镜像撑爆 32MiB 保险丝。
    let dref = store.put_dib(&dib);
    let total = dib.len() as u64;
    Some(crate::clipboard::ClipEntry {
        id: crate::clipboard::image_entry_id(&dib),
        is_files: false,
        is_image: true,
        image_dib: Some(DibBlob::Ref(dref)),
        text: String::new(),
        chars: 0,
        files: Vec::new(),
        thumbs: vec![tref],
        total_size: total,
        origin_device: origin_device.to_string(),
        last_device: origin_device.to_string(),
        last_copied_ms: now_ms,
        origin_ms: now_ms,
        truncated_total: None,
    })
}

/// 远端缩略图拉取(Task 10 note_copy 臂接线;见模块注):**图片类扩展
/// 名过滤后**取输入序前 [`THUMBS_PER_ENTRY`] 路(本机臂 [`pick_thumb_paths`]
/// 同一来源同语义——T8 评审携带修复,T10 落地:此前无过滤直取前 4,文本
/// 等非图路径会占满请求名额)逐张走 ThumbRequest;错误/空字节跳过。预算
/// 不在此(核心收口)。
pub(crate) async fn remote_thumbs(
    state: &Arc<DaemonState>,
    device: &str,
    paths: &[PathBuf],
) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for p in pick_thumb_paths(paths) {
        // mtime/size 恒 0 =「不可得」proto 口径(路径表入参无元数据;源端
        // thumb 应答不做声明 size 核对,键面一致性归 0 值稳定键)。
        let req = mtdss_proto::ctrl::ThumbRequest {
            path: p.to_string_lossy().into_owned(),
            mtime: 0,
            size: 0,
            width: THUMB_WIDTH,
        };
        match state.ctrl().preview_thumb(state, device, req).await {
            Ok(r) if !r.jpeg.is_empty() => out.push(r.jpeg),
            // 空字节 = 源端提不出缩略图(降级面);错误 = 对端离线/旧端不
            // 识变体——均跳过该张(fewer than 4 合法)。
            Ok(_) => {}
            Err(err) => {
                tracing::debug!(?err, device, "远端缩略图拉取失败,跳过该张");
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 捕获提交管线(V4-3 T8 起 clipwin/clipx11 两平台层共用;T10 mac 层同缝)
// ---------------------------------------------------------------------------

/// 捕获提交(平台层读系统剪切板产得条目后的共享尾段;clipwin
/// `capture_and_notify` 原语义抽出):跨端回声抑制(远端应用 3s 窗内同
/// id = 远端桌面工具转写,跳过 upsert 入库不翻归属)→ store.upsert(hash
/// 去重/max-wins)→ 本地捕获记账(R4b 双向抑制)→ 变更才通知四连。
/// 返回条目 id(抑制面亦回 id 供调试,不计变更通知)。消费面 =
/// clipwin/clipx11/clipwayland/clipmac 三平台层(V4-3 T10 起全量)。
pub(crate) fn capture_commit(
    state: &Arc<DaemonState>,
    rt: &Handle,
    entry: ClipEntry,
) -> Option<String> {
    let store = state.clipboard();
    // 跨端回声抑制(R4,用户钦定 3s)
    if state.clipboard_echo().is_remote_echo(&entry.id) {
        tracing::debug!(id = %entry.id, "捕获与远端应用同窗同 id,按同步回声跳过(归属不翻)");
        return Some(entry.id);
    }
    let changed = store.upsert(&entry);
    // 本地捕获记账(R4b 归属双向抑制:应用侧采纳的原料)
    state
        .clipboard_echo()
        .note_local_captured(std::slice::from_ref(&entry.id));
    if changed {
        notify_changed(rt, state, &entry.id);
    }
    Some(entry.id)
}

/// 变更通知四连(api::clip_notify_changed 同形:note_dirty →
/// broadcast_mutation → emit_changed → autosync 入账)在 **daemon 运行
/// 时**上排程——平台泵线程无 tokio 上下文,broadcast_mutation 内部
/// tokio::spawn 会 panic,必须经 Handle::spawn 投回。upsert 已在泵线程
/// 同步完成,排程任务只做通知面;来源标 `LocalCapture`(autosync 豁免
/// 臂:内容刚从系统剪切板读出,自动同步不回写,只入账 newest)。daemon
/// 收尾瞬窗内运行时已拆台时 spawn 会 panic,catch_unwind 吞掉留痕(不让
/// 泵线程带 panic 溅 stderr;变更已落 store,丢的只是一次通知)。
pub(crate) fn notify_changed(rt: &Handle, state: &Arc<DaemonState>, id: &str) {
    let st = Arc::clone(state);
    let id = id.to_string();
    let scheduled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rt.spawn(async move {
            let ids = [id];
            crate::clipboard::sync::note_dirty(&st, &ids);
            crate::clipboard::sync::broadcast_mutation(&st);
            crate::clipboard::cmd::emit_changed(&st, &ids);
            crate::clipboard::autosync::note_store_change(
                &st,
                crate::clipboard::autosync::ClipChangeOrigin::LocalCapture,
                &ids,
            );
        });
    }));
    if scheduled.is_err() {
        tracing::debug!("剪切板变更通知排程失败(运行时已收口)");
    }
}

/// 本机时钟(Unix 毫秒;时钟回拨退 0。api::clipboard_now_ms 同款口径,
/// 平台泵层共用的小工具)。
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 图片类路径挑选(扩展名表;输入序前 [`THUMBS_PER_ENTRY`] 张)。
fn pick_thumb_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|p| is_image_ext(p))
        .take(THUMBS_PER_ENTRY)
        .cloned()
        .collect()
}

/// 图片类扩展名判定(brief 钉死词表;大小写不敏感)。
fn is_image_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "tiff")
    )
}

/// 本机源缩略图生成(平台缝,见模块注):None = 无后端/提不出缩略图。
/// Windows 臂与 preview 同源后端(Shell COM,覆盖图片/视频/PDF/HEIC;
/// SIIGBF_THUMBNAILONLY 提不出如实失败),产物 q90 JPEG → 字节面预算。
#[cfg(windows)]
fn local_thumb_jpeg(path: &Path) -> Option<Vec<u8>> {
    budget_thumb(crate::preview::thumb_win::shell_thumbnail(path, THUMB_WIDTH)?)
}

/// 本机源缩略图生成(非 Windows:image 解码臂,preview/thumb.rs
/// image_thumb 同口径:扩展名预筛 + 解码 + 预缩)→ 像素面预算。
#[cfg(not(windows))]
fn local_thumb_jpeg(path: &Path) -> Option<Vec<u8>> {
    let img = image::ImageReader::open(path).ok()?.decode().ok()?;
    encode_budgeted(img.thumbnail(THUMB_WIDTH, u32::MAX))
}

/// 字节面预算收口(见模块注):帽内原样过;超帽解码重编。
fn budget_thumb(bytes: Vec<u8>) -> Option<Vec<u8>> {
    if bytes.len() <= THUMB_MAX_BYTES {
        return Some(bytes);
    }
    let img = image::load_from_memory(&bytes).ok()?;
    encode_budgeted(img.thumbnail(THUMB_WIDTH, u32::MAX))
}

/// R5 位图条目渲染面:宽帽与字节预算(文件缩略 256px/64KiB 是 64px 格
/// 的倍率面;位图卡居中渲染 ~500px+,256px 源被拉伸 = 「模糊」根因)。
/// 1280 宽 + 384KiB 在卡面观感与同步体量间取衡(走同一 thumbs 通道,
/// proto 帽注释随改)。
pub(crate) const IMAGE_RENDER_WIDTH: u32 = 1280;
pub(crate) const IMAGE_RENDER_MAX_BYTES: usize = 384 * 1024;

/// 像素面预算编码(见模块注):质量步降 + 0.75× 降采样重试。恒 ≤ 帽
/// (逐轮产出一检查一;尺寸地板 16px,再不可压 = 弃张 None)。
fn encode_budgeted(img: image::DynamicImage) -> Option<Vec<u8>> {
    encode_budgeted_within(img, THUMB_MAX_BYTES)
}

/// [`encode_budgeted`] 的参数化体(预算注入;位图渲染面用大预算档)。
fn encode_budgeted_within(img: image::DynamicImage, max_bytes: usize) -> Option<Vec<u8>> {
    let mut img = img;
    let mut q: u8 = 85;
    loop {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), q)
            .encode_image(&img)
            .ok()?;
        if out.len() <= max_bytes {
            return Some(out);
        }
        if q > 40 {
            q = 40.max(q.saturating_sub(10));
            continue;
        }
        // q=40 仍超:0.75× 降采样,质量重启 85;地板 16px 以下放弃。
        let (w, h) = (img.width(), img.height());
        if w <= 16 || h <= 16 {
            return None;
        }
        img = img.resize(w * 3 / 4, h * 3 / 4, image::imageops::FilterType::Triangle);
        q = 85;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R5:合成 24bpp BI_RGB DIB(4x2,底上行序)→ build_image_entry 出
    /// 条目(id=sha256 幂等、thumb ≤ 帽、kind 面、total=DIB 长);同字节
    /// 再建 = 同 id;超帽/畸形 = None。
    #[test]
    fn image_entry_builds_from_synthetic_dib() {
        let home = tempfile::tempdir().unwrap();
        let store = crate::clipboard::ClipboardStore::start(home.path());
        // BITMAPINFOHEADER(40) + 2 行 × stride 16(4px×3B → 4B 对齐)
        let (w, h) = (4u32, 2u32);
        let stride = (w as usize * 3).div_ceil(4) * 4;
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
        dib.extend_from_slice(&(w as i32).to_le_bytes());
        dib.extend_from_slice(&(h as i32).to_le_bytes()); // 正 = 底上行序
        dib.extend_from_slice(&1u16.to_le_bytes()); // planes
        dib.extend_from_slice(&24u16.to_le_bytes()); // bpp
        dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib.extend_from_slice(&((stride * h as usize) as u32).to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]); // 分辨率/色彩数/重要色(恒 0)
        for row in 0..h as usize {
            for col in 0..w as usize {
                // 底上行序:首字节行 = 图底行
                let (r, g, b) = (row * 80, col * 60, 128);
                dib.extend_from_slice(&[b as u8, g as u8, r as u8]);
            }
            // 4px×3B = 12B 恰 4 对齐,零行垫(旧夹具多写 1 垫字节,与
            // biSizeImage=24 矛盾,解码器步长歧义,R2 规范式化后显红)
        }
        let e1 = build_image_entry(&store, "dev-a", dib.clone(), 42).expect("合成 DIB 必出条目");
        assert!(e1.is_image && !e1.is_files);
        // R2 实机修:入库存的是**规范式 DIB**(恒 RGBA32)——id/载荷/total
        // 都按规范式计(同像素跨平台同字节,回声抑制同 id 生效)。
        let canon = crate::clipboard::clip_parse::canonical_dib(&dib).expect("合成 DIB 必可规范化");
        assert_eq!(e1.id, crate::clipboard::image_entry_id(&canon), "id=sha256(规范式 DIB)");
        assert_eq!(e1.total_size, canon.len() as u64);
        assert_eq!(e1.thumbs.len(), 1, "渲染缩略图恰一张");
        // 终审修:DIB 载荷住 blob(引用形态),写回取面读回同字节
        assert!(
            matches!(&e1.image_dib, Some(DibBlob::Ref(_))),
            "DIB 须引用形态: {:?}",
            e1.image_dib
        );
        assert_eq!(store.entry_dib_bytes(&e1).unwrap(), canon, "blob 字节保真(规范式)");
        let e2 = build_image_entry(&store, "dev-b", dib.clone(), 99).expect("再建");
        assert_eq!(e1.id, e2.id, "同字节幂等同 id");
        // **R2 跨平台同图同 id 钉面**:同像素经 PNG 路径(Linux/mac 捕获
        // 形态)与 24bpp DIB 路径(Windows 应用形态)产出**同 id**——
        // 实机「29 条同图两 origin 交替循环」的根修判据。
        let mut rgba = image::RgbaImage::new(w, h);
        for row in 0..h as usize {
            for col in 0..w as usize {
                // 合成 DIB = 底上行序(正高):文件首行 = 图底行——PNG 侧
                // 按图像坐标翻转 y 对齐同一张图(否则镜像图,断言假红)。
                let (r, g, b) = (row * 80, col * 60, 128);
                rgba.put_pixel(
                    col as u32,
                    (h as usize - 1 - row) as u32,
                    image::Rgba([r as u8, g as u8, b as u8, 255]),
                );
            }
        }
        let mut png_bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut png_bytes, image::ImageFormat::Png)
            .unwrap();
        let png_dib = crate::clipboard::clip_parse::png_to_dib(&png_bytes.into_inner())
            .expect("PNG 必可归一");
        let e3 = build_image_entry(&store, "dev-c", png_dib, 7).expect("PNG 路径必出条目");
        assert_eq!(
            store.entry_dib_bytes(&e1).unwrap(),
            store.entry_dib_bytes(&e3).unwrap(),
            "跨形态同像素必须同规范式字节(循环根修)"
        );
        assert_eq!(e1.id, e3.id, "跨形态同像素必须同 id(循环根修)");
        // 超帽:None(不放大为错误)
        let mut big = dib.clone();
        big.resize(IMAGE_DIB_CAP + 1, 0);
        assert!(build_image_entry(&store, "dev-a", big, 1).is_none(), "超帽落空");
        // 畸形(短头):None
        assert!(build_image_entry(&store, "dev-a", vec![1u8; 8], 1).is_none());
    }

    use std::sync::Arc;

    /// 测试 store(临时 home)。
    fn test_store() -> (tempfile::TempDir, Arc<ClipboardStore>) {
        let dir = tempfile::tempdir().unwrap();
        let store = ClipboardStore::start(dir.path());
        (dir, store)
    }

    /// 合成小 JPEG(8×8 纯色 q85;恒 ≤ 帽,直过预算面)。
    fn tiny_jpeg() -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            8,
            8,
            image::Rgb([10, 200, 30]),
        ));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 85)
            .encode_image(&img)
            .expect("小图现编");
        assert!(out.len() <= THUMB_MAX_BYTES, "夹具应帽内: {}", out.len());
        out
    }

    /// 合成高熵大 JPEG(512×512 伪噪声 q100;恒超帽——预算步降面的输入)。
    fn big_noise_jpeg() -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(512, 512, |x, y| {
            // 确定性伪噪声(逐像素哈希;JPEG 最坏输入)
            let v = (x.wrapping_mul(73_856_093).wrapping_mul(31) ^ y.wrapping_mul(19_349_663)) as u8;
            image::Rgb([v, v.rotate_left(3), !v])
        }));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 100)
            .encode_image(&img)
            .expect("噪声大图现编");
        assert!(out.len() > THUMB_MAX_BYTES, "夹具必须超帽: {}", out.len());
        out
    }

    /// 造临时真实文件,返回路径(内容 n 字节,便于 size 断言)。
    fn tmp_file(dir: &Path, name: &str, bytes: usize) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, vec![b'a'; bytes]).expect("夹具建文件");
        p
    }

    // ---------- ① 文字帽(brief Step 1①:恰 1 MiB 收、1 MiB+1 丢) ----------

    #[test]
    fn text_exact_cap_passes_and_over_rejected() {
        let exact = "a".repeat(TEXT_CAPTURE_CAP);
        let e = build_text_entry("dev-a", &exact, 42).expect("恰 1 MiB 必收");
        assert_eq!(e.total_size as usize, TEXT_CAPTURE_CAP, "total_size = UTF-8 字节");
        assert_eq!(e.chars as usize, TEXT_CAPTURE_CAP, "ASCII: UTF-16 码元 = 字节");
        assert_eq!(e.id, text_entry_id(&exact));
        assert_eq!(e.text, exact);
        assert!(!e.is_files);
        assert_eq!(e.origin_device, "dev-a");
        assert_eq!(e.last_device, "dev-a", "捕获即最后复制者");
        assert_eq!(e.last_copied_ms, 42);
        assert_eq!(e.origin_ms, 42);
        assert_eq!(e.truncated_total, None, "文字条目无截断面");

        let over = "a".repeat(TEXT_CAPTURE_CAP + 1);
        assert!(build_text_entry("dev-a", &over, 42).is_none(), "1 MiB+1 必丢");

        // 多字节边界:349525×3 + 1 = 1048576 = 恰帽(尾接 ASCII 补齐边界)
        let cjk = "\u{6587}".repeat(349_525); // 「文」3 字节
        let exact_mb = format!("{cjk}a");
        assert_eq!(exact_mb.len(), TEXT_CAPTURE_CAP);
        let e = build_text_entry("dev-a", &exact_mb, 1).expect("多字节恰帽必收");
        assert_eq!(e.chars as usize, 349_525 + 1, "BMP 汉字 = 1 个 UTF-16 码元");
        let over_mb = format!("{exact_mb}a");
        assert_eq!(over_mb.len(), TEXT_CAPTURE_CAP + 1);
        assert!(build_text_entry("dev-a", &over_mb, 1).is_none(), "帽比较在字节面");
    }

    /// chars = UTF-16 码元(Windows 剪切板语义):emoji = 代理对 2 码元
    /// (`chars().count()` 是 1——本断言钉死两者区分)。
    #[test]
    fn text_chars_are_utf16_units() {
        let s = "a\u{1F600}\u{6587}"; // a + 😀(代理对)+ 文
        assert_eq!(s.chars().count(), 3);
        let e = build_text_entry("dev-a", s, 1).expect("小文必收");
        assert_eq!(e.chars, 4, "UTF-16 码元:1 + 2(代理对)+ 1");
        assert_eq!(e.total_size, 8, "UTF-8 字节:1 + 4 + 3");
    }

    // ---------- ② 文件帽/过滤(brief Step 1②/④) ----------

    #[test]
    fn files_filtering_dirs_missing_and_truncation() {
        let (dir, store) = test_store();
        // 65 真实文件 + 1 目录 + 1 不存在路径
        let mut paths: Vec<PathBuf> = (0..65)
            .map(|i| tmp_file(dir.path(), &format!("f{i:02}.txt"), 10))
            .collect();
        let subdir = dir.path().join("子目录");
        std::fs::create_dir_all(&subdir).unwrap();
        paths.push(subdir);
        paths.push(dir.path().join("不存在的文件.txt"));

        let e = build_files_entry(&store, "dev-a", &paths, 42).expect("65 真实文件在场");
        assert_eq!(e.files.len(), FILES_PER_ENTRY_CAP, "截到帽 64");
        assert_eq!(
            e.truncated_total,
            Some(65),
            "truncated_total = post-filter 真实总数(目录/缺席不计)"
        );
        // 排序规范化 + 目录/缺席剔除
        let names: Vec<&str> = e.files.iter().map(|f| f.name.as_str()).collect();
        assert!(names.iter().all(|n| n.ends_with(".txt")), "目录剔除: {names:?}");
        let mut sorted = e.files.clone();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(e.files, sorted, "files 已按 path 规范化排序");
        assert_eq!(e.total_size, 640, "total_size = 64×10 字节");

        // 恰 64 真实 → 不截断(None)
        let paths64: Vec<PathBuf> = paths.iter().take(64).cloned().collect();
        let e = build_files_entry(&store, "dev-a", &paths64, 42).expect("64 文件在场");
        assert_eq!(e.files.len(), 64);
        assert_eq!(e.truncated_total, None, "恰帽不截断");

        // 64 真实 + 1 缺席 → post-filter 64 = 不截断(None)
        let mut mix = paths64.clone();
        mix.push(dir.path().join("缺席.txt"));
        let e = build_files_entry(&store, "dev-a", &mix, 42).expect("仍 64 在场");
        assert_eq!(e.files.len(), 64);
        assert_eq!(e.truncated_total, None, "截断面按 post-filter 计,缺席不触发");

        // 全缺席 / 空表 → None
        let ghosts = vec![dir.path().join("幽灵1"), dir.path().join("幽灵2")];
        assert!(build_files_entry(&store, "dev-a", &ghosts, 42).is_none(), "剔空 None");
        assert!(build_files_entry(&store, "dev-a", &[], 42).is_none(), "空表 None");
    }

    /// 元数据面:name = file_name(lossy)、size = 实字节、mtime 毫秒 > 0
    /// (刚写盘的真实文件)。origin/last 字段按捕获语义落定。
    #[test]
    fn files_metadata_fields_and_capture_fields() {
        let (dir, store) = test_store();
        let p = tmp_file(dir.path(), "报告 最终版.txt", 123);
        let e = build_files_entry(&store, "dev-b", std::slice::from_ref(&p), 99).expect("在场");
        assert_eq!(e.files.len(), 1);
        let f = &e.files[0];
        assert_eq!(f.name, "报告 最终版.txt");
        assert_eq!(f.size, 123);
        assert!(f.mtime > 0, "刚写盘文件 mtime 可得: {}", f.mtime);
        assert_eq!(e.origin_device, "dev-b");
        assert_eq!(e.last_device, "dev-b");
        assert_eq!(e.last_copied_ms, 99);
        assert_eq!(e.origin_ms, 99);
        assert!(e.is_files);
    }

    /// ④ id 稳定(brief Step 1④):同集不同序输入 → 同 id(排序规范化
    /// 先于 id 计算);异集异 id。
    #[test]
    fn files_id_stable_under_reordering() {
        let (dir, store) = test_store();
        let a = tmp_file(dir.path(), "a.txt", 1);
        let b = tmp_file(dir.path(), "b.txt", 2);
        let c = tmp_file(dir.path(), "c.txt", 3);
        let e1 = build_files_entry(&store, "dev-a", &[a.clone(), b.clone(), c.clone()], 1)
            .expect("在场");
        let e2 = build_files_entry(&store, "dev-a", &[c, a.clone(), b], 1).expect("在场");
        assert_eq!(e1.id, e2.id, "乱序输入排序规范化后同 id");
        assert_eq!(e1.files, e2.files, "文件表逐项一致(含排序)");
        // 异集(少一份)异 id
        let e3 = build_files_entry(&store, "dev-a", &[a], 1).expect("在场");
        assert_ne!(e1.id, e3.id, "集合变化必须换 id");
    }

    // ---------- ③ 缩略图预算(brief Step 1③) ----------

    /// 扩展名判定矩阵(brief 词表;大小写不敏感;非图片/无扩展名 false)。
    #[test]
    fn image_ext_matrix() {
        for yes in [
            "a.jpg", "a.jpeg", "a.PNG", "x.GIF", "b.webp", "b.bmp", "照片.heic", "t.TIFF",
        ] {
            assert!(is_image_ext(Path::new(yes)), "{yes} 应判图片");
        }
        for no in ["a.txt", "a.jpgx", "noext", "a.", "a.tar.gz"] {
            assert!(!is_image_ext(Path::new(no)), "{no} 不应判图片");
        }
    }

    /// 挑选面:输入序前 4 张图片类;非图片不产(空)。
    #[test]
    fn pick_thumb_paths_caps_at_four_and_skips_non_image() {
        let mk = |n: &str| PathBuf::from(n);
        let paths = vec![
            mk("1.txt"),
            mk("2.jpg"),
            mk("3.png"),
            mk("4.jpeg"),
            mk("5.webp"),
            mk("6.bmp"),
            mk("7.heic"),
            mk("8.txt"),
        ];
        let picked = pick_thumb_paths(&paths);
        assert_eq!(
            picked,
            vec![mk("2.jpg"), mk("3.png"), mk("4.jpeg"), mk("5.webp")],
            "输入序前 4 张图片类(第 7 张越帽不取)"
        );
        assert!(pick_thumb_paths(&[mk("a.txt")]).is_empty(), "非图片不产缩略图");
    }

    /// 核心预算面(brief Step 1③ 的纯核心直驱形态):超帽大图走重编码
    /// 路径 → 产出 ≤64KiB 且可解码、宽 ≤256;帽内小图字节保真直过;5 张
    /// 输入收 4 张帽;核心 truncated_total 恒 None(截断面归包装)。
    #[test]
    fn core_thumb_budget_cap_and_passthrough() {
        let (_dir, store) = test_store();
        let small = tiny_jpeg();
        let big = big_noise_jpeg();
        let files_meta = vec![ClipFile {
            path: "C:\\x\\a.png".into(),
            name: "a.png".into(),
            size: 3,
            mtime: 5,
        }];
        let thumbs = vec![
            small.clone(),
            small.clone(),
            small.clone(),
            big.clone(),
            small.clone(), // 第 5 张:越 THUMBS_PER_ENTRY 帽不取
        ];
        let e = build_files_entry_with_thumbs(&store, "dev-a", files_meta.clone(), thumbs);
        assert_eq!(e.thumbs.len(), 4, "缩略图 4 张帽");
        assert!(e.truncated_total.is_none(), "核心不设截断面(包装补)");
        assert_eq!(e.total_size, 3);
        assert_eq!(e.id, files_entry_id("dev-a", &files_meta));
        // 字节面:逐张 ≤ 帽;前 3 张 = 小图字节保真(零重编直过)
        let mut saw_big = false;
        for (i, r) in e.thumbs.iter().enumerate() {
            let bytes = store.thumb_bytes(r).expect("blob 在场");
            assert!(bytes.len() <= THUMB_MAX_BYTES, "第 {i} 张 {} 超帽", bytes.len());
            if bytes == small {
                continue;
            }
            // 大图那张:重编码产物可解码且预缩到 THUMB_WIDTH 宽内
            saw_big = true;
            let img = image::load_from_memory(&bytes).expect("重编码产物可解码");
            assert!(img.width() <= THUMB_WIDTH, "预算面预缩宽 ≤256: {}", img.width());
        }
        assert!(saw_big, "超帽夹具必经重编码臂(字节保真面之外)");
    }

    /// 预算函数直驱:小图恒等过;大图噪声(重编码最坏输入)经步降+降采
    /// 样后 ≤ 帽且可解码。
    #[test]
    fn budget_thumb_passthrough_and_recompress() {
        let small = tiny_jpeg();
        assert_eq!(budget_thumb(small.clone()).unwrap(), small, "帽内字节保真");
        let big = big_noise_jpeg();
        let out = budget_thumb(big).expect("噪声大图应可压入帽(步降+降采样)");
        assert!(out.len() <= THUMB_MAX_BYTES, "预算输出 {} 必 ≤ 帽", out.len());
        image::load_from_memory(&out).expect("预算输出可解码");
        // 解不开的垃圾字节(名义超帽)→ 弃该张(None)
        let junk = vec![0xFFu8; THUMB_MAX_BYTES + 1];
        assert!(budget_thumb(junk).is_none(), "解码失败弃张");
    }

    /// 核心排序面:乱序 files_meta → 排序规范化后铸 id(与手排一致)。
    #[test]
    fn core_sorts_files_meta_before_id() {
        let (_dir, store) = test_store();
        let mk = |p: &str, s: u64| ClipFile {
            path: p.into(),
            name: "n".into(),
            size: s,
            mtime: 1,
        };
        let fwd = vec![mk("C:\\a", 1), mk("C:\\b", 2)];
        let rev = vec![mk("C:\\b", 2), mk("C:\\a", 1)];
        let e1 = build_files_entry_with_thumbs(&store, "dev-a", fwd.clone(), vec![]);
        let e2 = build_files_entry_with_thumbs(&store, "dev-a", rev, vec![]);
        assert_eq!(e1.id, e2.id, "核心先排序再铸 id");
        assert_eq!(e1.id, files_entry_id("dev-a", &fwd), "规范化序 = 手排升序");
        assert_eq!(e1.files, fwd);
    }

    /// 同内容重捕复用(终审修 1b):store 已有同 id 条目(带 thumbs)→
    /// 包装跳过缩略图生成与落 blob(盘上 blob 数稳定、refs 原样复用),
    /// 只翻时刻面。夹具经纯核心入库绕开平台缩略图缝(COM 不进单测纪律,
    /// 见模块注拆分裁定);id 由 device+path+size+mtime 决定(model 注),
    /// 同文件重读同元数据必同 id。
    #[test]
    fn files_recopy_same_id_reuses_thumbs_no_new_blobs() {
        let (dir, store) = test_store();
        let p = tmp_file(dir.path(), "照片.png", 64);
        // 与包装同口径读元数据,铸首捕条目经核心入库(带一张 blob);时刻
        // 面补现实时标再入库(核心恒 0,零值必触 90 天 TTL 轮换退役——store
        // 单测同款纪律)
        let meta = std::fs::metadata(&p).unwrap();
        let files_meta = vec![ClipFile {
            path: p.to_string_lossy().into_owned(),
            name: p.file_name().unwrap().to_string_lossy().into_owned(),
            size: meta.len(),
            mtime: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_millis()).ok())
                .unwrap_or(0),
        }];
        let base = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mut first = build_files_entry_with_thumbs(&store, "dev-a", files_meta, vec![tiny_jpeg()]);
        first.last_copied_ms = base;
        first.origin_ms = base;
        store.upsert(&first);
        let blob_count = |root: &Path| -> usize {
            std::fs::read_dir(root.join("clipboard-thumbs"))
                .map(|rd| rd.filter_map(|e| e.ok()).count())
                .unwrap_or(0)
        };
        assert_eq!(blob_count(dir.path()), 1, "首捕恰一张 blob");
        assert_eq!(first.thumbs.len(), 1);

        // 同内容重捕(同路径同 size/mtime → 同 id):refs 复用,blob 数稳定
        let e = build_files_entry(&store, "dev-a", &[p], 777).expect("在场");
        assert_eq!(e.id, first.id, "同内容重捕同 id");
        assert_eq!(e.thumbs, first.thumbs, "复用既有 refs,不落新 blob");
        assert_eq!(blob_count(dir.path()), 1, "重捕不得产生新 blob(孤儿源)");
        assert_eq!(e.last_copied_ms, 777, "时刻面翻新");
        assert_eq!(e.origin_ms, 777);
        assert_eq!(e.last_device, "dev-a", "重捕 = 最近复制者");
    }

    // ---------- remote_thumbs(离线快错面) ----------

    /// 离线(无会话)对端:快错路径 → 空表(少 4 张合法;不 panic 不悬等)
    /// 。在线拉取面 = ctrl e2e 域( ThumbRequest 发起缝既有),此处只钉
    /// 纯传输面的降级语义。
    #[tokio::test]
    async fn remote_thumbs_offline_is_empty() {
        let home = tempfile::tempdir().unwrap();
        let state = test_state(home.path());
        let paths = vec![PathBuf::from("/远端/a.jpg"), PathBuf::from("/远端/b.png")];
        let out = remote_thumbs(&state, "dev-离线", &paths).await;
        assert!(out.is_empty(), "离线快错 = 空表: {}", out.len());
    }

    /// 测试态(独立临时 home;preview/thumb.rs tests 同款装配面)。
    fn test_state(home: &Path) -> Arc<DaemonState> {
        let (events, _) = tokio::sync::broadcast::channel(16);
        let update = Arc::new(crate::update::UpdateService::new(
            crate::update::UpdateConfig::default(),
            events.clone(),
            tokio::sync::watch::channel(false).0,
        ));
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
}
