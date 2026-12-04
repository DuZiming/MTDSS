/// 传输作业纯逻辑层(Task 13):事件收敛 reducer / 速率格式化 / 状态栏
/// 汇总。全部纯函数(不改入参、不触 IO),vitest 钉死
/// (`apply_events_dedupes_and_orders` / `terminal_state_wins_over_late_progress`
/// / `fmt_speed_units` / `agg_rate_sums_active`)。
///
/// 数据面契约(与 daemon jobs.rs 逐字对齐):
/// - `event.transfer` 事件帧**不含 src/dst**(事件只带计数与状态),src/dst
///   只在 `transfer.list` 全量快照里——reducer 对缺省 src/dst 保留前值,
///   抽屉种子(seeds)经 seedJobs 一次性带入。
/// - `error` 字段恒存在(null = 无错,非缺席判空)。
/// - `relay` 为中继兜底标记(v2-P1c):新 daemon 事件帧/快照带布尔;旧
///   daemon 帧缺省 → reducer 兜 false(角标不误显)。
/// - 作业注册表终态常驻不摘除(常态;清除/重发翻新摘记录时其终态 live
///   行一并消失,UI 经 transfer.list 重拉对账):v2-P2 Task 9 起
///   消费面是抽屉持久历史行,终态/中断行照显示(操作可用性在组件侧收敛),
///   本层只保证「终态粘滞」——迟到进度不得覆盖终态。
///
/// v2-P2 Task 9(传输抽屉,spec §7):transfer.list 扩为持久历史面
/// (含 `interrupted` 与 `name`),本层增 `filterByKind`(抽屉筛选四档)
/// 与 `jobDisplayName`(任务名列);V3-1 Task 10 起 name 由 daemon 单源
/// 计算(UI 直读,组合规则退役);`interrupted` 计入终态集合(无 live
/// 驱动的历史行,粘滞语义与 done/failed 同门)。

/// 作业状态:与 daemon jobs.rs 的状态串同源。`interrupted` 是 v2-P2 的
/// 持久层重启中断标记(spec §3,store 独有面):daemon 侧 is_terminal_state
/// 不含它(live 语义),抽屉侧视为终态——无驱动、无事件可来,行面按历史
/// 留置(重新发起/清除),不进「传输中」计数。
export type JobState =
  | "queued"
  | "running"
  | "paused"
  | "interrupted"
  | "done"
  | "failed"
  | "cancelled";

/// `event.transfer` 事件帧(emit_locked 字段面;无 src/dst)。
export interface TransferFrame {
  id: string;
  kind: string;
  /// 显示名(首项末段名;v2-P2 仅 transfer.list 种子帧携带,事件帧缺省
  /// 时 reducer 保留前值;缺省/空串展示层回退 id,见 [`jobDisplayName`])。
  name?: string;
  state: string;
  files_done: number;
  files_total: number;
  bytes_done: number;
  bytes_total: number;
  speed_bps: number;
  /// 传输相位(2026-12-03 field B):running 态细分——false = 排队/打洞/
  /// 扫描(准备中),true = 字节在途(传输中)。旧 daemon 缺省 → 兜
  /// false(视为准备中,与旧行为一致)。
  transferring?: boolean;
  /// 中继兜底标记(v2-P1c):走了服务端中继即 true;旧 daemon 事件帧
  /// 缺省此字段,reducer 兜 false。
  relay?: boolean;
  /// 恒存在,null = 无错(非缺席)。
  error: string | null;
  /// 仅 transfer.list 种子帧携带;事件帧缺省时 reducer 保留前值。
  src?: string;
  dst?: string;
  /// 全程平均速度(2026-11-16 用户裁定:完成后仍可见均速)。仅终态帧/
  /// list 种子帧携带(非终态恒缺席,reducer 保留前值);旧 daemon 缺省
  /// → UI 不显。
  speed_avg_bps?: number;
  /// 行序号(2026-11-16 用户裁定「插入序号」):transfer.list 按时序
  /// 排序后按位注入(0=最老),事件帧恒缺——渲染期按 seq 倒序排(Map
  /// 插入序无关);缺 seq 行(纯事件新任务/会话卡)视为最新置顶。
  seq?: number;
}

