/// 剪切板 UI 纯逻辑(V4-2 Task 12 起库;Task 13 增历史页派生面):
/// 当前页叠卡 + 历史页过滤/按天分组的全部派生面收口在此,UI(CurrentPage/
/// EntryCard/HistoryPage)只渲染不派生。zh 文案单源于本文件
/// (filetype.ts 同款裁定:纯函数直接出 zh,单测钉死),组件级按钮/提示
/// 文案仍走 i18n。设备徽章点色/名不走本文件:点色=产品钦定 64 色板
/// (lib/favorites.ts deviceColorMap,spec §13.4),名=devices 快照,
/// 由页面装配后下发。
import type { ClipFilter, WireEntry } from "./clipboardwire";

// ---------- 增量合并(V4-2 Task 14,Review Focus 5) ----------

/// clipboard_changed 增量合并(纯函数,单测钉死):push 到达后页面只拉
/// 首页增量并经本函数并入已载列表,**不整表重拉**——滚动位置/展开行/叠卡
/// 翻面等本地视态因此不被重置(spec「窗口开着时 push 到达:列表前置新条
/// 目,不重置滚动/选中」)。
/// - 新 id(旧表没有):**前置**在最前,次序=入流序(最新事件排最前,
///   与 daemon 降序列表同向);
/// - 既有 id:**原位更新**——位置取旧表位置,字段整体置换为入流条
///   (daemon 投影权威;旧条对象不被覆写,是换引用非改写);
/// - 入流缺席的旧条:保序不动(合并只增更不删——首页增量拉取覆盖不到
///   深处分页,缺席≠已删,远端墓碑的可见化走既有整拉路:换签/换 q/
///   设为最新后 reload);
/// - 入流内重复 id(防御,daemon hash 去重后不该出现):去重只前置一次,
///   位置取首见、字段末见胜;
/// - 返回新数组,两入参(与其元素)都不被改写。
export function mergeIncoming(
  oldList: WireEntry[],
  incoming: WireEntry[],
): WireEntry[] {
  const byId = new Map<string, WireEntry>();
  const firstSeen: string[] = [];
  for (const e of incoming) {
    if (!byId.has(e.id)) firstSeen.push(e.id);
    byId.set(e.id, e); // 重复 id:末见覆盖(字段末见胜)
  }
  const oldIds = new Set(oldList.map((e) => e.id));
  const fresh = firstSeen
    .filter((id) => !oldIds.has(id))
    .map((id) => byId.get(id) as WireEntry);
  const carried = oldList.map((e) => byId.get(e.id) ?? e);
  return [...fresh, ...carried];
}

// ---------- 当前页叠卡投影 ----------

/// 当前页卡片(spec §5):每 `last_device` 取 `last_copied_ms` 最新一条
/// =一张卡;整体按该时间降序(最新设备卡在最上)。并列裁决双 tie-break:
/// - 同设备并列: id 升序者胜(确定性,不随入参顺序漂);
/// - 跨设备整体并列: id 升序稳定次序。
/// 零条目设备不出现(投影只看 entries 在场的 last_device)。
export function currentCards(entries: WireEntry[]): WireEntry[] {
  const best = new Map<string, WireEntry>();
  for (const e of entries) {
    const cur = best.get(e.last_device);
    if (
      cur == null ||
      e.last_copied_ms > cur.last_copied_ms ||
      (e.last_copied_ms === cur.last_copied_ms && e.id < cur.id)
    ) {
      best.set(e.last_device, e);
    }
  }
  return [...best.values()].sort(
    (a, b) => b.last_copied_ms - a.last_copied_ms || (a.id < b.id ? -1 : 1),
  );
}

// ---------- 相对时间(五档) ----------

const MIN_MS = 60_000;
const HOUR_MS = 3_600_000;
const DAY_MS = 86_400_000;

/// 两位补零(HH:mm / YYYY-MM-DD 拼装共用)。
function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

