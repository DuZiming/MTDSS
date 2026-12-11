//! 剪切板条目模型与常量(V4-2 超级剪切板,spec §2)。
//!
//! 纯数据面,无 IO:条目/文件/缩略图引用/墓碑的结构定义、id 哈希
//! (文字 = sha256(文本);文件 = sha256(device + 有序 path+size+mtime))
//! 与 proto 双向转换。持久化(store)与同步编排归后续任务。
//!
//! **本地/线上双形态**(spec §2 消歧定案):线上(`proto::ClipboardEntry
//! .thumbs`)是真实 JPEG 字节(repeated bytes);本地落盘形态是 blob 文件
//! ——条目持有 [`ThumbRef`](仅 `{home}/clipboard-thumbs/` 下的文件名),
//! 绝不跨线。因此条目 ↔ proto 的转换不走 `From`:blob 的读/写需要
//! store(Task 3),model 保持纯函数——
//! - [`to_proto`](`ClipEntry → proto`)由调用方先读出 blob 字节传入
//!   `thumb_jpegs`;
//! - [`from_proto`](`proto → ClipEntry`)由调用方先落 blob 传入已物化的
//!   `thumb_refs`。
//!
//! 两侧参数互恰(数量一致)由 store 纪律保证,本层不做校验。
//!
//! serde 形态沿 [`crate::taskstore::TaskRec`] 先例:camelCase + 容器级
//! `#[serde(default)]`(全字段缺省取类型零值),旧版/残缺记录前向兼容
//! 加载——剪切板历史是可丢的便利数据,拒载不成比例。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 文字条目捕获上限(字节;spec §2「文字 ≤1 MiB」,超限截断不拒收)。
pub(crate) const TEXT_CAPTURE_CAP: usize = 1024 * 1024;
/// 单条目文件数上限(spec §2「≤64 文件」)。
pub(crate) const FILES_PER_ENTRY_CAP: usize = 64;
/// 单条目缩略图张数上限(线上 repeated bytes ≤4 张)。
pub(crate) const THUMBS_PER_ENTRY: usize = 4;
/// 单张缩略图字节上限(JPEG;超限即弃该张,不拒条目)。
pub(crate) const THUMB_MAX_BYTES: usize = 64 * 1024;
/// 缩略图渲染宽度(px;各端共用同值,接收端按宽缩放落 blob)。
pub(crate) const THUMB_WIDTH: u32 = 256;
/// 历史条目保留上限(spec §2「历史帽 1000」;超限按 last_copied_ms 退役
/// 最老——由 store 消费)。
pub(crate) const HISTORY_KEEP: usize = 200; // R5 用户钦定:保留最近 200 条(原 1000)
/// 历史条目 TTL(90 天;超龄清扫——由 store 消费)。
pub(crate) const HISTORY_TTL_MS: u64 = 90 * 24 * 3600 * 1000;
/// 墓碑 TTL(30 天;过期即忘,对端迟到的旧删除不再压制条目)。
pub(crate) const TOMB_TTL_MS: u64 = 30 * 24 * 3600 * 1000;
/// 剪切板存储熔断字节(spec §2;终审修口径):条目面核算 = 镜像 JSON
/// 序列化 + 位图 DIB 有效负载(blob 在盘,估算仍按真实字节计——诚实面,
/// 见 merge::dib_payload_bytes)超过即按最老退役直至线下(内存面不受
/// 影响)。
pub(crate) const STORE_FUSE_BYTES: u64 = 32 * 1024 * 1024;
/// store 写去抖窗(ms):高频复制下合并落盘,250ms 内只写一次盘。
pub(crate) const WRITE_DEBOUNCE_MS: u64 = 250;

/// 剪切板文件条目(origin 设备上的一个文件)。
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ClipFile {
    /// origin 设备上的绝对路径(拉取原料)。
    pub path: String,
    /// 显示名。
    pub name: String,
    /// 字节数。
    pub size: u64,
    /// 修改时刻(Unix 毫秒;缺省 0 = 不可得,同 proto 共用语义)。
    pub mtime: i64,
}