/// 抽屉消费的 UI 快照:事件帧 + 种子补充的 src/dst。
export interface JobSnapUI extends TransferFrame {
  relay: boolean;
  src: string;
  dst: string;
}

/// 终态集合(粘滞,先到者胜):done/failed/cancelled 与 daemon
/// `is_terminal_state` 同口径,另含 v2-P2 的 `interrupted`(重启中断,
/// store 独有态,抽屉侧按历史终态呈现)。
const TERMINAL_STATES: ReadonlySet<string> = new Set([
  "done",
  "failed",
  "cancelled",
  "interrupted",
]);

/// 是否终态(粘滞语义的判定面:终态后迟到事件一律忽略)。
export function isTerminalState(state: string): boolean {
  return TERMINAL_STATES.has(state);
}

/// 事件收敛 reducer:`applyTransferEvents(prev, evt) -> 新 Map`。
///
/// - 按 id 去重合并:同 id 后者整体胜(最新快照);行序 = **最新在顶**
///   (v3p6 Task 16,spec §5.1-4:全新 id 插队 Map 最前——到达即最新,
///   arrival = recency;既有键 `Map.set` 原位改写,JS Map 对既有键 set
///   不改变迭代位置 → 更新不翻转行序,抽屉行面稳定)。transfer.list
///   种子按 id 升序(老在前)流入同一收敛路径,出 Map 即反转成最新在上。
/// - 终态粘滞:prev 中该作业已终态 → 迟到进度/翻帧整体忽略(返回等价
///   副本;条目引用原样保留,组件 memo 面零成本)。
/// - 事件帧缺 src/dst(线上形态):保留 prev 值;全新 id 且无 src/dst →
///   空串兜底(方向列显示空路径,不崩)。name 缺省同理保留前值。
/// - 事件帧缺 relay(旧 daemon 形态):兜 false;有值即透传。
/// - 纯函数:不改写 prev。
export function applyTransferEvents(
  prev: ReadonlyMap<string, JobSnapUI>,
  evt: TransferFrame,
): Map<string, JobSnapUI> {
  const old = prev.get(evt.id);
  if (old != null && isTerminalState(old.state)) {
    // 终态粘滞:迟到的进度/翻帧不覆盖(与 daemon 侧同一语义,双保险)。
    return new Map(prev);
  }
  const row: JobSnapUI = {
    id: evt.id,
    kind: evt.kind ?? old?.kind ?? "upload",
    // 显示名仅在种子帧在场:缺省保留前值(进度事件不翻掉任务名)。
    name: evt.name ?? old?.name,
    state: evt.state,
    files_done: evt.files_done,
    files_total: evt.files_total,
    bytes_done: evt.bytes_done,
    bytes_total: evt.bytes_total,
    speed_bps: evt.speed_bps,
    transferring: evt.transferring,
    // 中继兜底标记:新 daemon 帧透传,旧 daemon 帧缺省 → false(不误显角标)。
    relay: evt.relay ?? false,
    error: evt.error ?? null,
    src: evt.src ?? old?.src ?? "",
    dst: evt.dst ?? old?.dst ?? "",
    // 终态均速:种子/终态帧携带,非终态帧缺席保留前值(与 src/dst 同款)
    speed_avg_bps: evt.speed_avg_bps ?? old?.speed_avg_bps,
    seq: evt.seq ?? old?.seq,
  };
  if (old == null) {
    // 全新作业:插队到最前(最新建卡在顶)。JS Map 无前插,重建头一槽。
    const front = new Map<string, JobSnapUI>();
    front.set(evt.id, row);
    for (const [k, v] of prev) front.set(k, v);
    return front;
  }
  // 既有键:原位更新(迭代位置保留,行序不翻转)。
  const next = new Map(prev);
  next.set(evt.id, row);
  return next;
}

