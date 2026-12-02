/// 预览装配单点(V4-1 T20):回环口 URL 组装 + 文件 kind 判定 +
/// PreviewRequest 装配(面板与弹出独立窗共用同一份;brief「URL 组装单点
/// 模块(可测)」)。
///
/// URL 形(brief 钉死):`http://127.0.0.1:{port}/f/{handle}/{face}?t={token}`
/// —face ∈ raw|jpeg|thumb;thumb 另携 `&w=`。鉴权走查询串 `?t=`(V4-1 T20
/// 控制器裁定②,previewer bundle 内 fetch 不带头、`<img>`/`<video>` 直连
/// 更无法携头;EntryThumb 的 Bearer 头缝不动,零回归)。
///
/// kind 判定沿 previewer types(T16 契约十值),扩展名映射表(小写,报告
/// 同表钉面):
/// - image: jpg jpeg png gif bmp webp heic svg tif tiff ico avif(filetype
///   img 词表同源);仅 heic 另开 jpeg 面(HEIC 转码端点,非 HEIC 恒 404,
///   image 查看器 urls.jpeg 优先于 raw——误装即全量图片落重试面);
/// - pdf: pdf;
/// - video: mp4 mkv mov avi webm m4v wmv flv mpg mpeg 3gp(filetype vid
///   词表同源;T21 起真消费:hls 转码面 + 海报帧);
/// - audio: mp3 flac wav aac ogg m4a wma opus(filetype 词表;T21 起真消费:
///   HTML5 raw 直连);
/// - md: md;
/// - text: txt log + 常见代码/数据扩展(text.ts 高亮语言表同域);
/// - 其余(无扩展名/点文件/压缩包/可执行等)→ unsupported(previewer
///   占位面板,raw 在场出「下载后查看」链接)。
///
/// raw 恒装配:全 kind 的占位降级面/下载引导都走它(office 族
/// doc/docx/xls/xlsx/csv/ppt/pptx 2026-12-01 裁定移除预览,落
/// unsupported 占位面+下载引导;kind 表保留分类供图标与 open-as)。
/// 运行时零 import(仅类型引用),测试直驱纯函数。

import type { PreviewKind, PreviewRequest } from "@mtdss/previewer";
import type { FsEntry } from "./browse";
import type { PreviewOpenInfo, PreviewPopoutPayload } from "./daemon";

/// thumb 请求宽(brief 钉死 256;渐进首显面,列表 EntryThumb 各档另有宽)。
export const PREVIEW_THUMB_W = 256;

/// 扩展名 → PreviewKind 映射表(见模块注;小写键,匹配同归小写)。
const KIND_BY_EXT: Readonly<Record<string, PreviewKind>> = {
  // image(filetype img 词表同源)
  jpg: "image",
  jpeg: "image",
  png: "image",
  gif: "image",
  bmp: "image",
  webp: "image",
  heic: "image",
  svg: "image",
  tif: "image",
  tiff: "image",
  ico: "image",
  avif: "image",
  pdf: "pdf",
  // video(filetype vid 词表同源;T21 前占位)
  mp4: "video",
  mkv: "video",
  mov: "video",
  avi: "video",
  webm: "video",
  m4v: "video",
  wmv: "video",
  flv: "video",
  mpg: "video",
  mpeg: "video",
  "3gp": "video",
  // audio(filetype 词表;T21 前占位)
  mp3: "audio",
  flac: "audio",
  wav: "audio",
  aac: "audio",
  ogg: "audio",
  m4a: "audio",
  wma: "audio",
  opus: "audio",
  // office(2026-12-01 裁定移除预览:kind 归 unsupported——表保留映射
  // 仅为 open-as/图标/类型页分类面;previewer router 无对应 case 落占位)
  doc: "unsupported",
  docx: "unsupported",
  xls: "unsupported",
  xlsx: "unsupported",
  csv: "unsupported",
  ppt: "unsupported",
  pptx: "unsupported",
  md: "md",
  // text(txt/log + 常见代码/数据扩展)
  txt: "text",
  log: "text",
  rs: "text",
  ts: "text",
  tsx: "text",
  js: "text",
  mjs: "text",
  cjs: "text",
  jsx: "text",
  py: "text",
  go: "text",
  java: "text",
  kt: "text",
  kts: "text",
  swift: "text",
  c: "text",
  h: "text",
  cpp: "text",
  cc: "text",
  cxx: "text",
  hpp: "text",
  cs: "text",
  rb: "text",
  php: "text",
  sh: "text",
  bash: "text",
  zsh: "text",
  ps1: "text",
  bat: "text",
  json: "text",
  jsonc: "text",
  yml: "text",
  yaml: "text",
  toml: "text",
  ini: "text",
  cfg: "text",
  conf: "text",
  xml: "text",
  html: "html", // sandbox iframe 渲染(2026-12-02 HTML 查看器波;此前走 text 源码)
  css: "text",
  sql: "text",
};

