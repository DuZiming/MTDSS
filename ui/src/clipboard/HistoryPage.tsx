/// 历史页(V4-2 Task 13,spec §5):过滤片(全部/文字/文件,单选)+ 搜索
/// 输入(300ms 尾沿去抖)+ 按天分组列表(今天/昨天/YYYY-MM-DD 粘性组头)+
/// 行展开(文字全文/文件清单+懒缩略格)+ 展开/悬停两路删除 + 复制/设为
/// 最新(R1 拆分,R2 落面)+ 滚动续载(页长 60;offset=位置游标——按原始
/// 页长推进、删除随扣、整拉重立,展示层 id 去重,理由见 loadMore;loaded
/// ≥total 截停)。
///
/// **过滤/搜索分工(钉面)**:kind 片=客户端,对已装载切片即时切换
/// (filterEntries 纯函数,**q 恒传 ""**——本函数的 q 臂对 list 页 4 KiB
/// 预览匹配,而 daemon 对全文匹配;对截断条目客户端复滤会错杀命中落在预
/// 览帽之外的条目);q=daemon 侧,非空才随 listClipboard 下发并从 offset 0
/// 整单重拉(全量 1000 条史内搜,客户端搜不到未装载面)。代价:kind 片只
/// 作用已装载切片,切片深处可能有未装载命中——补**自动续载**:过滤后无
/// 可见行且 loaded<total 时自动拉下一页,直到见命中或耗尽(total≤1000 有
/// 界,零增量置 exhausted 闸防死循环);「无匹配条目」只在真耗尽后落。
///
/// 删除=一键直达(行悬停 ✕ / 展开内 删除钮同 deleteEntry,无确认框——
/// 墓碑跨端生效是产品语义)→ 本地摘行 + total-1,不整单重拉(免滚动跳
/// 位)。复制=copyEntry(仅写系统剪切板,零 store 变更——成 toast 不重拉
/// 不收展开);设为最新=makeNewest(R1 改名自 confirm;置顶不写系统剪切
/// 板,成 toast「剪切板已更新」+整单重拉+收起展开+回顶——条目
/// last_copied_ms 已翻新,置顶后可见)。展开行双动作钮恒双显(任意行皆
/// 可置顶,EntryCard ClipActionButtons 复用)。
///
/// 悬停面:本窗不引 App.css(壳纪律=内联样式+themes.css 令牌),行悬停
/// ✕ 显隐走 JS hover 态(onMouseEnter/Leave;✕ 槽位常驻免跳动,隐态
/// opacity 0 + tabIndex=-1 出 Tab 序)。
/// 滚动位置:续载=尾部追加浏览器不跳;整单重拉仅在 q 变化/设为最新后回顶,
/// refreshKey 触发的后台刷新不回顶(不扰阅读)。全文 getEntry 仅对
/// text_truncated 条目发(非截断 list 页 text 即全文),模块级 FIFO 缓存
/// 帽 50(EntryCard thumbCache 同炉:成功才长驻,展开往返不重取)。
/// 实时合并(Task 14,Review Focus 5):clipboard_changed 去抖节拍
/// mergeTick → 以**当前 q** 拉首页增量 mergeIncoming 并入——不整拉、不
/// 回顶、不收展开(expandedId 按 id,原位更新不破)。头插楔子的解:新
/// 条前置立即可见;位置游标按原始页长推进的语义天然容忍头插(窗内重影
/// 由展示层去重吞、窗后新条照收,T13 注)。参与同一 busy/seq 闸:整拉/
/// 续载在途时**不消耗节拍**(在途操作落地后 effect 重跑再并,事件不丢),
/// 合并自身在途挡续载(两路 setEntries 互斥)。远端删除不做活体摘除
/// (首页增量覆盖不到深处分页,缺席≠已删——mergeIncoming 注;墓碑可见
/// 化走既有整拉路:换签/换 q/设为最新)。
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";

import { ClipActionButtons, fetchThumb, ThumbTile, TintedTile } from "./EntryCard";
import {
  CLIP_LIST_DEFAULT_LIMIT,
  copyEntry,
  deleteEntry,
  getEntry,
  listClipboard,
  makeNewest,
  type ClipFilter,
  type WireEntry,
} from "../lib/clipboardwire";
import { entrySubtitle, filterEntries, groupByDay, humanSize, mergeIncoming, relTime } from "../lib/clipboardui";
import { daemonDevices } from "../lib/daemon";
import type { DeviceInfo } from "../lib/derived";
import { deviceColorMap } from "../lib/favorites";
import { IcFileTyped, IcX, type IconTintKey } from "../components/icons";
import { fileTypeTintKey } from "../lib/filetype";

