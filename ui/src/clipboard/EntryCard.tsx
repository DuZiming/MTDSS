/// 剪切板条目卡面(V4-2 Task 12):当前页叠卡的单张卡(文字/文件两形态)。
/// 头部 = 设备徽章(64 色板点 + 名)+ 相对时间 + kind/size 徽章
/// (entrySubtitle zh 单源);文字卡 = 多行预览(list 页 4 KiB 帽截断附
/// 省略号);文件卡 = ≤4 缩略图(懒取 getThumb,会话级缓存)+「+N」块 +
/// 文件名行 + 总大小行;底部叠缝条 = 设备 · 相对时间 · kind 一行小字——
/// 卡在后面时只有这 12px 底边露出(叠卡深度/位移由 CurrentPage 摆,本件
/// 只画满幅卡面)。
///
/// 右下双动作钮(R1 拆分,V4-2 R2 落 UI):「复制」(IcCopy,copyEntry=
/// 仅写系统剪切板)「设为最新」(IcToTop,makeNewest=置顶不写剪切板)——
/// icon-only 28px,tooltip 走 title(窗壳无 App.css 的既有 tooltip 纪律
/// 同 Toolbar tb-icon-btn);ClipActionButtons 导出供历史页展开行复用。
/// 设为最新钮 canMakeNewest=false 隐藏(当前页叠卡顶卡即最新;历史页
/// 展开行恒双钮)。
///
/// 样式纪律沿 ClipboardWindow 壳:React 内联样式 + themes.css 令牌,零新造
/// 字面色;缩略图 `<img src=data:image/jpeg;base64,…>`(CSP img-src data:
/// 已放行),取失败/缺位 → 类型淡染占位方块(fileTypeTintKey →
/// --icon-tint-* color-mix 淡底 + IcFileTyped 页形,App.css color-mix 同炉;
/// generic 无专属 token,回退页缘色,icons.tsx TINT_FILL 同款裁定)。
/// 缩略格机件(ThumbTile/TintedTile,含会话级缩略图缓存)Task 13 起
/// 导出供历史页展开行复用——本体零行为改动。
import { useEffect, useState, type CSSProperties, type ReactNode } from "react";
import { useTranslation } from "react-i18next";

import EntryThumb from "../components/EntryThumb";
import { IcCopy, IcFileTyped, IcFolder, IcToTop, type IconTintKey } from "../components/icons";
import { entrySubtitle, humanSize, relTime } from "../lib/clipboardui";
import { getThumb, type WireEntry, type WireEntryFile } from "../lib/clipboardwire";
import { fileTypeTintKey, type FileTypeTintKey } from "../lib/filetype";

/// 文件卡缩略图上限(spec §5「≤4 缩略图」)。
const THUMB_MAX = 4;

/// 文件名行最多点名数(超出走省略号;总数在徽章/大小行另有)。
const NAME_PREVIEW = 3;

/// tintKey → 淡染底色变量(generic/folder 无专属 --icon-tint-*,回退页缘
/// 色——icons.tsx TINT_FILL generic 臂同源裁定;文件条目不涉 folder)。
function tintVar(tint: FileTypeTintKey): string {
  return tint === "generic" || tint === "folder"
    ? "var(--icon-file-edge)"
    : `var(--icon-tint-${tint})`;
}

// ---------- 缩略图懒取(会话级模块缓存) ----------

/// 缓存上界(FIFO 修剪):长驻窗面不再无界——400 键 ≈ 每张几 KB base64
/// 共约 1-2 MB,窗口常开也不累积超此;Map 迭代序=插入序,删最旧即可。
const THUMB_CACHE_CAP = 400;

/// 缓存(模块级,key=`${id}:${index}`):值 = dataURL 的在途/已决 Promise。
/// **同步入缓**——并发调用共享同一 Promise,天然去重;**失败即出缓**
/// (catch 内 delete):瞬时 daemon 抖动不毒化格位,后续渲染重试,成功
/// 才长驻(缩略图按 (id,index) 不可变,成功缓存无失效面)。export 仅面
/// 扩(粘贴传输小窗 R3b 文件行懒缩略复用同一会话缓存,零行为改动)。
const thumbCache = new Map<string, Promise<string | null>>();