/// 方向设备对推导(2026-11-16 用户裁定:方向列要看「从哪台到哪台」)。
/// 从种子帧 src/dst(混合形)按 kind 解析设备 id;「本机」端返回空串
/// (展示层渲染本机词)。解析不出(字段缺席/形态意外)返回 null →
/// 展示层回退图标+方向词旧形,不硬造。
///   upload:    src=本机路径(不解析),dst="dev:dir" → [本机, dev]
///   download:  src="dev:path,…"(首项前缀),dst=本机目录 → [dev, 本机]
///   incoming:  src=来源设备裸 id,dst=本机 → [src, 本机]
///   remote_copy: src="fromDev:path,…"(首项前缀),dst="toDev:dir"
///   local_copy: 双端本机
export function dirEndpoints(
  kind: string,
  src: string,
  dst: string,
): [string, string] | null {
  const firstPrefix = (s: string): string => {
    const head = s.split(",")[0] ?? "";
    const i = head.indexOf(":");
    if (i <= 0) return "";
    const p = head.slice(0, i);
    // 设备 id 形校验(32 位 hex):混合形里路径首段(如 Windows 盘符
    // "D")不是设备 id,误解析会造出「D → D」伪对——形不符返回空回退
    return /^[0-9a-f]{32}$/.test(p) ? p : "";
  };
  switch (kind) {
    case "upload":
      // dst 形 "dev:dir";空/形态意外 → null(不硬造「本机→本机」)
      return firstPrefix(dst) ? ["", firstPrefix(dst)] : null;
    case "download":
      return firstPrefix(src) ? [firstPrefix(src), ""] : null;
    case "incoming": {
      // 真形=来源设备裸 id(32 hex);路径形夹具/意外形态回退
      const s = src.trim();
      return /^[0-9a-f]{32}$/.test(s) ? [s, ""] : null;
    }
    case "remote_copy": {
      const from = firstPrefix(src);
      const to = firstPrefix(dst);
      return from && to ? [from, to] : null;
    }
    case "local_copy":
      return ["", ""];
    default:
      return null;
  }
}

/// transfer.list 全量快照 → 作业 Map(连接/重连种子,Task 9 起亦是
/// reinitiate/clear 成功后的对账重拉入口):逐条过 reducer,与事件流同一
/// 收敛路径(终态粘滞同样生效)。快照按 daemon 契约 id 升序(老在前)
/// 流入,前插收敛后 Map 迭代序 = 最新在上(抽屉行面序,spec §5.1-4)。
/// 终态/中断行是抽屉历史面,照收不隐。
export function seedJobs(
  snaps: readonly JobSnapUI[],
): Map<string, JobSnapUI> {
  return snaps.reduce<Map<string, JobSnapUI>>(
    (m, s) => applyTransferEvents(m, s),
    new Map(),
  );
}

/// 速率格式化(bps → 人类可读,纯函数):0 → `0 B/s`;<1024 → 整数字节
/// `N B/s`;此后 KB/s / MB/s / GB/s 进制 1024,恒一位小数(`1.2 MB/s` 形态)。
/// 显示容错:入参来自 daemon 的 u64,恒非负;异常输入按 0 兜底。
export function fmtSpeed(bps: number): string {
  if (!(bps > 0)) return "0 B/s";
  if (bps < 1024) return `${Math.round(bps)} B/s`;
  const UNITS = ["KB", "MB", "GB", "TB"] as const;
  let v = bps / 1024;
  let u = 0;
  while (v >= 1024 && u < UNITS.length - 1) {
    v /= 1024;
    u += 1;
  }
  return `${v.toFixed(1)} ${UNITS[u]}/s`;
}

/// 状态栏速率汇总:down_bps = **running 态**作业速度和(暂停期陈旧值、
/// 终态残留值不计入,显示容错);active = 非终态作业数(排队/运行/暂停
/// 都算「传输中」,与托盘 tooltip 计数同口径)。
export function aggRate(jobs: Iterable<JobSnapUI>): {
  down_bps: number;
  active: number;
} {
  let down_bps = 0;
  let active = 0;
  for (const j of jobs) {
    if (isTerminalState(j.state)) continue;
    active += 1;
    if (j.state === "running") down_bps += j.speed_bps;
  }
  return { down_bps, active };
}

/// 聚合进度比(卡片进度条):bytes_total 已知(>0)→ done/total 夹在
/// [0,1];总量未知(remote_copy/download/incoming 的远端计数面,以及部分
/// 作业起步前)→ null = 不确定态(卡片画动画条,文案显示「…」)。
export function progressRatio(bytes_done: number, bytes_total: number): number | null {
  if (bytes_total <= 0) return null;
  return Math.min(1, Math.max(0, bytes_done / bytes_total));
}