/// 搜索去抖(尾沿):输入停 300ms 才落 effective q → 重拉。
const SEARCH_DEBOUNCE_MS = 300;
/// 滚动续载触发余量(距底 ≤48px 即拉)。
const LOAD_MORE_MARGIN = 48;
/// 全文缓存帽(FIFO):50 条 ≈ 常用往返全覆盖,窗口常开不累积超此。
const FULL_TEXT_CACHE_CAP = 50;
/// 展开正文/文件名单滚动块高帽(spec:全文块 ~200px 内滚)。
const FULL_BLOCK_MAX_PX = 200;
/// 收起行文件摘要点名数(超出走省略;EntryCard NAME_PREVIEW 同档)。
const NAME_PREVIEW = 3;
/// 页内 toast / 内联错误自清时长(当前页同档)。
const TOAST_TTL_MS = 2000;
const ERR_TTL_MS = 4000;

/// 全文缓存(模块级,key=entry id):getEntry 结果按 id 不可变,成功才入
/// 缓;Map 迭代序=插入序,超帽删最旧。
const fullTextCache = new Map<string, string>();

// ---------- 样式(内联 + token,壳纪律) ----------

const rootStyle: CSSProperties = {
  position: "relative",
  display: "flex",
  flexDirection: "column",
  height: "100%",
  minHeight: 0,
  background: "var(--surface)",
};

const toolStyle: CSSProperties = {
  flexShrink: 0,
  display: "flex",
  alignItems: "center",
  gap: 6,
  padding: "8px 12px",
  borderBottom: "1px solid var(--hair)",
  background: "var(--surface)",
};

const chipBaseStyle: CSSProperties = {
  flexShrink: 0,
  border: "none",
  borderRadius: 999,
  padding: "3px 12px",
  fontSize: 12,
  background: "transparent",
  color: "var(--muted)",
  cursor: "pointer",
};

const chipActiveStyle: CSSProperties = {
  ...chipBaseStyle,
  background: "var(--sel)",
  color: "var(--accent)",
  fontWeight: 600,
};

const searchStyle: CSSProperties = {
  flex: "1 1 auto",
  minWidth: 0,
  height: 26,
  border: "1px solid var(--hair)",
  borderRadius: "var(--rctl)",
  padding: "0 8px",
  fontSize: 12.5,
  background: "var(--surface)",
  color: "var(--text)",
};

const scrollStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  overflowY: "auto",
};

const dayHeadStyle: CSSProperties = {
  position: "sticky",
  top: 0,
  zIndex: 2,
  padding: "7px 14px 4px",
  fontSize: 11,
  fontWeight: 600,
  color: "var(--muted)",
  background: "var(--chrome)",
  borderBottom: "1px solid var(--hair)",
};

const rowsWrapStyle: CSSProperties = {
  padding: "4px 8px 8px",
};

const rowHeadStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 8,
  padding: "7px 8px",
  borderRadius: 8,
  cursor: "pointer",
  minWidth: 0,
};

const rowHeadHoverStyle: CSSProperties = {
  ...rowHeadStyle,
  background: "var(--hover)",
};

const rowHeadOpenStyle: CSSProperties = {
  ...rowHeadStyle,
  background: "var(--sel)",
  cursor: "default",
};

const rowBodyStyle: CSSProperties = {
  margin: "0 8px 6px",
  padding: "8px 10px",
  borderRadius: 8,
  background: "var(--sel-deep)",
  display: "flex",
  flexDirection: "column",
  gap: 8,
  minWidth: 0,
};

const iconSlotStyle: CSSProperties = {
  flexShrink: 0,
  display: "inline-flex",
  color: "var(--muted)",
};

const snippetStyle: CSSProperties = {
  flex: "1 1 auto",
  minWidth: 0,
  fontSize: 12.5,
  color: "var(--text)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
};

const rowDotStyle: CSSProperties = {
  width: 7,
  height: 7,
  borderRadius: "50%",
  flexShrink: 0,
};

const rowDeviceStyle: CSSProperties = {
  flexShrink: 0,
  maxWidth: 96,
  fontSize: 11.5,
  color: "var(--muted)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
};

const rowTimeStyle: CSSProperties = {
  flexShrink: 0,
  fontSize: 11,
  color: "var(--muted)",
};

/// ✕ 槽位常驻(22px),非悬停 opacity 0 + 指针穿透——免悬停显隐致行内
/// 布局跳动;展开行藏 ✕(展开内已有 删除 钮,双入口冗余)。
const rowXBaseStyle: CSSProperties = {
  flexShrink: 0,
  display: "inline-flex",
  alignItems: "center",
  justifyContent: "center",
  width: 22,
  height: 22,
  border: "none",
  borderRadius: 6,
  padding: 0,
  background: "transparent",
  color: "var(--muted)",
  cursor: "pointer",
};

const metaLineStyle: CSSProperties = {
  fontSize: 11,
  color: "var(--muted)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
};

const textBlockStyle: CSSProperties = {
  margin: 0,
  maxHeight: FULL_BLOCK_MAX_PX,
  overflowY: "auto",
  padding: "8px 10px",
  borderRadius: 6,
  background: "var(--surface)",
  fontSize: 12.5,
  lineHeight: 1.6,
  color: "var(--text)",
  whiteSpace: "pre-wrap",
  wordBreak: "break-word",
};