export function fetchThumb(id: string, index: number): Promise<string | null> {
  const key = `${id}:${index}`;
  const hit = thumbCache.get(key);
  if (hit != null) return hit;
  const p = getThumb(id, index)
    .then((r) => `data:image/jpeg;base64,${r.jpeg_b64}`)
    .catch(() => {
      thumbCache.delete(key); // 失败不缓存:出格位,下次渲染重试
      return null;
    });
  thumbCache.set(key, p);
  while (thumbCache.size > THUMB_CACHE_CAP) {
    const oldest = thumbCache.keys().next().value;
    if (oldest == null || oldest === key) break; // 自卫:不删本请求
    thumbCache.delete(oldest);
  }
  return p;
}

/// 单格缩略图装载:挂载即取(叠卡每张 ≤4 格,窗 420px 可见面小,无需
/// IntersectionObserver 门);迟火经 live 守卫丢弃,卸载不落态。
function useThumb(id: string, index: number): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    void fetchThumb(id, index).then((u) => {
      if (live) setUrl(u);
    });
    return () => {
      live = false;
    };
  }, [id, index]);
  return url;
}

// ---------- 样式(内联 + token) ----------

const cardStyle: CSSProperties = {
  width: "100%",
  height: "100%",
  display: "flex",
  flexDirection: "column",
  background: "var(--surface)",
  borderRadius: 10,
  border: "1px solid var(--hair)",
  boxShadow: "var(--shadow-card)",
  overflow: "hidden",
};

const bodyStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  overflow: "hidden",
  padding: "12px 14px 8px",
  display: "flex",
  flexDirection: "column",
  gap: 8,
};

const headRowStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 6,
  minWidth: 0,
};

const dotStyle: CSSProperties = {
  width: 8,
  height: 8,
  borderRadius: "50%",
  flexShrink: 0,
};

const deviceNameStyle: CSSProperties = {
  fontSize: 12.5,
  fontWeight: 600,
  color: "var(--text)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
  minWidth: 0,
};

const timeStyle: CSSProperties = {
  fontSize: 11.5,
  color: "var(--muted)",
  marginLeft: "auto",
  flexShrink: 0,
};

/// 最新卡 NEW 小字(R4p 用户选型 G):accent 色紧跟设备名,与放大圆点
/// 连读成「这条是新的」。
const newWordStyle: CSSProperties = {
  fontSize: 10,
  fontWeight: 700,
  letterSpacing: 1,
  color: "var(--accent)",
  flexShrink: 0,
};

const chipStyle: CSSProperties = {
  alignSelf: "flex-start",
  fontSize: 11,
  color: "var(--muted)",
  background: "var(--sel)",
  borderRadius: 999,
  padding: "2px 10px",
  maxWidth: "100%",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
};

const textPreviewStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  margin: 0,
  fontSize: 13,
  lineHeight: 1.6,
  color: "var(--text)",
  whiteSpace: "pre-wrap",
  wordBreak: "break-word",
  overflow: "hidden",
  display: "-webkit-box",
  WebkitLineClamp: 6,
  WebkitBoxOrient: "vertical",
};

const thumbRowStyle: CSSProperties = {
  display: "flex",
  gap: 8,
  flexShrink: 0,
  overflow: "hidden",
};

/// 格 64px:满配 5 格(4 图 +「+N」)在 420px 窗幅卡身(~366px 内容宽)
/// 内恰可容(5×64+4×8=352);72px 会把「+N」裁出卡外。
const tileSize = 64;
const tileBaseStyle: CSSProperties = {
  width: tileSize,
  height: tileSize,
  borderRadius: 8,
  border: "1px solid var(--hair)",
  overflow: "hidden",
  display: "flex",
  alignItems: "center",
  justifyContent: "center",
  flexShrink: 0,
};

/// 裸格(R4n#3):无底色无边框(缩略图自带圆角裁切;图标裸立,与
/// 主页面平铺同观感)。
const bareTileStyle: CSSProperties = {
  width: tileSize,
  height: tileSize,
  borderRadius: 8,
  overflow: "hidden",
  display: "flex",
  alignItems: "center",
  justifyContent: "center",
  flexShrink: 0,
};

