//! 剪切板 X11 域纯解析(V4-3 T8;三平台共用:Linux clipx11/clipwayland
//! 本波消费、T10 macOS 层同源复用,内联单测跨平台跑):gnome-copied-files
//! 的 copy-only 门、text/uri-list 的路径往返、TARGETS 偏好序(files →
//! image → text,与 Windows 三序 CF_HDROP→DIB→TEXT 同构)、写回载荷的
//! target→字节应答面与位图形态归一(PNG↔DIB,T10 自 clipx11 上移——
//! 三平台剪贴板层的共用纯缝)。
//!
//! **约定与来源**:
//! - `x-special/gnome-copied-files`:首行 = 动作(`copy` / `cut`),
//!   其余行 = URI——**copy-only 门**:cut 语义是「移动」(粘走即删源),
//!   超级剪切板是复制面,拒收(spec §6.4 copy-only 同源);未知动作同拒。
//! - `text/uri-list`(RFC 2483):行分隔、`#` 注释行、CRLF 兼容;
//!   只取 `file://`(空 host / `localhost`),其余 scheme(http 等)与
//!   异机 host 跳过——本机不可达,捕来即坏条目。
//! - 百分号编解码(RFC 3986):URI 面 `%XX` ↔ 字节;unreserved
//!   (`A-Z a-z 0-9 - . _ ~`)+ 路径分隔符 `/` 直过,其余编码。
//! - 写回 serve 面([`ClipPayload`]):文字 = UTF8_STRING/STRING/TEXT 同
//!   字节;位图 = image/png;文件 = text/uri-list + gnome-copied-files
//!   (恒 copy 动作——我们只会发起复制)。未知 target = None(调用方
//!   按协议拒绝应答)。

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::DynamicImage;

/// GNOME 文件复制意图原子(携 copy/cut 动作行)。
pub(crate) const T_COPIED_FILES: &str = "x-special/gnome-copied-files";
/// 文件 URI 列表原子(RFC 2483)。
pub(crate) const T_URI_LIST: &str = "text/uri-list";
/// 位图原子(PNG 归一;写回/读取同面)。
pub(crate) const T_PNG: &str = "image/png";
/// UTF-8 文字原子(现代写方/读方主面)。
pub(crate) const T_UTF8: &str = "UTF8_STRING";
/// Latin-1 文字原子(传统读方兜底;同携 UTF-8 字节,严格读取方为极边角)。
pub(crate) const T_STRING: &str = "STRING";
/// 文字原子别名(传统读方兜底)。
pub(crate) const T_TEXT: &str = "TEXT";
/// 别名文字原子(serve 面;部分客户端(常见 Qt/浏览器系)直讨
/// `text/plain`,同携 UTF-8 字节应答。不在捕获偏好序表(捕获面仍
/// UTF8_STRING/STRING/TEXT 三序)——纯写回兼容别名。
pub(crate) const T_TEXT_PLAIN: &str = "text/plain";

/// 目标类别(与 Windows 读取三序同构:files → image → text)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetKind {
    /// 文件条目(gnome-copied-files / text/uri-list)。
    Files,
    /// 位图条目(image/png)。
    Image,
    /// 文字条目(UTF8_STRING 族)。
    Text,
}

/// 从属主 TARGETS 列表构造请求序(纯函数;偏好 files → image → text,
/// files 内部 gnome-copied-files 优先——携 copy/cut 意图面,uri-list
/// 兜底)。列表外的原子一律不入序(可请求性由 TARGETS 应答背书)。
pub(crate) fn target_preference(targets: &[String]) -> Vec<(TargetKind, &'static str)> {
    let mut out = Vec::new();
    if targets.iter().any(|t| t == T_COPIED_FILES) {
        out.push((TargetKind::Files, T_COPIED_FILES));
    }
    if targets.iter().any(|t| t == T_URI_LIST) {
        out.push((TargetKind::Files, T_URI_LIST));
    }
    if targets.iter().any(|t| t == T_PNG) {
        out.push((TargetKind::Image, T_PNG));
    }
    // 文字族取首个在场(同携 UTF-8 字节,先优后兜)
    for t in [T_UTF8, T_STRING, T_TEXT] {
        if targets.iter().any(|c| c == t) {
            out.push((TargetKind::Text, t));
            break;
        }
    }
    out
}