const thumbStripStyle: CSSProperties = {
  display: "flex",
  flexWrap: "wrap",
  gap: 8,
};

const nameListStyle: CSSProperties = {
  maxHeight: FULL_BLOCK_MAX_PX,
  overflowY: "auto",
  padding: "2px 2px 2px 0",
  display: "flex",
  flexDirection: "column",
};

const nameRowStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 8,
  padding: "3px 0",
  minWidth: 0,
};

const nameSpanStyle: CSSProperties = {
  flex: "1 1 auto",
  minWidth: 0,
  fontSize: 12,
  color: "var(--text)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
};

const nameSizeStyle: CSSProperties = {
  flexShrink: 0,
  fontSize: 11,
  color: "var(--muted)",
};

const actionRowStyle: CSSProperties = {
  display: "flex",
  justifyContent: "flex-end",
  gap: 8,
};

const deleteBtnStyle: CSSProperties = {
  flexShrink: 0,
  border: "1px solid var(--hair)",
  borderRadius: "var(--rctl)",
  padding: "4px 14px",
  fontSize: 12,
  background: "transparent",
  color: "var(--text)",
  cursor: "pointer",
};

/// 双动作钮行间距(展开动作行内;ClipActionButtons 自带行样式,此处只
/// 补与 删除 钮的间隙)。
const expandedActionsGapStyle: CSSProperties = {
  ...actionRowStyle,
  alignItems: "center",
};

const btnBusyStyle = (base: CSSProperties): CSSProperties => ({
  ...base,
  opacity: 0.55,
  cursor: "default",
});

const footStyle: CSSProperties = {
  padding: "8px 12px 14px",
  fontSize: 11,
  color: "var(--muted)",
  textAlign: "center",
};

const footErrStyle: CSSProperties = {
  ...footStyle,
  color: "var(--err)",
};

const bodyHintStyle: CSSProperties = {
  fontSize: 11,
  color: "var(--muted)",
};

const bodyErrStyle: CSSProperties = {
  ...bodyHintStyle,
  color: "var(--err)",
};

const centerStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  display: "flex",
  flexDirection: "column",
  alignItems: "center",
  justifyContent: "center",
  gap: 10,
  padding: 24,
};

const emptyStyle: CSSProperties = {
  fontSize: 12.5,
  color: "var(--muted)",
  textAlign: "center",
};

const mutedTextStyle: CSSProperties = {
  fontSize: 12.5,
  color: "var(--muted)",
};

const retryBtnStyle: CSSProperties = {
  border: "1px solid var(--hair)",
  borderRadius: "var(--rctl)",
  padding: "4px 14px",
  fontSize: 12,
  background: "var(--surface)",
  color: "var(--text)",
  cursor: "pointer",
};

const toastStyle: CSSProperties = {
  position: "absolute",
  bottom: 18,
  left: "50%",
  transform: "translateX(-50%)",
  zIndex: 200,
  background: "var(--toast-bg)",
  color: "var(--toast-fg)",
  borderRadius: 999,
  padding: "6px 16px",
  fontSize: 12,
  whiteSpace: "nowrap",
  boxShadow: "var(--shadow-toast)",
};

// ---------- 子件 ----------

/// 行首 kind 角标:文字条目钉 txt 染色页形;文件条目取首文件类型 tint
/// (EntryCard 同款 cast:文件条目不涉 folder)。
function RowKindIcon({ entry }: { entry: WireEntry }) {
  const tint: IconTintKey =
    entry.kind === "text"
      ? "txt"
      : entry.kind === "image"
        ? "img"
        : (fileTypeTintKey(entry.files[0]?.name ?? "", false) as IconTintKey);
  return (
    <span style={iconSlotStyle}>
      <IcFileTyped tintKey={tint} size={16} />
    </span>
  );
}

/// 懒缩略格:视口(rootMargin 120px)未及前只落类型淡染占位(零 IPC),
/// 交会后换 ThumbTile(模块缓存去重取图)。展开行长清单(thumbs_n 至 64)
/// 不再整屏并发取图——叠卡 ≤4 格无需门(EntryCard 注),此处需要。
function LazyThumbTile({ id, index, name }: { id: string; index: number; name: string }) {
  const ref = useRef<HTMLSpanElement | null>(null);
  const [shown, setShown] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (el == null) return;
    if (typeof IntersectionObserver === "undefined") {
      setShown(true); // 观测面缺席:退化为即载(正确性不靠它)
      return;
    }
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((x) => x.isIntersecting)) {
          setShown(true);
          io.disconnect();
        }
      },
      { rootMargin: "120px" },
    );
    io.observe(el);
    return () => io.disconnect();
  }, []);
  return (
    <span ref={ref}>
      {shown ? <ThumbTile id={id} index={index} name={name} /> : <TintedTile name={name} />}
    </span>
  );
}