const moreTileStyle: CSSProperties = {
  ...tileBaseStyle,
  background: "var(--rowhair)",
  fontSize: 15,
  fontWeight: 600,
  color: "var(--muted)",
};

const namesLineStyle: CSSProperties = {
  fontSize: 12,
  color: "var(--muted)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
  minWidth: 0,
};

const sizeLineStyle: CSSProperties = {
  fontSize: 11.5,
  color: "var(--muted)",
  flexShrink: 0,
};

/// 右下双动作钮(R2):28px 方位 icon-only,transparent 底 + muted 色,
/// tooltip/aria-label=动作词(title=窗壳 tooltip 纪律);在途禁点防重入。
const clipActionBtnStyle: CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  justifyContent: "center",
  width: 28,
  height: 28,
  flexShrink: 0,
  border: "none",
  borderRadius: 6,
  padding: 0,
  background: "transparent",
  color: "var(--muted)",
  cursor: "pointer",
};

const clipActionBusyStyle: CSSProperties = {
  ...clipActionBtnStyle,
  opacity: 0.55,
  cursor: "default",
};

const actionRowStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  justifyContent: "flex-end",
  gap: 4,
  flexShrink: 0,
  // R4n#1 根修:margin-top auto 把按钮行钉到卡底——文件卡内容无
  // flex-1 撑开(文字卡有),此前按钮悬在内容下方,方卡下尤显错位。
  margin: "auto -4px -2px",
};


// ---------- 子件 ----------

/// 占位方块(缩略图缺位/缺图):对应文件类型淡染底 + 角标页形。
/// export 仅面扩(HistoryPage 展开行懒缩略格复用,零行为改动)。
export function TintedTile({ name, bare }: { name: string; bare?: boolean }) {
  // R4m 图标统一面:目录行(尾分隔符,V3-3 波 4 目录行形态)= 文件夹
  // 图标,与主页面平铺/列表同语义。R4n#3:bare 档=裸格大图标(卡片/
  // 弹窗回退格);缺省档(历史页)旧观感不动。
  const isDir = name.endsWith("/") || name.endsWith("\\");
  if (bare) {
    return (
      <span style={bareTileStyle} title={name}>
        {isDir ? <IcFolder size={42} /> : <IcFileTyped tintKey={fileTypeTintKey(name, false) as IconTintKey} size={38} />}
      </span>
    );
  }
  if (isDir) {
    return (
      <span style={{ ...tileBaseStyle, background: "var(--rowhair)" }} title={name}>
        <IcFolder size={22} />
      </span>
    );
  }
  const tint = fileTypeTintKey(name, false);
  return (
    <span
      style={{
        ...tileBaseStyle,
        background: `color-mix(in srgb, ${tintVar(tint)} 10%, var(--rowhair))`,
      }}
      title={name}
    >
      <IcFileTyped tintKey={tint as IconTintKey} size={22} />
    </span>
  );
}

/// 单格缩略图:得图出图,缺图落类型淡染占位方块。
/// export 仅面扩(HistoryPage 展开行文件清单复用,零行为改动)。
export function ThumbTile({ id, index, name }: { id: string; index: number; name: string }) {
  const url = useThumb(id, index);
  if (url != null) {
    return (
      <span style={{ ...tileBaseStyle, background: "var(--rowhair)" }}>
        <img
          src={url}
          alt=""
          draggable={false}
          style={{ width: "100%", height: "100%", objectFit: "cover", display: "block" }}
        />
      </span>
    );
  }
  return <TintedTile name={name} />;
}

// ---------- 主件 ----------