/// gnome-copied-files 解析(纯):首行动作行——`copy` → Some(URI 表);
/// `cut` / 未知 / 缺失 → None(copy-only 门,cut 拒收)。空输入 → None。
/// 动作行大小写不敏感(GNOME 写方恒小写,防御面)。
pub(crate) fn parse_copied_files(body: &str) -> Option<Vec<String>> {
    let mut lines = body.split('\n');
    let action = lines.next()?.trim();
    if !action.eq_ignore_ascii_case("copy") {
        return None;
    }
    Some(
        lines
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// text/uri-list 解析(纯):`#` 注释行与空行跳过、`\r` 剥除,逐行经
/// [`file_uri_to_path`] 换本机路径(非 file:// 与异机 host 行内跳过)。
pub(crate) fn uri_list_paths(body: &str) -> Vec<PathBuf> {
    body.split('\n')
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(file_uri_to_path)
        .collect()
}

/// file:// URI → 本机路径(纯):空 host / `localhost` 接受(路径恒含
/// 首斜杠——`file:///p` 的空 host 段与根斜杠相邻,拆分后须补回),异机
/// host / 无路径段 = None;百分号解码按字节还原后 UTF-8 lossy。
pub(crate) fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // host/路径拆分:rest 以 '/' 起步 = 空 host(`file:///p`,路径取
    // 首斜杠后段);否则首 '/' 前为 host(`file://localhost/p` →
    // ("localhost", "p"));无 '/'(`file://host`)= 无路径段 None。
    let (host, path) = if let Some(p) = rest.strip_prefix('/') {
        ("", p)
    } else {
        let (h, p) = rest.split_once('/')?;
        (h, p)
    };
    if !host.is_empty() && host != "localhost" {
        return None;
    }
    if path.is_empty() {
        return None;
    }
    // 重组绝对路径:空 host 臂的根 '/' 在 strip 时被消费、host 臂在
    // split 时被消费——两臂都补回首斜杠(X11 paste 面要求绝对路径,
    // 相对路径会落到 daemon cwd,绝不可发生)。
    Some(PathBuf::from(percent_decode(&format!("/{path}"))))
}

/// 本机路径 → file:// URI(纯;写回 serve 面):RFC 3986 unreserved
/// (`A-Z a-z 0-9 - . _ ~`)与路径分隔符 `/` 直过,其余逐字节 `%XX`
/// 大写十六进制。非 UTF-8 文件名经 to_string_lossy(URI 面本就是编码域)。
pub(crate) fn path_to_file_uri(path: &Path) -> String {
    let p = path.to_string_lossy();
    let mut out = String::with_capacity(p.len() * 3 / 2);
    out.push_str("file://");
    for b in p.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

/// 百分号解码(纯):`%XX` 十六进制还原;非法序列(`%` 后不足两位或
/// 非 hex)原样保留;输出 UTF-8 lossy(URI 面编码域的防御口径)。
pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_val(bytes[i + 1]);
            let lo = hex_val(bytes[i + 2]);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push(hi * 16 + lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 单字节 hex 值(`0-9 a-f A-F`;其余 None)。
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 写回载荷(条目 → 系统剪切板 serve 字节;纯面,Connection 无关)。
/// 装配面在 clipx11(文字 = entry.text / 位图 = DIB→PNG 归一 / 文件 =
/// 本机真路径或 clipfuse 挂载路径的 file:// URIs)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClipPayload {
    /// 文字条目(UTF-8 字节)。
    Text(String),
    /// 位图条目(PNG 归一字节)。
    Png(Vec<u8>),
    /// 文件条目(file:// URIs,条目序)。
    Files(Vec<String>),
}

impl ClipPayload {
    /// 声明的 TARGETS(serve 面;TARGETS 应答的原子表来源)。
    pub(crate) fn serveable_targets(&self) -> &'static [&'static str] {
        match self {
            Self::Text(_) => &[T_UTF8, T_STRING, T_TEXT, T_TEXT_PLAIN],
            Self::Png(_) => &[T_PNG],
            Self::Files(_) => &[T_URI_LIST, T_COPIED_FILES],
        }
    }

    /// target 原子名 → 应答字节(未知/不支持 = None,调用方按协议拒绝
    /// 应答:SelectionNotify 回 property=None)。STRING/TEXT/text/plain
    /// 同携 UTF-8 字节(现代客户端无碍;latin1 严格读取方为极边角)。
    pub(crate) fn data_for_target(&self, target: &str) -> Option<Vec<u8>> {
        match self {
            Self::Text(t) => match target {
                T_UTF8 | T_STRING | T_TEXT | T_TEXT_PLAIN => Some(t.as_bytes().to_vec()),
                _ => None,
            },
            Self::Png(b) => (target == T_PNG).then(|| b.clone()),
            Self::Files(uris) => match target {
                T_URI_LIST => Some(uri_list_bytes(uris)),
                T_COPIED_FILES => {
                    Some(format!("copy\n{}\n", uris.join("\n")).into_bytes())
                }
                _ => None,
            },
        }
    }
}

/// text/uri-list 字节面(条目序换行分隔 + 收尾换行,RFC 2483 惯例)。
fn uri_list_bytes(uris: &[String]) -> Vec<u8> {
    let mut s = uris.join("\n");
    s.push('\n');
    s.into_bytes()
}

// ---------------------------------------------------------------------------
// 位图形态归一(纯缝 + image 后端;T10 自 clipx11 上移三平台共用:位图
// 条目模型恒 DIB,线上写回恒 PNG。消费面 = clipx11/clipwayland(Linux)
// 与 clipmac(macos)捕获/写回两侧)
// ---------------------------------------------------------------------------

/// PNG → DIB(捕获面;image 解码 → **规范式编码** → 剥 14 字节文件头——位图
/// 条目模型 `image_dib` 恒 DIB,Windows CF_DIB 同域)。解不开 = None
/// (落空前进偏好序,不造坏条目)。V4-3 T8 起 Linux 层消费,T10 起
/// macOS 层(clipmac)同缝——自 clipx11 上移本模块(三平台共用域)。
/// R2 实机修:输出过 [`canonical_dib`](恒 24bpp 经典 40 头规范式)——
/// 三平台对同图必须产出**同字节** DIB,否则 id 逐跳漂移(见该函数注)。
pub(crate) fn png_to_dib(png: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(png).ok()?;
    let mut bmp = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(img.to_rgb8())
        .write_to(&mut bmp, image::ImageFormat::Bmp)
        .ok()?;
    bmp.into_inner().get(14..).map(<[u8]>::to_vec)
}

/// DIB → 规范式 DIB(R2 实机「剪切板内容循环增加」根修):三平台各自
/// 的原生图形态(Windows 应用 CF_DIB 任意 bpp/头型、Linux/mac 归一 BMP)
/// 对**同一张图**产出的字节不同 → `image_entry_id = sha256(DIB)` 逐跳
/// 漂移 → 对端回声抑制(同 id 判定)恒 miss → 每次同步落地都被当「新
/// 复制」回捕再广播,两台在线桌面互弹同一张图成死循环(实锚:29 条同
/// 图条目两 origin 交替)。规范式 = 解码 → 恒 `to_rgb8()` → 24bpp BMP
/// 编码(经典 40 字节 BITMAPINFOHEADER——`image` 库 32bpp 会落 V4 头
/// 108 字节,破全库 BM 头偏移 54 约定,故规范式取 24bpp;alpha 面
/// 剪贴板位图罕见不透明外场景,取舍记录在案)→ 剥文件头:同像素恒同
/// 字节(编码器纯函数),id 全端稳定;幂等(规范式的规范式 = 自身)。
/// 解不开 = None。
pub(crate) fn canonical_dib(dib: &[u8]) -> Option<Vec<u8>> {
    let img = dib_to_png(dib)?;
    let decoded = image::load_from_memory(&img).ok()?;
    let mut bmp = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(decoded.to_rgb8())
        .write_to(&mut bmp, image::ImageFormat::Bmp)
        .ok()?;
    bmp.into_inner().get(14..).map(<[u8]>::to_vec)
}

/// DIB 像素区字节偏移(相对 DIB 起点即 BITMAPINFOHEADER 起点):已知
/// 头型 biSize ∈ {40,52,56,64,108,124} → 14+biSize 基准,再叠 8bpp 及
///以下调色板(clrUsed×4,0 视为 2^bpp 全表)与 40 头 + BI_BITFIELDS(3)
/// 的 12 字节通道掩码;未知头型 = None(落空语义,不造坏条目)。R2 第二
/// 现场根修:WinForms/GDI+ 写 CF_DIB 带 V5/V4 头,合成面硬编码 54 会把
/// 头尾零段当像素读成黑图。
fn dib_pixel_offset(dib: &[u8]) -> Option<usize> {
    let hdr = u32::from_le_bytes(dib.get(0..4)?.try_into().ok()?) as usize;
    if !matches!(hdr, 40 | 52 | 56 | 64 | 108 | 124) || dib.len() < hdr {
        return None;
    }
    let bpp = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?) as usize;
    let comp = u32::from_le_bytes(dib.get(16..20)?.try_into().ok()?) as usize;
    let mut off = hdr;
    if comp == 3 && hdr == 40 {
        off += 12; // 掩码随 40 头外置
    }
    if bpp <= 8 {
        let clr = u32::from_le_bytes(dib.get(32..36)?.try_into().ok()?) as usize;
        off += clr.max(1 << bpp) * 4; // clrUsed=0 → 全表
    }
    Some(off)
}