/// 文字展开身:getEntry 仅 text_truncated 时发(缓存命中零发),全文
/// ~200px 内滚块;取数中/失败以小字缀在块下(预览文本始终在场兜底)。
function TextExpandedBody({ entry }: { entry: WireEntry }) {
  const { t } = useTranslation();
  const [full, setFull] = useState<string | null>(() => fullTextCache.get(entry.id) ?? null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    if (!entry.text_truncated) return;
    const cached = fullTextCache.get(entry.id);
    if (cached != null) {
      setFull(cached);
      return;
    }
    let live = true;
    void getEntry(entry.id)
      .then((r) => {
        const text = r.text ?? "";
        fullTextCache.set(entry.id, text);
        while (fullTextCache.size > FULL_TEXT_CACHE_CAP) {
          const oldest = fullTextCache.keys().next().value;
          if (oldest == null || oldest === entry.id) break; // 自卫:不删本条
          fullTextCache.delete(oldest);
        }
        if (live) setFull(text);
      })
      .catch(() => {
        if (live) setFailed(true);
      });
    return () => {
      live = false;
    };
  }, [entry.id, entry.text_truncated]);
  /// 预览兜底恒在:full 未决/失败回落 list 页预览文本(截断附省略由
  /// daemon 预览自带),取数中/失败不空块(评审 R1-2)。
  const shown = full ?? (entry.text ?? "");
  const hint =
    entry.text_truncated && full == null
      ? failed
        ? t("cliphist.fullLoadFailed")
        : t("cliphist.fullLoading")
      : null;
  return (
    <>
      <pre style={textBlockStyle}>{shown}</pre>
      {hint != null && <div style={failed ? bodyErrStyle : bodyHintStyle}>{hint}</div>}
    </>
  );
}

/// 文件展开身:懒缩略格带(≤thumbs_n)+ 全名单(≤64,daemon 收录帽;
/// ~200px 内滚)+ 每名带人读大小。元行(entrySubtitle)由展开壳统一渲染
/// (文字/文件两 kind 一处,不在此重复)。
/// 位图展开身容器(R5):居中,限高交 img 自身。
const imageBodyStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  justifyContent: "center",
  padding: "4px 0",
};

/// R5 位图条目展开身:居中等比渲染(thumbs[0] 会话缓存,与卡面同源)。
function ImageExpandedBody({ entry }: { entry: WireEntry }) {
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
  return (
    <div style={imageBodyStyle}>
      {url != null ? (
        <img
          src={url}
          alt=""
          draggable={false}
          style={{ maxWidth: "100%", maxHeight: 260, objectFit: "contain", display: "block" }}
        />
      ) : (
        <IcFileTyped tintKey="img" size={34} />
      )}
    </div>
  );
}

function FileExpandedBody({ entry }: { entry: WireEntry }) {
  const shown = Math.min(entry.thumbs_n, entry.files.length);
  const tiles: ReactNode[] = [];
  for (let i = 0; i < shown; i += 1) {
    tiles.push(
      <LazyThumbTile key={i} id={entry.id} index={i} name={entry.files[i]?.name ?? ""} />,
    );
  }
  return (
    <>
      {tiles.length > 0 && <div style={thumbStripStyle}>{tiles}</div>}
      <div style={nameListStyle}>
        {entry.files.map((f, i) => (
          <div key={`${i}:${f.name}`} style={nameRowStyle}>
            <span style={nameSpanStyle}>{f.name}</span>
            <span style={nameSizeStyle}>{humanSize(f.size)}</span>
          </div>
        ))}
      </div>
    </>
  );
}

