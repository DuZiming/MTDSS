/// 剪切板 UI 纯逻辑(V4-2 Task 12):当前页叠卡的全部派生面收口在此,
/// UI(CurrentPage/EntryCard)只渲染不派生。zh 文案单源于本文件
/// (filetype.ts 同款裁定:纯函数直接出 zh,单测钉死),组件级按钮/提示
/// 文案仍走 i18n。设备徽章点色/名不走本文件:点色=产品钦定 64 色板
/// (lib/favorites.ts deviceColorMap,spec §13.4),名=devices 快照,
/// 由 CurrentPage 装配后下发。
import type { WireEntry } from "./clipboardwire";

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
  if (e.kind === "text") return `文字 · ${e.chars} 字`;
  const base = `${e.files.length} 个文件 · ${humanSize(e.total_size)}`;
  if (e.truncated_total != null) {
    return `${base}(已收录 ${e.files.length}/共 ${e.truncated_total})`;
  }
  return base;
}