/// 缩略图本地引用:blob 文件名(存 `{home}/clipboard-thumbs/`)。
/// 仅本地存储事,绝不跨线——线上形态是真实 JPEG 字节(见模块注)。
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ThumbRef {
    /// blob 文件名(不含目录)。
    pub file: String,
}

/// 位图条目的 DIB blob 面(终审修):DIB 原始字节住 blob 文件
/// (`{home}/clipboard-thumbs/` 下的 `.dib` 件,与缩略图同目录同命名/安全
/// 纪律),条目只持引用。untagged 双形态只为旧镜像兼容——历史落盘的
/// `imageDib` 是内联字节数组,反序列化落 [`DibBlob::Inline`](store 载入
/// 迁移面即落 blob 换引用),序列化恒引用形态(Inline 构造面只在反序列
/// 化,落盘镜像不再内联)。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(untagged)]
pub(crate) enum DibBlob {
    /// blob 引用形态(序列化恒此形态)。
    Ref(ThumbRef),
    /// 旧镜像内联字节形态(仅反序列化兼容面;load 后由 store 迁移清零)。
    Inline(Vec<u8>),
}

impl DibBlob {
    /// 引用形态的 blob 引用(Inline 残留 = None,不持盘上件)。
    pub(crate) fn file(&self) -> Option<&ThumbRef> {
        match self {
            Self::Ref(r) => Some(r),
            Self::Inline(_) => None,
        }
    }
}

/// 剪切板条目(文字或文件;id 见 [`text_entry_id`]/[`files_entry_id`])。
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ClipEntry {
    /// 条目 id(内容寻址;置顶/转发不改 id)。
    pub id: String,
    /// true = 文件条目(files 有值);false = 文字条目(text 有值)。
    pub is_files: bool,
    /// 文字条目全文(≤[`TEXT_CAPTURE_CAP`]);文件条目恒空。
    pub text: String,
    /// 文字字符数(UI 预览行原料)。
    pub chars: u32,
    /// 文件条目(≤[`FILES_PER_ENTRY_CAP`]);文字条目恒空。
    pub files: Vec<ClipFile>,
    /// R5 位图条目标记(截图/画图拷图;CF_DIB 捕获)。三态:is_files=
    /// 文件 / is_image=位图 / 双 false=文字。渲染走 thumbs[0](JPEG),
    /// 写回走 DIB blob 现读。
    pub is_image: bool,
    /// 位图条目的 DIB 存储(终审修:载荷住 blob 文件,与缩略图同目录同
    /// 纪律;≤24 MiB 捕获帽)。None = 非位图,或引用未立(对端悬空/落败
    /// ——写回/推线降级臂照常)。旧镜像的内联字节数组形态仅存续于反序
    /// 列化兼容([`DibBlob::Inline`]),store 载入迁移面落 blob 换引用。
    pub image_dib: Option<DibBlob>,
    /// 缩略图本地 blob 引用(≤[`THUMBS_PER_ENTRY`];线上是 JPEG 字节,
    /// 转换见模块注)。文字条目恒空。
    pub thumbs: Vec<ThumbRef>,
    /// 文件字节合计(UI 汇总行)。
    pub total_size: u64,
    /// 首次复制来源设备(不可变;拉取目标=origin_device)。
    pub origin_device: String,
    /// 最近复制设备(置顶只翻此字段与 [`Self::last_copied_ms`])。
    pub last_device: String,
    /// 最近复制时刻(Unix 毫秒;max-wins 合并键)。
    pub last_copied_ms: u64,
    /// 首次复制时刻(Unix 毫秒)。
    pub origin_ms: u64,
    /// 截断可见面(V4-2 T8 capture):文件捕获越过
    /// [`FILES_PER_ENTRY_CAP`] 被截断时的真实文件总数(恒 ≥65);None =
    /// 未截断(UI 不显「共 N 项」角标)。折叠面同 id 同内容(fold_entry 只
    /// 翻 last_*),线上 0 = 未截断(prost 无标量 presence,「缺省=0」
    /// 同 mtime 仓库口径)。
    pub truncated_total: Option<u32>,
}