/// 历史行:收起面(kind 角标+一行摘要+设备点名+相对时间+悬停 ✕)/展开面
/// (sel-deep 身:全文或文件清单+动作行)。展开单行互斥由父级 expandedId
/// 保证;头行点击翻展开,身区无点击面(按钮直发,不翻)。
function HistoryRow({
  entry,
  now,
  deviceName,
  dotColor,
  expanded,
  hovered,
  busy,
  onToggle,
  onHover,
  onDelete,
  onCopyEntry,
  onMakeNewest,
}: {
  entry: WireEntry;
  /// 相对时间基准(页面装载/刷新时刻;CurrentPage 同款,不逐帧抖)。
  now: number;
  deviceName: string;
  dotColor: string;
  expanded: boolean;
  hovered: boolean;
  /// 任一动作(删除/复制/设为最新)在途:本行按钮全禁(单槽,展开唯一
  /// 故够用)。
  busy: boolean;
  onToggle: (id: string) => void;
  onHover: (id: string | null) => void;
  onDelete: (id: string) => void;
  onCopyEntry: (id: string) => void;
  onMakeNewest: (id: string) => void;
}) {
  const { t } = useTranslation();
  const snippet =
    entry.kind === "text"
      ? (entry.text ?? "")
      : entry.kind === "image"
        ? entrySubtitle(entry)
        : (() => {
          const names = entry.files
            .slice(0, NAME_PREVIEW)
            .map((f) => f.name)
            .join("、");
          const more = entry.files.length > NAME_PREVIEW || entry.truncated_total != null;
          return `${entry.files.length} 个文件 · ${names}${more ? "…" : ""}`;
        })();
  const onKey = (e: ReactKeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onToggle(entry.id);
    }
  };
  return (
    <div>
      <div
        style={expanded ? rowHeadOpenStyle : hovered ? rowHeadHoverStyle : rowHeadStyle}
        role="button"
        tabIndex={0}
        aria-expanded={expanded}
        onClick={() => onToggle(entry.id)}
        onKeyDown={onKey}
        onMouseEnter={() => onHover(entry.id)}
        onMouseLeave={() => onHover(null)}
      >
        <RowKindIcon entry={entry} />
        <span style={snippetStyle}>{snippet}</span>
        <span style={{ ...rowDotStyle, background: dotColor }} aria-hidden="true" />
        <span style={rowDeviceStyle}>{deviceName}</span>
        <span style={rowTimeStyle}>{relTime(entry.last_copied_ms, now)}</span>
        <button
          type="button"
          style={{
            ...rowXBaseStyle,
            opacity: hovered && !expanded ? 1 : 0,
            pointerEvents: hovered && !expanded ? "auto" : "none",
          }}
          tabIndex={hovered && !expanded ? 0 : -1} // 隐态不占 Tab 序(评审 R1-4)
          disabled={busy}
          aria-hidden={!(hovered && !expanded)}
          aria-label={t("cliphist.delete")}
          title={t("cliphist.delete")}
          onClick={(e) => {
            e.stopPropagation(); // ✕ 直删,不翻展开
            onDelete(entry.id);
          }}
        >
          <IcX size={13} />
        </button>
      </div>
      {expanded && (
        <div style={rowBodyStyle}>
          {/* 元行唯此一处(entrySubtitle zh 单源;文字/文件两 kind 共用) */}
          <div style={metaLineStyle}>{entrySubtitle(entry)}</div>
          {entry.kind === "text" ? (
            <TextExpandedBody entry={entry} />
          ) : entry.kind === "image" ? (
            <ImageExpandedBody entry={entry} />
          ) : (
            <FileExpandedBody entry={entry} />
          )}
          <div style={expandedActionsGapStyle}>
            <button
              type="button"
              style={busy ? btnBusyStyle(deleteBtnStyle) : deleteBtnStyle}
              disabled={busy}
              onClick={() => onDelete(entry.id)}
            >
              {t("cliphist.delete")}
            </button>
            {/* 复制/设为最新(R1 拆分,R2):icon-only 双钮恒双显(任意
                行皆可置顶),词面/语义与当前页卡身单源(EntryCard) */}
            <ClipActionButtons
              id={entry.id}
              busy={busy}
              onCopy={onCopyEntry}
              onMakeNewest={onMakeNewest}
            />
          </div>
        </div>
      )}
    </div>
  );
}

// ---------- 主件 ----------