/// 右下双动作钮(导出,R1 拆分语义的共享落面):「复制」恒显;「设为最
/// 新」canMakeNewest=false 隐藏(当前页叠卡顶卡即最新);busy 在途双钮
/// 禁点。当前页卡身与历史页展开行两处消费(同词面同语义,单源)。
export function ClipActionButtons({
  id,
  canMakeNewest = true,
  busy = false,
  onCopy,
  onMakeNewest,
}: {
  id: string;
  /// 设为最新钮显隐(叠卡顶卡 false;缺省 true=历史页展开行恒显)。
  canMakeNewest?: boolean;
  /// 任一动作在途:双钮禁点(单槽防重入)。
  busy?: boolean;
  onCopy(id: string): void;
  onMakeNewest(id: string): void;
}) {
  const { t } = useTranslation();
  return (
    <div style={actionRowStyle}>
      <button
        type="button"
        style={busy ? clipActionBusyStyle : clipActionBtnStyle}
        disabled={busy}
        title={t("clipact.copy")}
        aria-label={t("clipact.copy")}
        onClick={() => onCopy(id)}
      >
        <IcCopy size={15} />
      </button>
      {canMakeNewest && (
        <button
          type="button"
          style={busy ? clipActionBusyStyle : clipActionBtnStyle}
          disabled={busy}
          title={t("clipact.makeNewest")}
          aria-label={t("clipact.makeNewest")}
          onClick={() => onMakeNewest(id)}
        >
          <IcToTop size={15} />
        </button>
      )}
    </div>
  );
}

export default function EntryCard({
  entry,
  now,
  deviceName,
  dotColor,
  isNewest = false,
  onPreviewFile,
  canMakeNewest = true,
  actionBusy = false,
  onCopy,
  onMakeNewest,
}: {
  entry: WireEntry;
  /// 相对时间基准(页面装载/刷新时刻,CurrentPage 下发;不取 Date.now()
  /// 避免每次渲染抖动)。
  now: number;
  /// 设备显示名(devices 快照投影;未知设备回退 id,CurrentPage 装配)。
  deviceName: string;
  /// R4p G 方案:最新卡标记(圆点换 accent 放大 + NEW 跟随)。
  isNewest?: boolean;
  /// R4u 用户钦定:图/视频缩略格点击展开预览(preview_popout)。
  onPreviewFile?: (f: WireEntryFile) => void;
  /// 设备徽章点色(64 色板 deviceColorMap;未知设备回退 --muted)。
  dotColor: string;
  /// 设为最新钮显隐(当前页叠卡顶卡=最新,false 隐藏;R2)。
  canMakeNewest?: boolean;
  /// 动作在途(复制/设为最新任一;页面级单槽下发,双钮禁点)。
  actionBusy?: boolean;
  onCopy(id: string): void;
  onMakeNewest(id: string): void;
}) {
  const time = relTime(entry.last_copied_ms, now);

  return (
    <div style={cardStyle}>
      <div style={bodyStyle}>
        <div style={headRowStyle}>
          <span
            style={{
              ...dotStyle,
              background: isNewest ? "var(--accent)" : dotColor,
              width: isNewest ? 9 : dotStyle.width,
              height: isNewest ? 9 : dotStyle.height,
            }}
            aria-hidden="true"
          />
          <span style={deviceNameStyle}>{deviceName}</span>
          {isNewest && <span style={newWordStyle}>NEW</span>}
          <span style={timeStyle}>{time}</span>
        </div>
        <span style={chipStyle}>{entrySubtitle(entry)}</span>
        {entry.kind === "text" ? (
          <p style={textPreviewStyle}>
            {entry.text ?? ""}
            {entry.text_truncated ? "…" : ""}
          </p>
        ) : entry.kind === "image" ? (
          <ImageCardBody entry={entry} />
        ) : (
          <FileCardBody entry={entry} onPreviewFile={onPreviewFile} />
        )}
        <ClipActionButtons
          id={entry.id}
          canMakeNewest={canMakeNewest}
          busy={actionBusy}
          onCopy={onCopy}
          onMakeNewest={onMakeNewest}
        />
      </div>
    </div>
  );
}

/// 卡片缩略格(R4n 图标统一面):tileBaseStyle 盒 + EntryThumb cover
/// 形态——与弹窗行/主页面平铺同一取数链(preview_open 回环)。
/// 位图卡身(R5 用户钦定「只有一个,居中渲染」):thumbs[0](JPEG,与
/// 同步通道同源)等比居中撑满内容区;缺图兜底图标格(位图无文件路径,
/// 不接预览链——卡片本身即全图)。
function ImageCardBody({ entry }: { entry: WireEntry }) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    void fetchThumb(entry.id, 0).then((u) => {
      if (live) setUrl(u);
    });
    return () => {
      live = false;
    };
  }, [entry.id]);
  if (url == null) {
    return (
      <span
        style={{
          ...bareTileStyle,
          width: 84,
          height: 84,
          margin: "auto",
          background: "transparent",
        }}
        aria-hidden="true"
      >
        <IcFileTyped tintKey="img" size={40} />
      </span>
    );
  }
  return (
    <img
      src={url}
      alt=""
      draggable={false}
      style={{
        width: "100%",
        height: "100%",
        objectFit: "contain",
        display: "block",
      }}
    />
  );
}