/// 剪切板墓碑(删除事件;vs 条目 last_copied_ms 晚=删胜,早=条目复活)。
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ClipTomb {
    /// 被删条目 id。
    pub id: String,
    /// 删除时刻(Unix 毫秒)。
    pub deleted_ms: u64,
    /// 发起删除的设备(审计/防自删回环)。
    pub deleted_by: String,
}

/// sha256 摘要的 hex 字符串(64 字符小写;proto id 域共用形态)。
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex::encode(digest)
}

/// 文字条目 id:sha256(文本 UTF-8 字节) hex。同文同 id(去重/置顶
/// 幂等面),异文异 id。
pub(crate) fn text_entry_id(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

/// 位图条目 id(R5):sha256(DIB 字节) hex——同图重拷幂等折叠。
/// 消费面=clipwin 捕获臂(Windows),非 Windows lib 面零消费者
/// (capture.rs 位图岛同款 not(windows) 门)。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn image_entry_id(dib: &[u8]) -> String {
    sha256_hex(dib)
}

/// 文件条目 id:sha256(device + 逐文件(路径长前缀 + path + size +
/// mtime) 拼接) hex。文件集合与来源设备共同决定 id——同集合重推即
/// 幂等;长前缀防跨文件边界歧义(不同分解拼出同一字节流)。
pub(crate) fn files_entry_id(origin_device: &str, files: &[ClipFile]) -> String {
    let mut hasher = Sha256::new();
    hasher.update((origin_device.len() as u64).to_le_bytes());
    hasher.update(origin_device.as_bytes());
    for f in files {
        hasher.update((f.path.len() as u64).to_le_bytes());
        hasher.update(f.path.as_bytes());
        hasher.update(f.size.to_le_bytes());
        hasher.update(f.mtime.to_le_bytes());
    }
    hex::encode(hasher.finalize())
}

/// `ClipEntry → proto::ClipboardEntry`:thumbs 由调用方读出 blob 的
/// JPEG 字节传入(数量应与条目引用一致;本层不校验,纪律归 store);
/// 位图 DIB 同法(终审修:载荷住 blob)——调用方经 store 现读传入,空
/// = 引用悬空(线上照发空字节,对端渲染面照常)。
pub(crate) fn to_proto(
    entry: &ClipEntry,
    thumb_jpegs: &[Vec<u8>],
    dib_bytes: &[u8],
) -> mtdss_proto::ctrl::ClipboardEntry {
    mtdss_proto::ctrl::ClipboardEntry {
        id: entry.id.clone(),
        is_files: entry.is_files,
        text: entry.text.clone(),
        chars: entry.chars,
        files: entry.files.iter().map(Into::into).collect(),
        thumbs: thumb_jpegs.to_vec(),
        total_size: entry.total_size,
        origin_device: entry.origin_device.clone(),
        last_device: entry.last_device.clone(),
        last_copied_ms: entry.last_copied_ms,
        origin_ms: entry.origin_ms,
        truncated_total: entry.truncated_total.unwrap_or(0),
        is_image: entry.is_image,
        image_dib: dib_bytes.to_vec(),
    }
}

/// `proto::ClipboardEntry → ClipEntry`:thumbs 由调用方落 blob 后传入
/// 已物化的引用;位图 DIB 同法(终审修:线上字节先落 blob 拿引用)——
/// 空字节/非位图传 None。数量/字节一致性由 store 纪律保证,本层不校验。
pub(crate) fn from_proto(
    entry: mtdss_proto::ctrl::ClipboardEntry,
    thumb_refs: Vec<ThumbRef>,
    dib_ref: Option<ThumbRef>,
) -> ClipEntry {
    ClipEntry {
        id: entry.id,
        is_files: entry.is_files,
        text: entry.text,
        chars: entry.chars,
        files: entry.files.into_iter().map(Into::into).collect(),
        thumbs: thumb_refs,
        total_size: entry.total_size,
        origin_device: entry.origin_device,
        last_device: entry.last_device,
        last_copied_ms: entry.last_copied_ms,
        origin_ms: entry.origin_ms,
        truncated_total: (entry.truncated_total != 0).then_some(entry.truncated_total),
        is_image: entry.is_image,
        image_dib: dib_ref.map(DibBlob::Ref),
    }
}