export default function HistoryPage({
  refreshKey = 0,
  mergeTick = 0,
}: {
  refreshKey?: number;
  mergeTick?: number;
}) {
  const { t } = useTranslation();
  /// 原始 entries(daemon history 投影,降序;null=首拉中)→ kind 片客户端
  /// 过滤 → 按天分组。total=daemon 过滤后计数(q 面,kind 片不作用)。
  const [entries, setEntries] = useState<WireEntry[] | null>(null);
  const [total, setTotal] = useState(0);
  const [loadFailed, setLoadFailed] = useState(false);
  const [devices, setDevices] = useState<DeviceInfo[] | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const [chip, setChip] = useState<ClipFilter>("all");
  const [qInput, setQInput] = useState("");
  const [q, setQ] = useState("");
  const [expandedId, setExpandedId] = useState<string | null>(null);
  /// R4n 日期组折叠面:key=组 label;收起的组只显组头(点击复原)。
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  /// 行悬停态(✕ 显隐;本窗无 App.css,:hover 走 JS 态,见模块注)。
  const [hoverId, setHoverId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [fetching, setFetching] = useState(false);
  const [exhausted, setExhausted] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [errLine, setErrLine] = useState<string | null>(null);

  /// 续载/重拉互斥闸(同步布尔,滚动连发事件不重复发请求)。
  const busyRef = useRef(false);
  /// 过期回应闸(单调序号:q 变化重拉在场时,旧 q 续载/重拉的回应丢弃)。
  const seqRef = useRef(0);
  /// 位置游标(daemon offset 的语义=已消费的**列表位置**,与展示层已载
  /// 条数解耦):按**原始页长**推进,展示层去重不回退游标——浏览中途的
  /// 头部插入把旧条目右移,游标窗内的重影 id 由去重吞掉,窗后新条目照收;
  /// 若按去重后条数当 offset,累计插入 ≥60 后窗口整段落进已见集,fresh=0
  /// → 误 exhausted → 深分页楔死(评审 R1-3)。整拉(reload)归零重立;
  /// 删除(删除=daemon 侧列表移位)按窗内行数扣减(见 onDelete)。
  const cursorRef = useRef(0);
  /// entries 镜像(事件期读:删除定位被删行在已消费窗内的位置;effect
  /// 同步不在渲染期写 ref——CurrentPage countRef 同款)。
  const entriesRef = useRef<WireEntry[] | null>(null);
  /// 首拉判位:失败时无旧数据才落错误面,复拉失败保旧(CurrentPage 同款)。
  const loadedRef = useRef(false);
  /// 回顶判据:上次装载的 q(refreshKey/设为最新重拉同 q 不回顶)。
  const lastQRef = useRef<string | null>(null);
  /// 实时合并判位(初值=挂载时刻节拍:不追旧拍,换签重挂自整拉)。
  const lastMergeRef = useRef(mergeTick);
  const listRef = useRef<HTMLDivElement | null>(null);

  /// kind 片客户端过滤(q 恒传 "",理由见模块注钉面)。
  const visible = useMemo(
    () => (entries != null ? filterEntries(entries, chip, "") : null),
    [entries, chip],
  );
  const groups = useMemo(
    () => (visible != null ? groupByDay(visible, now) : null),
    [visible, now],
  );

  /// entries 镜像同步(effect 期,不在渲染期写 ref)。
  useEffect(() => {
    entriesRef.current = entries;
  }, [entries]);

  /// 设备名/点色投影(devices 快照失败 → null,行面回退 id/中性点;
  /// CurrentPage badgeOf 同款)。
  const nameById = useMemo(() => {
    const m = new Map<string, string>();
    for (const d of devices ?? []) m.set(d.device_id, d.name ?? d.device_id);
    return m;
  }, [devices]);
  const colorById = useMemo(
    () => (devices != null ? deviceColorMap(devices) : new Map<string, string>()),
    [devices],
  );

  /// 整单重拉(offset 0):q 经闭包进请求;回应按 seq 判新,q 变更的装载
  /// 完成后回顶一次(refreshKey/设为最新同 q 不回顶)。
  const reload = useCallback(async () => {
    const my = ++seqRef.current;
    busyRef.current = true;
    setFetching(true);
    try {
      const [page, devs] = await Promise.all([
        listClipboard("history", "all", q, 0, CLIP_LIST_DEFAULT_LIMIT),
        daemonDevices().catch(() => null),
      ]);
      if (my !== seqRef.current) return; // 过期回应丢弃
      setDevices(devs?.devices ?? null);
      setEntries(page.entries);
      setTotal(page.total);
      setNow(Date.now());
      setExhausted(false);
      setLoadFailed(false);
      loadedRef.current = true;
      cursorRef.current = page.entries.length; // 整拉归零重立位置游标
      const resetScroll = lastQRef.current !== q;
      lastQRef.current = q;
      if (resetScroll) listRef.current?.scrollTo({ top: 0 });
    } catch {
      if (!loadedRef.current) setLoadFailed(true);
    } finally {
      if (my === seqRef.current) {
        busyRef.current = false;
        setFetching(false);
      }
    }
  }, [q]);

  /// 滚动续载:offset 取**位置游标**(已消费列表位置,非去重后条数——
  /// daemon offset 是位置语义,浏览中途头部插入/删除都会移位,拿条数当
  /// 位置会把窗口钉进已见集,fresh=0 误 exhausted 楔死深分页,评审 R1-3)。
  /// id 去重只在展示层(重影行不上面);游标按**原始页长**推进,窗内重影
  /// 由去重吞掉、窗后新条目照收。零新 id 且游标越过 total 才置 exhausted
  /// 闸(自动续载防死循环;游标未尽时的零新页只说明窗内全是移位重影,
  /// 下一窗还有新面,不该闸死)。续载失败静默:已载面不动,再滚到底可重试。
  const loadMore = useCallback(async () => {
    if (busyRef.current || entries == null || entries.length >= total) return;
    const offset = cursorRef.current;
    if (offset >= total) return; // 游标已越过列表尾(防御;正常由 exhausted/loaded 闸拦截)
    const my = ++seqRef.current;
    busyRef.current = true;
    setFetching(true);
    try {
      const page = await listClipboard(
        "history",
        "all",
        q,
        offset,
        CLIP_LIST_DEFAULT_LIMIT,
      );
      if (my !== seqRef.current) return; // 过期回应丢弃
      const seen = new Set(entries.map((e) => e.id));
      const fresh = page.entries.filter((e) => !seen.has(e.id));
      setEntries([...entries, ...fresh]);
      setTotal(page.total);
      cursorRef.current = offset + page.entries.length; // 原始页长推进,去重不回退
      if (fresh.length === 0 && cursorRef.current >= page.total) setExhausted(true);
    } catch {
      // 续载失败静默:已载面不动,再滚到底可重试
    } finally {
      if (my === seqRef.current) {
        busyRef.current = false;
        setFetching(false);
      }
    }
  }, [entries, total, q]);

  useEffect(() => {
    void reload();
  }, [reload, refreshKey]);

  /// 实时合并(Task 14,Review Focus 5):节拍到来时以**当前 q** 拉首页
  /// 增量并入(mergeIncoming:新条前置/既有原位更新/缺席保序)——不整
  /// 拉、不回顶、不收展开,total 重读自拉取页(footer 计数随真)。与整
  /// 拉/续载共闸防并发互踩:busyRef 在途(整拉/续载/前拍合并)时**不消
  /// 耗节拍**也不发请求——在途操作落地(entries/total 变更)后本 effect
  /// 重跑,未消耗节拍照并,事件不丢;合并发请求自身持 busyRef+seq(过期
  /// 回应丢弃,与 reload/loadMore 同纪律),续载被闸则下轮滚动重试。
  /// setEntries 函数式( prev 未决也能安全并入);失败静默保旧。
  useEffect(() => {
    if (mergeTick === lastMergeRef.current) return; // 节拍已消费
    if (busyRef.current || entries == null) return; // 在途/未首拉:节拍留待重跑
    lastMergeRef.current = mergeTick;
    const my = ++seqRef.current;
    busyRef.current = true;
    void listClipboard("history", "all", q, 0, CLIP_LIST_DEFAULT_LIMIT)
      .then((page) => {
        if (my !== seqRef.current) return; // 过期回应丢弃
        setEntries((prev) => (prev == null ? page.entries : mergeIncoming(prev, page.entries)));
        setTotal(page.total);
        setNow(Date.now());
      })
      .catch(() => {
        // 增量拉取失败静默:已载面不动,下一事件/整拉自愈
      })
      .finally(() => {
        if (my === seqRef.current) busyRef.current = false;
      });
  }, [mergeTick, q, entries]);

  /// 搜索去抖(尾沿 300ms):停键才落 effective q → reload 依 q 身份重拉。
  useEffect(() => {
    const h = window.setTimeout(() => setQ(qInput), SEARCH_DEBOUNCE_MS);
    return () => window.clearTimeout(h);
  }, [qInput]);

  /// 自动续载(钉面补丁):过滤后无可见行而 loaded<total 时接续拉页,直到
  /// 见命中或耗尽——否则 kind 片把首屏滤空后滚动面无从触发,死局。
  useEffect(() => {
    if (entries == null || fetching || exhausted) return;
    if (visible != null && visible.length > 0) return; // 有可见行:交滚动续载
    if (entries.length >= total) return;
    void loadMore();
  }, [entries, total, visible, fetching, exhausted, loadMore]);

  /// toast / 内联错误自清(单槽后到换前,当前页同款)。
  useEffect(() => {
    if (toast == null) return;
    const h = window.setTimeout(() => setToast(null), TOAST_TTL_MS);
    return () => window.clearTimeout(h);
  }, [toast]);
  useEffect(() => {
    if (errLine == null) return;
    const h = window.setTimeout(() => setErrLine(null), ERR_TTL_MS);
    return () => window.clearTimeout(h);
  }, [errLine]);

  const onScroll = (): void => {
    const el = listRef.current;
    if (el == null) return;
    if (el.scrollTop + el.clientHeight >= el.scrollHeight - LOAD_MORE_MARGIN) {
      void loadMore();
    }
  };

  const onToggle = useCallback((id: string): void => {
    setExpandedId((cur) => (cur === id ? null : id));
  }, []);
  const onHover = useCallback((id: string | null): void => {
    setHoverId(id);
  }, []);

  /// 删除(一键,无确认框):本地摘行 + total-1;展开行被删则收起。位置
  /// 游标随删扣减——daemon 侧列表同步移除该条,其后所有位置左移一格,被
  /// 删行在已消费窗内([0,cursor)——面上行皆已消费,查 entriesRef 镜像)
  /// 则游标 -1,否则下一窗首条被跳过(评审 R1-3 附属面)。
  const onDelete = (id: string): void => {
    if (busyId != null) return;
    setBusyId(id);
    void deleteEntry(id)
      .then(() => {
        const prev = entriesRef.current;
        const idx = prev?.findIndex((e) => e.id === id) ?? -1;
        if (idx >= 0 && idx < cursorRef.current) cursorRef.current -= 1;
        setEntries(prev2 => prev2?.filter((e) => e.id !== id) ?? null);
        setTotal((n) => Math.max(0, n - 1));
        setExpandedId((cur) => (cur === id ? null : cur));
      })
      .catch(() => setErrLine(t("cliphist.deleteFailed")))
      .finally(() => setBusyId(null));
  };

  /// 「复制」(R1 拆分):仅写系统剪切板,零 store 变更零事件——成功只
  /// 出 toast(不重拉不收展开,列表原样);败→底缝内联错误行。
  const onCopyEntry = (id: string): void => {
    if (busyId != null) return;
    setBusyId(id);
    void copyEntry(id)
      .then(() => setToast(t("clipact.copied")))
      .catch(() => setErrLine(t("clipact.copyFailed")))
      .finally(() => setBusyId(null));
  };

  /// 「设为最新」(R1 改名自 confirm;置顶不写系统剪切板):成功 toast +
  /// 整单重拉(条目已翻新到顶)+收起展开+回顶;败→底缝内联错误行。
  const onMakeNewest = (id: string): void => {
    if (busyId != null) return;
    setBusyId(id);
    void makeNewest(id)
      .then(() => {
        setToast(t("clipact.madeNewest"));
        return reload();
      })
      .then(() => {
        setExpandedId(null);
        listRef.current?.scrollTo({ top: 0 });
      })
      .catch(() => setErrLine(t("clipact.newestFailed")))
      .finally(() => setBusyId(null));
  };

  // ---- 工具条(chips + 搜索;全分态常驻)----
  const chipLabels: Record<ClipFilter, string> = {
    all: t("cliphist.filterAll"),
    text: t("cliphist.filterText"),
    files: t("cliphist.filterFiles"),
    image: t("cliphist.filterImage"),
  };
  const toolbar = (
    <div style={toolStyle}>
      {(["all", "text", "files", "image"] as const).map((f) => (
        <button
          key={f}
          type="button"
          style={chip === f ? chipActiveStyle : chipBaseStyle}
          aria-pressed={chip === f}
          onClick={() => setChip(f)}
        >
          {chipLabels[f]}
        </button>
      ))}
      <input
        style={searchStyle}
        value={qInput}
        placeholder={t("cliphist.searchPlaceholder")}
        aria-label={t("cliphist.searchPlaceholder")}
        onChange={(e) => setQInput(e.target.value)}
      />
    </div>
  );

  // ---- 分态渲染:首拉错误 / 首拉中 / 过滤后空 ----
  if (loadFailed) {
    return (
      <div style={rootStyle}>
        {toolbar}
        <div style={centerStyle}>
          <div style={mutedTextStyle}>{t("cliphist.loadFailed")}</div>
          <button type="button" style={retryBtnStyle} onClick={() => void reload()}>
            {t("common.retry")}
          </button>
        </div>
      </div>
    );
  }
  if (entries == null || groups == null) {
    return (
      <div style={rootStyle}>
        {toolbar}
        <div style={centerStyle}>
          <div style={mutedTextStyle}>{t("cliphist.loading")}</div>
        </div>
      </div>
    );
  }
  if (visible != null && visible.length === 0) {
    // 空态分词:史内无条目 vs 过滤/搜索无命中;命中可能在未装载深处时
    // 自动续载在场(仍显示加载中,见上 effect)。
    const noneYet = total === 0;
    const stillHunting = !exhausted && entries.length < total;
    return (
      <div style={rootStyle}>
        {toolbar}
        <div style={centerStyle}>
          <div style={emptyStyle}>
            {noneYet
              ? t("cliphist.empty")
              : stillHunting
                ? t("cliphist.loading")
                : t("cliphist.noMatch")}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div style={rootStyle}>
      {toolbar}
      <div style={scrollStyle} ref={listRef} onScroll={onScroll}>
        <div style={rowsWrapStyle}>
          {groups.map((g) => (
            <div key={g.label}>
              <div
                style={{ ...dayHeadStyle, cursor: "pointer", userSelect: "none" }}
                role="button"
                tabIndex={0}
                aria-expanded={!collapsed.has(g.label)}
                onClick={() =>
                  setCollapsed((prev) => {
                    const n = new Set(prev);
                    if (n.has(g.label)) n.delete(g.label);
                    else n.add(g.label);
                    return n;
                  })
                }
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    e.currentTarget.click();
                  }
                }}
              >
                <span style={{ marginRight: 6, fontSize: 10, color: "var(--muted)" }}>
                  {collapsed.has(g.label) ? "▸" : "▾"}
                </span>
                {g.label}
                {collapsed.has(g.label) && (
                  <span style={{ marginLeft: 8, fontSize: 11, color: "var(--muted)" }}>
                    {g.entries.length}
                  </span>
                )}
              </div>
              {!collapsed.has(g.label) && g.entries.map((e) => (
                <HistoryRow
                  key={e.id}
                  entry={e}
                  now={now}
                  deviceName={nameById.get(e.origin_device) ?? e.origin_device}
                  dotColor={colorById.get(e.origin_device) ?? "var(--muted)"}
                  expanded={expandedId === e.id}
                  hovered={hoverId === e.id}
                  busy={busyId != null}
                  onToggle={onToggle}
                  onHover={onHover}
                  onDelete={onDelete}
                  onCopyEntry={onCopyEntry}
                  onMakeNewest={onMakeNewest}
                />
              ))}
            </div>
          ))}
        </div>
        {entries.length > 0 &&
          (errLine != null ? (
            <div style={footErrStyle} role="alert">
              {errLine}
            </div>
          ) : (
            <div style={footStyle}>
              {t("cliphist.loaded", { loaded: entries.length, total })}
            </div>
          ))}
      </div>
      {toast != null && (
        <div role="status" style={toastStyle}>
          {toast}
        </div>
      )}
    </div>
  );
}