/// 图/视频扩展判定(预览可开面;与 EntryThumb.thumbWanted 同口径)。
function previewable(f: { name: string; is_dir?: boolean }): boolean {
  if (f.is_dir) return false;
  const tint = fileTypeTintKey(f.name, false);
  return tint === "img" || tint === "vid";
}

function EntryThumbTile({
  file,
  device,
  onPreview,
}: {
  file: { name: string; size: number; path?: string; is_dir?: boolean };
  device: string;
  /// R4u 用户钦定:图/视频格点击展开预览(preview_popout 独立窗)。
  onPreview?: (f: { name: string; size: number; path?: string; is_dir?: boolean }) => void;
}) {
  const canOpen = onPreview != null && previewable(file);
  return (
    // R4n#3 用户钦定:裸格(无底色无边框,与平铺一致)+ 图标加大。
    <span
      style={{ ...bareTileStyle, cursor: canOpen ? "pointer" : undefined }}
      title={file.name}
      onClick={canOpen ? () => onPreview?.(file) : undefined}
    >
      <EntryThumb
        entry={{
          name: file.name,
          path: file.path ?? "",
          size: file.size,
          mtime_ms: 0,
          is_dir: file.is_dir ?? false,
        }}
        device={device}
        w={96}
        iconSize={file.is_dir ? 42 : 38}
        variant="cover"
      />
    </span>
  );
}

/// 文件卡身:≤4 缩略图(有图取图/缺图占位)++N 块 + 文件名行 + 总大小行。
function FileCardBody({
  entry,
  onPreviewFile,
}: {
  entry: WireEntry;
  onPreviewFile?: (f: WireEntryFile) => void;
}) {
  const tiles: ReactNode[] = [];
  /// 可见格数 = 收录文件数帽 4(thumbs_n 恒 ≤ files.length——缩略图从
  /// 收录文件生成;防御双卫:越界格按占位处理,不取不炸)。
  const shown = Math.min(THUMB_MAX, entry.files.length);
  for (let i = 0; i < shown; i += 1) {
    const f = entry.files[i];
    const name = f?.name ?? "";
    // R4n 图标统一面:与弹窗/平铺同款 EntryThumb(目录=文件夹/图视频=
    // preview_open 真缩略图/其余=类型图标);path 缺席(旧 daemon 投影)
    // 回退 TintedTile 淡染方块。
    tiles.push(
      f?.path != null ? (
        <EntryThumbTile key={i} file={f} device={entry.origin_device} onPreview={onPreviewFile} />
      ) : (
        <TintedTile key={i} name={name} bare />
      ),
    );
  }
  /// +N 块:总数(truncated_total 权威,缺省 thumbs_n)超出可见 4 格的
  /// 余数——截断条目 thumbs_n 可能 ≤4 但总数上百,同样要露(spec §2 验收
  /// 线 2b「复制 >64 个文件→卡片显截断『64/N』」的卡面落点)。
  const total = entry.truncated_total ?? entry.thumbs_n;
  const more = Math.max(0, total - THUMB_MAX);
  if (more > 0) tiles.push(<span key="more" style={moreTileStyle}>{`+${more}`}</span>);
  const names = entry.files.slice(0, NAME_PREVIEW).map((f) => f.name).join("、");
  const namesLine =
    names + (entry.files.length > NAME_PREVIEW || entry.truncated_total != null ? "…" : "");
  return (
    <>
      <div style={thumbRowStyle}>{tiles}</div>
      <div style={namesLineStyle}>{namesLine}</div>
      <div style={sizeLineStyle}>{`共 ${humanSize(entry.total_size)}`}</div>
    </>
  );
}