// ---------- 抽屉面(Task 9,spec §7.2) ----------

/// 抽屉筛选四档(全部/发送/接收/调度)。
export type KindFilter = "all" | "upload" | "download" | "remote_copy";

/// 按 kind 过滤抽屉行(纯函数,保 store 迭代序 = 最新在上):「接收」档
/// 同时收 download 与
/// 被动 incoming(spec §2:被动收件传输期间以「接收」行出现);其余档
/// 精确匹配。local_copy 的 live 行会进 list(daemon 侧 live 合并推送,
/// session 卡语义:无持久记录,终态即消失),「调度」档不收、仅「全部」
/// 档可见,终态后无操作按钮(见 TransferDrawer 的 actionsFor 资格面)。
export function filterByKind(jobs: JobSnapUI[], filter: KindFilter): JobSnapUI[] {
  if (filter === "all") return jobs;
  if (filter === "download") {
    return jobs.filter((j) => j.kind === "download" || j.kind === "incoming");
  }
  return jobs.filter((j) => j.kind === filter);
}

/// 任务名列收敛(V3-1 Task 10):daemon 代表名(Task 9 起落 TaskRec.name,
/// 单文件本名/目录顶层名/多项「首项名 等 N 项」)为单一真源,UI 直读、
/// 不再自行拼装「· N 项」——双端各自拼装即「乱名」根源。name 缺省/空串
/// (旧 daemon 帧无 name;病态输入 daemon 自算空名,jobs.rs 注释同口径)
/// 回退 id。入参取结构面(id/name),测试与调用两便。
export function jobDisplayName(job: { id: string; name?: string }): string {
  return job.name != null && job.name !== "" ? job.name : job.id;
}

// ---------- 收起条(P4b Task 8,spec §10 用户裁定) ----------

/// 收起条选任务:显示**最新活动任务**——非终态(queued/running/paused)中
/// 取迭代序**首者**;无活动任务则取**终态迭代序首者**(进度条位显示状态
/// 词的对外观);空 Map → null(收起条显示「传输 · 暂无传输任务」)。
///
/// 「迭代序首者」的语义假设(v3p6 Task 16 起迭代序 = 最新在顶,spec
/// §5.1-4;此前是老在前取末者,语义同为「最新」):作业 Map 全部经
/// applyTransferEvents 收敛,新作业插队最前、既有键 `Map.set` 更新不改
/// 迭代位置——故迭代序 = 建卡序的反转,「迭代序首者」即「最新建卡」,
/// 以此作为 spec「最近更新者」的稳定近似:进度事件更新不翻转顺序,选中
/// 任务不随更新抖动。interrupted 按抽屉口径是终态(TERMINAL_STATES 含
/// 它),归「无活动」分支——中断行是历史行,非活动任务。
export function pickCollapsedJob(
  jobs: ReadonlyMap<string, JobSnapUI>,
): JobSnapUI | null {
  let fallback: JobSnapUI | null = null;
  let picked: JobSnapUI | null = null;
  for (const j of jobs.values()) {
    if (fallback == null) fallback = j;
    if (picked == null && !isTerminalState(j.state)) picked = j;
  }
  return picked ?? fallback;
}

/// 收起条计数徽章三段(P4b Task 8,spec §10;与旧摘要条同口径搬运):
/// active = 非终态作业数(queued/running/paused,aggRate 的 active 同门);
/// interrupted / failed = 各自状态计数(interrupted 按抽屉口径是终态,
/// 不进 active);done/cancelled 不进任何段。零段隐藏、全零整徽章隐藏
/// 由组件侧按返回值处理,本函数只如实报数。
export function collapsedCounts(jobs: ReadonlyMap<string, JobSnapUI>): {
  active: number;
  interrupted: number;
  failed: number;
} {
  let active = 0;
  let interrupted = 0;
  let failed = 0;
  for (const j of jobs.values()) {
    if (j.state === "interrupted") interrupted += 1;
    else if (j.state === "failed") failed += 1;
    else if (!isTerminalState(j.state)) active += 1;
  }
  return { active, interrupted, failed };
}