/// 取小写扩展名:最后一个点之后;无点、点在首位(点文件)或点在末尾
/// → null(filetype.extOf 同口径)。
function extOf(name: string): string | null {
  const i = name.lastIndexOf(".");
  if (i <= 0 || i === name.length - 1) return null;
  return name.slice(i + 1).toLowerCase();
}

/// 文件名 → previewer kind(未知扩展名 → unsupported 占位)。
export function previewKindOf(name: string): PreviewKind {
  const ext = extOf(name);
  return (ext != null && KIND_BY_EXT[ext]) || "unsupported";
}

/// 是否 HEIC 源(jpeg 面=HEIC 端点,非 HEIC 恒 404 → 只对 heic 装配)。
export function isHeic(name: string): boolean {
  return extOf(name) === "heic";
}

/// 回环 URL 组装单点:`http://127.0.0.1:{port}/f/{handle}/{face}?t={token}`
/// (thumb 另携 `&w=`;`w` undefined = 不携,face 非 thumb 恒不携;video 面
/// = T15 播放列表路由,段 URI 相对面由 hls.js 自 playlist 解析,零额外组装)。
export function previewLoopbackUrl(
  info: PreviewOpenInfo,
  face: "raw" | "jpeg" | "thumb" | "video/index.m3u8",
  w?: number,
): string {
  let url = `http://127.0.0.1:${info.port}/f/${info.handle}/${face}?t=${info.token}`;
  if (w !== undefined) url += `&w=${w}`;
  return url;
}

/// PreviewRequest 装配(面板挂载与 ⧉ 弹出独立窗共用同一份):kind 路由 +
/// urls(raw 恒携;image 才携 thumb 渐进面,video 才携 thumb 海报帧;仅 heic
/// 才携 jpeg 转码面;video 才携 hls 播放列表面,T21)+
/// meta(名/尺寸,office 帽面与面板文案数据源)。
export function buildPreviewRequest(
  info: PreviewOpenInfo,
  name: string,
  size: number,
  /// r45 封面持久缓存键原料(path|mtime|size);缺席=meta.key 不携
  /// (previewer 跳过缓存,行为=现状)。
  entryKey?: string,
): PreviewRequest {
  const kind = previewKindOf(name);
  const urls: PreviewRequest["urls"] = { raw: previewLoopbackUrl(info, "raw") };
  if (kind === "image") {
    urls.thumb = previewLoopbackUrl(info, "thumb", PREVIEW_THUMB_W);
    if (isHeic(name)) urls.jpeg = previewLoopbackUrl(info, "jpeg");
  } else if (kind === "video") {
    // r35 直读测试轮(用户裁定:撤转码消费)——**不携带 urls.hls** →
    // previewer 视频挂载走原档直连;thumb=海报帧保留(画面打底与转码
    // 无关)。恢复转码 = 恢复下行 hls 赋值即可。
    urls.thumb = previewLoopbackUrl(info, "thumb", PREVIEW_THUMB_W);
  }
  // r45:meta.key 在场=previewer 封面持久缓存键(path|mtime|size)
  const meta: PreviewRequest["meta"] = { name, size };
  if (entryKey !== undefined) meta.key = entryKey;
  return { kind, urls, meta };
}

/// 弹出独立窗载荷装配(V4-1 T20 fix round 1 Important #1 收口:跨语言四段
/// 缝的 TS 侧单点,装配面可测可钉)——`{title, boot:{req, handle}}`,与
/// Rust `preview_popout`(payload.get("title")/.get("boot") → initialization_
/// script 注入)和窗内 `__MTDSS_PREVIEW_BOOT__.req/.handle`(previewer-main)
/// 的字段面逐字对齐;任一侧改名先红 preview.wire.test/previewer-main.test,
/// 不再静默落到窗内「缺少预览参数」防御面。title=窗口标题(文件名钉面);
/// boot.req=buildPreviewRequest 同源装配(URL 携 ?t=);boot.handle=该窗
/// 名下句柄引用(窗关即 previewClose)。
export function previewPopoutPayload(entry: FsEntry, info: PreviewOpenInfo): PreviewPopoutPayload {
  return {
    title: entry.name,
    boot: {
      req: buildPreviewRequest(
        info, entry.name, entry.size,
        `${entry.path}|${entry.mtime_ms}|${entry.size}`),
      handle: info.handle,
    },
  };
}