/// DIB → BMP 文件字节(BM 头合成;像素偏移随头型动态——见
/// [`dib_pixel_offset`])。三平台共用合成面:capture 缩略、dib_to_png
/// 写回。解不开(短读/未知头型)= None。
pub(crate) fn bmp_file_wrap(dib: &[u8]) -> Option<Vec<u8>> {
    let off = dib_pixel_offset(dib)?;
    let mut bmp = Vec::with_capacity(dib.len() + 14);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((dib.len() + 14) as u32).to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&((off + 14) as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

/// DIB → PNG(写回归一;BM 头合成 → 解码 → PNG 编码——spec 写入语义
/// 「图片=image/png(PNG 归一)」;合成面与 clipwin `build_image_entry`
/// 的 BM 头同构)。解不开 = None(写回跳过,不覆写用户现行板)。T10 起
/// 自 clipx11 上移本模块(三平台共用域,clipmac 写回同缝)。
pub(crate) fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let bmp = bmp_file_wrap(dib)?;
    let img = image::load_from_memory(&bmp).ok()?;
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::{
        canonical_dib, dib_to_png, file_uri_to_path, parse_copied_files, path_to_file_uri,
        percent_decode, png_to_dib, target_preference, uri_list_paths, ClipPayload, TargetKind,
        T_COPIED_FILES, T_PNG, T_STRING, T_TEXT, T_TEXT_PLAIN, T_URI_LIST, T_UTF8,
    };
    use std::io::Cursor;
    use std::path::{Path, PathBuf};

    /// R2 实机修钉面:规范式 DIB 跨形态稳定 + 幂等 + 输出恒可解。
    /// 实锚:三平台各自原生形态对同图字节不同 → id 逐跳漂移 → 跨端
    /// 乒乓循环(29 条同图两 origin 交替)。规范式 = 同像素恒同字节。
    #[test]
    fn canonical_dib_cross_form_and_idempotent() {
        // 同一张 3x2 图:RGB PNG 与 RGBA PNG 两种来源(不同 color type)
        let (w, h) = (3u32, 2u32);
        let px = |x: u32, y: u32| image::Rgb([(x * 70) as u8, (y * 90) as u8, 128]);
        let rgb_img = image::RgbImage::from_fn(w, h, px);
        let mut rgb_png = Cursor::new(Vec::new());
        super::DynamicImage::ImageRgb8(rgb_img.clone())
            .write_to(&mut rgb_png, image::ImageFormat::Png)
            .unwrap();
        let mut rgba_png = Cursor::new(Vec::new());
        let rgba = image::DynamicImage::ImageRgb8(rgb_img.clone()).to_rgba8();
        super::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut rgba_png, image::ImageFormat::Png)
            .unwrap();
        assert_ne!(&rgb_png.get_ref(), &rgba_png.get_ref(), "两源 PNG 字节确不同(前提)");
        let d_rgb = png_to_dib(&rgb_png.into_inner()).expect("RGB PNG 归一");
        let d_rgba = png_to_dib(&rgba_png.into_inner()).expect("RGBA PNG 归一");
        assert_eq!(d_rgb, d_rgba, "跨 color type 同像素 → 同规范式 DIB(循环根修)");
        // 幂等:规范式的规范式 = 自身
        assert_eq!(canonical_dib(&d_rgb).unwrap(), d_rgb, "幂等");
        // 24bpp DIB 路径(Windows 应用形态,BM 头合成可解)也归一同字节
        let mut bmp24 = Cursor::new(Vec::new());
        super::DynamicImage::ImageRgb8(rgb_img)
            .write_to(&mut bmp24, image::ImageFormat::Bmp)
            .unwrap();
        let dib24 = &bmp24.into_inner()[14..];
        assert_eq!(canonical_dib(dib24).unwrap(), d_rgb, "24bpp DIB → 同规范式");
        // 规范式输出恒可解回 PNG(写回臂继续可用)
        assert!(dib_to_png(&d_rgb).is_some(), "规范式可解(写回面)");
        // 畸形:None(不造坏条目)
        assert!(canonical_dib(&[1u8; 8]).is_none());
    }

    /// R2 第二现场(WinForms/GDI+ 写 CF_DIB 带 BITMAPV5HEADER 124 字节 /
    /// V4 108 字节头):BM 合成像素偏移必须随头型走——硬编码 54 会把
    /// 头尾零段当像素读成黑图(实锚:公司电脑回捕自广播图全黑 4773/4800
    /// 字节差异,裸 CF_DIB 字节完好 4334/4800 非零)。跨头型同像素 →
    /// 同规范式 → 同 id(残环根修:旧端 V5 裸形态进板去重)。
    #[test]
    fn dib_to_png_v5_v4_header_pixels_follow_offset() {
        let (w, h) = (3u32, 2u32);
        let px = |x: u32, y: u32| image::Rgb([(x * 70 + 5) as u8, (y * 90 + 7) as u8, 200]);
        let img = image::RgbImage::from_fn(w, h, px);
        let mut bmp = Cursor::new(Vec::new());
        super::DynamicImage::ImageRgb8(img)
            .write_to(&mut bmp, image::ImageFormat::Bmp)
            .unwrap();
        let canonical = canonical_dib(&bmp.get_ref()[14..]).expect("40 头规范式前提");

        // 以同一像素区重排成 V5(124)/V4(108) 头 DIB:前 40 字段照抄,余零
        let pixels = &canonical[40..];
        for hdr_sz in [124usize, 108] {
            let mut v = vec![0u8; hdr_sz];
            v[..40].copy_from_slice(&canonical[..40]);
            v[0..4].copy_from_slice(&(hdr_sz as u32).to_le_bytes());
            v.extend_from_slice(pixels);
            let got = canonical_dib(&v).unwrap_or_else(|| panic!("{hdr_sz} 头 DIB 解不开"));
            assert_eq!(
                got, canonical,
                "{hdr_sz} 头同像素 → 同规范式(偏移 14+{hdr_sz})"
            );
        }
        // 未知头型(如 66):落空 None,不造坏条目
        let mut odd = vec![0u8; 66];
        odd[..40].copy_from_slice(&canonical[..40]);
        odd[0..4].copy_from_slice(&66u32.to_le_bytes());
        odd.extend_from_slice(pixels);
        assert!(canonical_dib(&odd).is_none(), "未知头型按落空语义");
    }

    fn names(prefs: &[(TargetKind, &'static str)]) -> Vec<&'static str> {
        prefs.iter().map(|(_, t)| *t).collect()
    }

    /// 偏好序(brief Step 1:files → image → text,与 Windows 三序同构;
    /// files 内 gnome-copied-files 先于 text/uri-list;文字族内
    /// UTF8_STRING → STRING → TEXT 取首个在场)。
    #[test]
    fn preference_order_files_image_text() {
        // 全在场:copied-files → uri-list → png → utf8
        let all: Vec<String> = [
            T_UTF8, T_STRING, T_TEXT, T_PNG, T_URI_LIST, T_COPIED_FILES, "TIMESTAMP",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            names(&target_preference(&all)),
            vec![T_COPIED_FILES, T_URI_LIST, T_PNG, T_UTF8],
            "全在场 = 完整偏好序"
        );
        // 只有 uri-list + png + utf8(files 退 uri-list)
        let mid: Vec<String> = [T_UTF8, T_PNG, T_URI_LIST]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            names(&target_preference(&mid)),
            vec![T_URI_LIST, T_PNG, T_UTF8],
            "copied-files 缺席 = uri-list 领文件臂"
        );
        // 只有位图与文字
        let pi: Vec<String> = [T_UTF8, T_PNG].iter().map(|s| s.to_string()).collect();
        assert_eq!(names(&target_preference(&pi)), vec![T_PNG, T_UTF8]);
        // 只有文字
        let t1: Vec<String> = [T_STRING, T_UTF8].iter().map(|s| s.to_string()).collect();
        assert_eq!(names(&target_preference(&t1)), vec![T_UTF8], "UTF8 先于 STRING");
        let t2: Vec<String> = [T_TEXT, T_STRING].iter().map(|s| s.to_string()).collect();
        assert_eq!(names(&target_preference(&t2)), vec![T_STRING], "STRING 先于 TEXT");
        // 无关原子 / 空表 → 空序(无可请求)
        assert!(target_preference(&["TIMESTAMP".to_string()]).is_empty());
        assert!(target_preference(&[]).is_empty());
    }

    /// gnome-copied-files copy 门(brief Step 1):copy 收、cut 拒收、
    /// 未知动作拒收、缺失动作拒收;URI 表剥空行。
    #[test]
    fn copied_files_copy_only_gate() {
        assert_eq!(
            parse_copied_files("copy\nfile:///home/x/a.txt\nfile:///home/x/b.txt\n"),
            Some(vec![
                "file:///home/x/a.txt".to_string(),
                "file:///home/x/b.txt".to_string()
            ]),
            "copy 门放行,双 URI 按行"
        );
        // cut 拒收(移动语义不入超级剪切板)
        assert_eq!(
            parse_copied_files("cut\nfile:///home/x/a.txt\n"),
            None,
            "cut 必拒收"
        );
        // 未知动作 / 空输入 / 有 URI 无动作行
        assert_eq!(parse_copied_files("link\nfile:///a"), None, "未知动作拒收");
        assert_eq!(parse_copied_files(""), None, "空输入拒收");
        assert_eq!(parse_copied_files("file:///no-action"), None, "无动作行拒收");
        // copy 无 URI 行 = 空表(合法形态,调用方剔空不捕获)
        assert_eq!(parse_copied_files("copy\n"), Some(Vec::new()));
        assert_eq!(parse_copied_files("copy"), Some(Vec::new()));
        // CRLF 兼容(有些写方带 \r)
        assert_eq!(
            parse_copied_files("copy\r\nfile:///a\r\n"),
            Some(vec!["file:///a".to_string()]),
            "\\r 剥除"
        );
    }

    /// text/uri-list 解析:注释行/空行跳过、多 URI 保序、非 file scheme
    /// 与异机 host 跳过、百分号解码还原路径。
    #[test]
    fn uri_list_parse_and_filter() {
        let body = "# comment line\n\
                    file:///home/u/%E6%8A%A5%E5%91%8A.txt\n\
                    \n\
                    file://localhost/tmp/plain%20name.png\r\n\
                    file://evil-host/remote.txt\n\
                    http://example.com/x\n\
                    file:///tmp/end.bin\n";
        assert_eq!(
            uri_list_paths(body),
            vec![
                PathBuf::from("/home/u/报告.txt"),
                PathBuf::from("/tmp/plain name.png"),
                PathBuf::from("/tmp/end.bin"),
            ],
            "注释/空行/异机/异 scheme 全滤,UTF-8 与空格解码还原"
        );
        // 空输入 → 空表
        assert!(uri_list_paths("").is_empty());
        assert!(uri_list_paths("#only comment\n").is_empty());
        // file://host 无路径段 → 跳过
        assert!(uri_list_paths("file://host\n").is_empty());
    }

    /// file_uri_to_path:host 面(空 = 本机,localhost = 本机,其余拒);
    /// 无路径 = None;非法 `%` 序列原样保留。
    #[test]
    fn file_uri_host_gate() {
        assert_eq!(
            file_uri_to_path("file:///abs/x.txt"),
            Some(PathBuf::from("/abs/x.txt")),
            "空 host = 本机"
        );
        assert_eq!(
            file_uri_to_path("file://localhost/abs/y"),
            Some(PathBuf::from("/abs/y")),
            "localhost = 本机"
        );
        assert_eq!(file_uri_to_path("file://other/abs/z"), None, "异机 host 拒");
        assert_eq!(file_uri_to_path("file://host"), None, "无路径段拒");
        assert_eq!(file_uri_to_path("http://x/a"), None, "非 file scheme 拒");
        assert_eq!(file_uri_to_path(""), None);
        // 非法 % 序列原样保留(防御面,不 panic 不吞字符)
        assert_eq!(
            file_uri_to_path("file:///a%zz.txt"),
            Some(PathBuf::from("/a%zz.txt")),
            "非法 % 序原样"
        );
        // 截尾 %(% 在末尾)
        assert_eq!(
            file_uri_to_path("file:///a%"),
            Some(PathBuf::from("/a%")),
            "截尾 % 原样"
        );
    }

    /// 百分号编解码往返:空格/中文/特殊字符经编码→解码还原;unreserved
    /// 与 `/` 直过不编码;逐字节编码面(UTF-8 多字节逐字节 %XX)。
    #[test]
    fn percent_roundtrip() {
        for p in [
            "/tmp/plain.txt",
            "/tmp/has space/文 件 名.png",
            "/tmp/tail~dash-underscore.dot",
            "/日本語/ディレクトリ/报 告.pdf",
        ] {
            let uri = path_to_file_uri(Path::new(p));
            assert!(uri.starts_with("file://"), "URI 前缀: {uri}");
            let back = file_uri_to_path(&uri).expect("自产 URI 必可解");
            assert_eq!(back.to_string_lossy(), p, "往返还原: {uri}");
        }
        // 编码面:空格必为 %20,中文按 UTF-8 字节 %XX
        let uri = path_to_file_uri(Path::new("/a b/c.txt"));
        assert_eq!(uri, "file:///a%20b/c.txt", "空格编码为 %20");
        let uri = path_to_file_uri(Path::new("/文.txt"));
        assert_eq!(uri, "file:///%E6%96%87.txt", "中文按 UTF-8 字节编码");
        // 解码直通面
        assert_eq!(percent_decode("abc123-._~/"), "abc123-._~/", "unreserved 直过");
        assert_eq!(percent_decode("100%"), "100%", "孤 % 保留");
        assert_eq!(percent_decode("%e6%96%87"), "文", "小写 hex 亦解");
    }

    /// 写回载荷 serve 面:文字三原子同字节、image/png 精确、文件双原子
    /// (uri-list 换行表 + gnome-copied-files 恒 copy 前缀)、未知原子
    /// None(paste 端 MULTIPLE/时间戳类探测不悬挂)。
    #[test]
    fn payload_serve_matrix() {
        // 文字
        let t = ClipPayload::Text("回声 text".into());
        assert_eq!(
            t.serveable_targets(),
            &[T_UTF8, T_STRING, T_TEXT, T_TEXT_PLAIN],
            "文字声明四原子(三经典序 + text/plain 兼容别名)"
        );
        for tgt in [T_UTF8, T_STRING, T_TEXT] {
            assert_eq!(
                t.data_for_target(tgt).as_deref(),
                Some("回声 text".as_bytes()),
                "{tgt} 同携 UTF-8 字节"
            );
        }
        // text/plain 兼容别名(serve 面;同携 UTF-8 字节)
        assert_eq!(
            t.data_for_target(T_TEXT_PLAIN).as_deref(),
            Some("回声 text".as_bytes()),
            "text/plain 别名同携 UTF-8 字节"
        );
        // 捕获偏好序不含别名(仅 serve 兼容面;文字族取首个在场)
        let with_alias: Vec<String> = [T_UTF8, T_TEXT_PLAIN, T_TEXT, T_STRING]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            names(&target_preference(&with_alias)),
            vec![T_UTF8],
            "text/plain 不入捕获偏好序(捕获仍三经典序,族内取首个在场)"
        );
        assert_eq!(t.data_for_target("MULTIPLE"), None, "未知原子拒");
        assert_eq!(t.data_for_target("TIMESTAMP"), None);
        // 位图
        let png = b"\x89PNG\r\n\x1a\nfake".to_vec();
        let p = ClipPayload::Png(png.clone());
        assert_eq!(p.serveable_targets(), &[T_PNG]);
        assert_eq!(p.data_for_target(T_PNG).as_deref(), Some(png.as_slice()));
        assert_eq!(p.data_for_target(T_UTF8), None, "位图不应答文字原子");
        // 文件(payload 契约:URI 恒为**已编码** file:// 串——生产面
        // clipx11 三臂都经 path_to_file_uri 编码后入 payload,装配面只
        // 拼字节不再编码;编码面由 percent_roundtrip 单测覆盖)
        let f = ClipPayload::Files(vec![
            "file:///a%20b.txt".into(),
            "file:///%E6%96%87.txt".into(),
        ]);
        assert_eq!(f.serveable_targets(), &[T_URI_LIST, T_COPIED_FILES]);
        assert_eq!(
            f.data_for_target(T_URI_LIST).as_deref(),
            Some("file:///a%20b.txt\nfile:///%E6%96%87.txt\n".as_bytes()),
            "uri-list = 换行分隔 + 收尾换行"
        );
        assert_eq!(
            f.data_for_target(T_COPIED_FILES).as_deref(),
            Some("copy\nfile:///a%20b.txt\nfile:///%E6%96%87.txt\n".as_bytes()),
            "gnome 面 = copy 动作行 + 换行表(写回恒 copy)"
        );
        assert_eq!(f.data_for_target(T_UTF8), None);
    }

    /// 位图形态归一往返(T10 自 clipx11 迁入):2x2 RGB 图经 png→dib→
    /// png 像素保真(dib 直造 BM 头可解;畸形 = None)。Linux 层(T8 起
    /// 消费)与 mac 层(T10)同缝,测试跨平台跑。
    #[test]
    fn png_dib_roundtrip() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(2, 2, |x, y| {
            image::Rgb([(x * 100) as u8, (y * 120) as u8, 77])
        }));
        let mut png = Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).expect("编 PNG");
        let png = png.into_inner();
        let dib = png_to_dib(&png).expect("png→dib");
        assert!(dib.len() >= 40, "DIB 至少 40 字节头");
        let png2 = dib_to_png(&dib).expect("dib→png");
        let back = image::load_from_memory(&png2).expect("往返 PNG 可解");
        assert_eq!((back.width(), back.height()), (2, 2), "尺寸保真");
        assert_eq!(
            back.to_rgb8().into_raw(),
            img.to_rgb8().into_raw(),
            "像素保真"
        );
        // 畸形 DIB = None(写回跳过面)
        assert!(dib_to_png(&[0u8; 8]).is_none());
        assert!(png_to_dib(b"not a png").is_none());
    }
}