impl From<&ClipFile> for mtdss_proto::ctrl::ClipboardFile {
    fn from(f: &ClipFile) -> Self {
        Self {
            path: f.path.clone(),
            name: f.name.clone(),
            size: f.size,
            mtime: f.mtime,
        }
    }
}

impl From<mtdss_proto::ctrl::ClipboardFile> for ClipFile {
    fn from(f: mtdss_proto::ctrl::ClipboardFile) -> Self {
        Self {
            path: f.path,
            name: f.name,
            size: f.size,
            mtime: f.mtime,
        }
    }
}

impl From<&ClipTomb> for mtdss_proto::ctrl::ClipboardTombstone {
    fn from(t: &ClipTomb) -> Self {
        Self {
            id: t.id.clone(),
            deleted_ms: t.deleted_ms,
            deleted_by: t.deleted_by.clone(),
        }
    }
}

impl From<mtdss_proto::ctrl::ClipboardTombstone> for ClipTomb {
    fn from(t: mtdss_proto::ctrl::ClipboardTombstone) -> Self {
        Self {
            id: t.id,
            deleted_ms: t.deleted_ms,
            deleted_by: t.deleted_by,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 文字 id 稳定性:同文同 id,异文异 id;id 为 64 位小写 hex。
    #[test]
    fn text_entry_id_stable_and_distinct() {
        let a1 = text_entry_id("hello");
        let a2 = text_entry_id("hello");
        let b = text_entry_id("hellp");
        assert_eq!(a1, a2, "同文必须同 id");
        assert_ne!(a1, b, "异文必须异 id");
        assert_eq!(a1.len(), 64, "sha256 hex 应为 64 字符");
        assert!(a1.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    /// 文件 id 与条目的 last_device/last_copied_ms 无关:置顶(只翻
    /// last_*)不改 id;id 由 device+文件集合决定。
    #[test]
    fn files_entry_id_ignores_pin_fields() {
        let files = vec![ClipFile {
            path: "C:\\a\\报告.pdf".into(),
            name: "报告.pdf".into(),
            size: 123,
            mtime: 1700000000000,
        }];
        let base = ClipEntry {
            id: files_entry_id("dev-a", &files),
            is_files: true,
            files: files.clone(),
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: 1000,
            origin_ms: 1000,
            ..Default::default()
        };
        // 置顶:换 last_device + 推 last_copied_ms,其余不动。
        let pinned = ClipEntry {
            last_device: "dev-b".into(),
            last_copied_ms: 9999,
            ..base.clone()
        };
        assert_eq!(base.id, pinned.id, "置顶(翻 last_*)不得改 id");
        // 同集合重推同 id(幂等);换 device 即换 id。
        assert_eq!(files_entry_id("dev-a", &files), base.id);
        assert_ne!(files_entry_id("dev-b", &files), base.id);
        // 集合内容变化(含顺序)即换 id:多一份文件、或两份文件倒序,
        // 都必须换 id(brief:「有序 path+size+mtime」入哈希)。
        let two = vec![files[0].clone(), ClipFile { path: "/b.txt".into(), name: "b.txt".into(), size: 1, mtime: 2 }];
        let reordered = two.iter().rev().cloned().collect::<Vec<_>>();
        let two_id = files_entry_id("dev-a", &two);
        assert_ne!(two_id, base.id, "集合变化必须换 id");
        assert_ne!(files_entry_id("dev-a", &reordered), two_id, "顺序变化必须换 id");
    }

    /// serde 往返:camelCase 键名;缺字段(残缺 JSON)取默认零值前向
    /// 兼容;ThumbRef 一并往返。
    #[test]
    fn serde_roundtrip_and_missing_fields_default() {
        let entry = ClipEntry {
            id: text_entry_id("hi"),
            is_files: false,
            text: "hi".into(),
            chars: 2,
            thumbs: vec![ThumbRef { file: "abc.jpg".into() }],
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: 42,
            origin_ms: 42,
            ..Default::default()
        };
        let json = serde_json::to_string(&entry).expect("序列化");
        assert!(json.contains("\"isFiles\""), "camelCase 键名: {json}");
        assert!(json.contains("\"lastCopiedMs\""), "camelCase 键名: {json}");
        let back: ClipEntry = serde_json::from_str(&json).expect("反序列化");
        assert_eq!(back, entry);
        // 缺字段:空对象 → 全默认;缺 thumbs → 空 vec(前向兼容旧版)。
        let empty: ClipEntry = serde_json::from_str("{}").expect("空对象应取全默认");
        assert_eq!(empty, ClipEntry::default());
        let partial: ClipEntry =
            serde_json::from_str(r#"{"id":"x","text":"t"}"#).expect("残缺对象应缺省补齐");
        assert_eq!(partial.id, "x");
        assert_eq!(partial.text, "t");
        assert_eq!(partial.chars, 0);
        assert!(partial.thumbs.is_empty());
        // 墓碑 camelCase 往返。
        let tomb = ClipTomb {
            id: "x".into(),
            deleted_ms: 7,
            deleted_by: "dev-a".into(),
        };
        let tj = serde_json::to_string(&tomb).expect("墓碑序列化");
        assert!(tj.contains("\"deletedBy\""), "墓碑 camelCase: {tj}");
        assert_eq!(serde_json::from_str::<ClipTomb>(&tj).expect("墓碑往返"), tomb);
    }

    /// 常量值面钉死(brief 逐值核对):上限/TTL/去抖任何漂移都直接
    /// 在此显形,防止后续任务改语义时静默挪值。
    #[test]
    fn constants_match_spec() {
        assert_eq!(TEXT_CAPTURE_CAP, 1024 * 1024);
        assert_eq!(FILES_PER_ENTRY_CAP, 64);
        assert_eq!(THUMBS_PER_ENTRY, 4);
        assert_eq!(THUMB_MAX_BYTES, 64 * 1024);
        assert_eq!(THUMB_WIDTH, 256);
        assert_eq!(HISTORY_KEEP, 200); // R5c 用户钦定 200 条
        assert_eq!(HISTORY_TTL_MS, 90 * 24 * 3600 * 1000);
        assert_eq!(TOMB_TTL_MS, 30 * 24 * 3600 * 1000);
        assert_eq!(STORE_FUSE_BYTES, 32 * 1024 * 1024);
        assert_eq!(WRITE_DEBOUNCE_MS, 250);
    }

    /// 旧镜像内联 imageDib 数组兼容(终审修):反序列化落 Inline(内联
    /// 数组不误判引用);引用对象落 Ref;序列化恒引用/null 面(落盘镜像
    /// 不再内联)。
    #[test]
    fn dib_blob_serde_dual_form() {
        // 旧形态:内联数组 → Inline(store 载入迁移面的原料)
        let inline: ClipEntry = serde_json::from_str(
            r#"{"id":"i","isImage":true,"totalSize":4,"imageDib":[1,2,3,4]}"#,
        )
        .expect("旧内联形态可载");
        assert_eq!(inline.image_dib, Some(DibBlob::Inline(vec![1, 2, 3, 4])));
        assert!(inline.image_dib.as_ref().and_then(DibBlob::file).is_none(), "Inline 不持盘上件");
        // 新形态:引用对象 → Ref
        let refd: ClipEntry = serde_json::from_str(
            r#"{"id":"i","isImage":true,"imageDib":{"file":"a.dib"}}"#,
        )
        .expect("引用形态可载");
        assert_eq!(
            refd.image_dib,
            Some(DibBlob::Ref(ThumbRef { file: "a.dib".into() }))
        );
        // 序列化:Ref 形态输出引用对象;None 输出 null。
        let j = serde_json::to_string(&refd).unwrap();
        assert!(j.contains("\"imageDib\":{\"file\":\"a.dib\"}"), "引用形态落盘: {j}");
        let none = serde_json::to_string(&ClipEntry::default()).unwrap();
        assert!(none.contains("\"imageDib\":null"), "缺省 = null: {none}");
        // Inline 形态序列化为数组(仅迁移失败残留的理论面,保真不丢字节)。
        let ij = serde_json::to_string(&inline).unwrap();
        assert!(ij.contains("\"imageDib\":[1,2,3,4]"), "Inline 残留保真: {ij}");
    }

    /// proto 双向转换:字段逐一对齐(Task 1 的 proto 形态);thumbs 走
    /// 参数面(调用方供给字节/引用),ClipFile/ClipTomb 走 From 纯映射。
    #[test]
    fn proto_conversions_roundtrip() {
        let files = vec![ClipFile {
            path: "/tmp/a.png".into(),
            name: "a.png".into(),
            size: 9,
            mtime: 5,
        }];
        let thumbs = vec![ThumbRef { file: "t0.jpg".into() }, ThumbRef { file: "t1.jpg".into() }];
        let entry = ClipEntry {
            id: files_entry_id("dev-a", &files),
            is_files: true,
            files,
            thumbs,
            total_size: 9,
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: 11,
            origin_ms: 10,
            truncated_total: Some(7),
            ..Default::default()
        };
        let jpegs = vec![vec![0xFFu8, 0xD8], vec![0xFF, 0xD9]];
        let wire = to_proto(&entry, &jpegs, &[]);
        assert_eq!(wire.id, entry.id);
        assert!(wire.is_files);
        assert_eq!(wire.thumbs.len(), 2);
        assert_eq!(wire.thumbs[0], jpegs[0], "线上 = 真实 JPEG 字节");
        assert_eq!(wire.files[0].path, "/tmp/a.png");
        // 截断可见面:线上 0 = 未截断(prost 无标量 presence,缺省承载);
        // Some 值原样过线往返。
        assert_eq!(wire.truncated_total, 7);
        // 反向:落 blob 后的引用传入,本地形态恢复引用(不含字节)。
        let back = from_proto(wire, entry.thumbs.clone(), None);
        assert_eq!(back, entry);
        assert_eq!(back.thumbs[1].file, "t1.jpg", "本地 = blob 引用");
        assert_eq!(back.truncated_total, Some(7), "截断面往返同值");
        // 位图条目(终审修):线上 DIB = 真实字节(调用方 blob 现读),
        // 本地 = blob 引用;跨端字节保真往返。
        let dib = vec![1u8, 2, 3, 4, 5];
        let img = ClipEntry {
            id: "img".into(),
            is_image: true,
            total_size: dib.len() as u64,
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: 3,
            origin_ms: 3,
            thumbs: vec![ThumbRef { file: "cover.jpg".into() }],
            image_dib: Some(DibBlob::Ref(ThumbRef { file: "a.dib".into() })),
            ..Default::default()
        };
        let wire_img = to_proto(&img, &[b"jpeg".to_vec()], &dib);
        assert_eq!(wire_img.image_dib, dib, "线上 = DIB 真实字节");
        let back_img = from_proto(
            wire_img,
            img.thumbs.clone(),
            Some(ThumbRef { file: "a.dib".into() }),
        );
        assert_eq!(back_img, img, "跨端往返字节保真(引用形态恢复)");
        // 文字条目:thumbs 恒空,两侧一致;未截断 = 0 = None(双形态等价)。
        let text = ClipEntry {
            id: text_entry_id("hi"),
            is_files: false,
            text: "hi".into(),
            chars: 2,
            origin_device: "dev-a".into(),
            last_device: "dev-a".into(),
            last_copied_ms: 1,
            origin_ms: 1,
            ..Default::default()
        };
        let wire_text = to_proto(&text, &[], &[]);
        assert!(wire_text.thumbs.is_empty());
        assert_eq!(wire_text.truncated_total, 0, "未截断线上 = 0");
        let back_text = from_proto(wire_text, Vec::new(), None);
        assert_eq!(back_text, text);
        assert_eq!(back_text.truncated_total, None);
        // 墓碑 From 纯映射。
        let tomb = ClipTomb { id: "x".into(), deleted_ms: 3, deleted_by: "d".into() };
        let wt: mtdss_proto::ctrl::ClipboardTombstone = (&tomb).into();
        assert_eq!(wt.id, "x");
        assert_eq!(wt.deleted_ms, 3);
        let back_tomb: ClipTomb = wt.into();
        assert_eq!(back_tomb, tomb);
    }
}