/// 相对时间五档(spec §5 底缝小字):
/// - <60s → 「刚刚」(负差=对端时钟轻漂,同档不炸);
/// - [60s,60m) → 「N 分钟前」(向下取整);
/// - [60m,24h) → 「N 小时前」(跨午夜不跳档——小时差优先于日历);
/// - 本地日历昨天 → 「昨天 HH:mm」;
/// - 更早 → 「YYYY-MM-DD」(本地时区,补零)。
export function relTime(ms: number, now: number): string {
  const diff = now - ms;
  if (diff < MIN_MS) return "刚刚";
  if (diff < HOUR_MS) return `${Math.floor(diff / MIN_MS)} 分钟前`;
  if (diff < DAY_MS) return `${Math.floor(diff / HOUR_MS)} 小时前`;
  const d = new Date(ms);
  const yesterday = new Date(now - DAY_MS);
  if (
    d.getFullYear() === yesterday.getFullYear() &&
    d.getMonth() === yesterday.getMonth() &&
    d.getDate() === yesterday.getDate()
  ) {
    return `昨天 ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  }
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

// ---------- 人读大小 ----------

/// B/KB/MB/GB(1024 进制,KB 起保留 1 位小数;无 TB 档,GB 封顶——
/// 剪切板条目粒度用不到,封顶值照读)。单测钉 1024 边界。
export function humanSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"] as const;
  let v = bytes;
  let i = 0;
  do {
    v /= 1024;
    i += 1;
  } while (v >= 1024 && i < units.length);
  return `${v.toFixed(1)} ${units[i - 1]}`;
}

// ---------- 卡面徽章与叠缝小字 ----------

/// kind 词(叠缝小字「设备 · 时间 · kind」用):text→文字 / files→文件。
export function kindText(kind: WireEntry["kind"]): string {
  return kind === "text" ? "文字" : "文件";
}

/// 卡面 kind/size 徽章(zh 单源,单测钉死):
/// - 文字: 「文字 · N 字」(chars 为 daemon 权威计数);
/// - 文件: 「N 个文件 · 人读大小」;截断条目(truncated_total 在场)
///   追加「(已收录 X/共 Y)」——X=收录面 files.length,Y=真实总数。
export function entrySubtitle(e: WireEntry): string {
  if (e.kind === "image") return `图片 · ${humanSize(e.total_size)}`;
  if (e.kind === "text") return `文字 · ${e.chars} 字`;
  const base = `${e.files.length} 个文件 · ${humanSize(e.total_size)}`;
  if (e.truncated_total != null) {
    return `${base}(已收录 ${e.files.length}/共 ${e.truncated_total})`;
  }
  return base;
}

// ---------- 历史页派生面(V4-2 Task 13) ----------

/// 历史页过滤(纯函数,镜像 daemon api.rs clipboard_filter_entries 语义,
/// 单测钉死):filter 选 kind(单选闸);q 不区分大小写子串——文字条目对
/// text 内容、文件条目对任一文件名(路径不参与,与 daemon 同裁定);空 q
/// 只过 kind 不过文本;q 不 trim(空白串按字面子串,daemon 同语义)。两闸
/// 取交(kind 先行,q 后行)。返回过滤后的新数组,入参序保持、入参不动。
///
/// **调用方注意(HistoryPage 钉面)**:q 臂只在 q 为空时等价于「不过滤」;
/// q 非空时应交给 daemon 侧搜(daemon 对**全文**匹配,本函数对 list 页的
/// 4 KiB 预览匹配——对截断条目重复套 q 会把命中落在预览帽之外的条目错杀),
/// HistoryPage 故意以 q="" 调用本函数,q 全走 daemon(组件内已注)。
export function filterEntries(
  entries: WireEntry[],
  filter: ClipFilter,
  q: string,
): WireEntry[] {
  const byKind = entries.filter((e) =>
    filter === "all"
      ? true
      : filter === "text"
        ? e.kind === "text"
        : filter === "image"
          ? e.kind === "image"
          : e.kind === "files",
  );
  if (q === "") return byKind;
  const needle = q.toLowerCase();
  return byKind.filter((e) => {
    if (e.kind === "text") return (e.text ?? "").toLowerCase().includes(needle);
    return e.files.some((f) => f.name.toLowerCase().includes(needle));
  });
}

/// 历史页按天分组(纯函数,单测钉死):本地时区日历日桶。组标签——本地
/// 日历今天 → 「今天」、日历昨天 → 「昨天」、更早 → 「YYYY-MM-DD」(补零,
/// 与 relTime 末档同拼装)。**昨天判定与 relTime 昨天 band 同一算形**:
/// `new Date(now - DAY_MS)` 的日历日(24h 回退取日历分量,非严格本地午夜
/// 减法)——两处共用同一语义,跨午夜边界行为一致。组序=日历日倒序(最新
/// 日在前,与 daemon 降序列表同向,乱序入参不漂);空桶不出现;组内条目
/// 保持入参序(不重排)。
///
/// 与 relTime 的分工:relTime 前 3 档(刚刚/分钟/小时)是时长语义,可跨
/// 日历日(<24h 优先);分组只看日历日——昨日深夜条目次日晨看,relTime
/// 显示「N 小时前」但归「昨天」组,两者各有其面不互改。
export function groupByDay(
  entries: WireEntry[],
  now: number,
): { label: string; entries: WireEntry[] }[] {
  const today = new Date(now);
  const yesterday = new Date(now - DAY_MS);
  const dayNum = (d: Date): number =>
    d.getFullYear() * 10000 + (d.getMonth() + 1) * 100 + d.getDate();
  const sameDay = (a: Date, b: Date): boolean =>
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate();
  const buckets = new Map<string, { key: number; label: string; entries: WireEntry[] }>();
  for (const e of entries) {
    const d = new Date(e.last_copied_ms);
    let label: string;
    let key: number;
    if (sameDay(d, today)) {
      label = "今天";
      key = dayNum(today);
    } else if (sameDay(d, yesterday)) {
      label = "昨天";
      key = dayNum(yesterday);
    } else {
      label = `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
      key = dayNum(d);
    }
    let bucket = buckets.get(label);
    if (bucket == null) {
      bucket = { key, label, entries: [] };
      buckets.set(label, bucket);
    }
    bucket.entries.push(e);
  }
  return [...buckets.values()]
    .sort((a, b) => b.key - a.key)
    .map(({ label, entries }) => ({ label, entries }));
}
