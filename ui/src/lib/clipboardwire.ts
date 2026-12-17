/// 超级剪切板 wire 面(V4-2 Task 11):daemon clipboard.* RPC 的 Tauri
/// 命令透传包装与事件订阅,镜像 lib/daemon.ts 的包装纪律(命令名逐字、
/// 参数与 daemon 序列化逐字对齐、事件订阅拆包)。
///
/// **WireEntry 类型钉死在本文件**(跨语言缝的 TS 侧锚,daemon 侧投影为
/// api.rs clipboard_entry_json/clipboard_entry_list_json,任一侧漂移由
/// clipboardwire.test.ts 先红):id/kind/chars/files[{name,size}]/total_size/
/// origin_device/last_device/last_copied_ms/thumbs_n 恒在;text 仅文字条目
/// (list 页 ≤4 KiB 字节帽字符边界截断,截断附 text_truncated:true;全文
/// 经 getEntry);truncated_total 仅文件条目截断时(恒 ≥ 帽+1)。
///
/// 命令面(ipc_bridge.rs 透传;R1 双开关模型):clipboard_list /
/// clipboard_get / clipboard_thumb / clipboard_copy / clipboard_make_newest /
/// clipboard_delete / clipboard_capture_get / clipboard_capture_set /
/// clipboard_capture_now(V4-3 T9 手动导入,Manual 模式导入钮) /
/// clipboard_sync_get / clipboard_sync_set,另加剪切板独立窗三命令
/// (open_clipboard_window / close_clipboard_window /
/// take_clipboard_page_request,lib.rs `--clipboard-page` 路由标记)。
/// 旧 clipboard_confirm / clipboard_import 臂已随 R1 动作拆分退役
/// (confirm→make_newest 改名且不再写系统剪切板;import 钮整面摘除)。
/// 事件面:daemon://clipboard_changed(daemon event.clipboard_changed 经
/// 桥转发,{ids} 增量)、daemon://open-clipboard(单实例回调转发,镜像
/// daemon://open-update;热键 Alt+Shift+V → ui.exe --clipboard-page)。
///
/// **R3b 粘贴传输小窗面**(daemon WM_RENDERFORMAT 远端臂唤起,api.rs
/// transfer_claim/transfer_start/transfer_window_ack 三臂的透传包装 +
/// daemon://open-clipboard-transfer 路由事件(带 entry_id 载荷)+ 冷启动
/// 标记/目标目录转交两取走口 + openTransferWindow 开窗):窗口挂载即
/// ack(解 daemon ≤5s 有界等待)→ claim 渲染 → transfer_start 直落目标
/// 目录;`!error` 哨兵 = 「无法确定粘贴目标」错误态(无退路)。
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/// 条目文件行(daemon 投影恰 {name,size} 两键;路径不出 IPC 面)。
export interface WireEntryFile {
  name: string;
  size: number;
  /// R4m 图标统一面(仅 transfer claim 响应携带;list 面的条目文件
  /// 不带):path 供 EntryThumb 缩略图取数,is_dir 供文件夹图标。
  path?: string;
  is_dir?: boolean;
}

/// 剪切板条目(见模块注:字段与 daemon 投影逐字对齐,text/truncated_total
/// 按 optional 缺省——daemon 侧未截断整键缺省,前端不得依赖恒在)。
export interface WireEntry {
  id: string;
  kind: "text" | "files" | "image";
  text?: string;
  text_truncated?: boolean;
  chars: number;
  files: WireEntryFile[];
  total_size: number;
  origin_device: string;
  last_device: string;
  last_copied_ms: number;
  thumbs_n: number;
  truncated_total?: number;
}

/// clipboard.list 分页(daemon {entries,total};total = 过滤后计数,
/// offset 越界空窗不减 total)。
export interface ClipListPage {
  entries: WireEntry[];
  total: number;
}

/// 双页:current = 每 last_device 最新卡片;history = 全量过滤面。
export type ClipTab = "current" | "history";
/// 类型过滤(history 页;current 页投影不作用)。
export type ClipFilter = "all" | "text" | "files" | "image";

/// list 缺省页长(daemon CLIP_LIST_LIMIT_DEFAULT 对齐;帽 200 在 daemon
/// 侧钳制,UI 不设第二把尺)。
export const CLIP_LIST_DEFAULT_LIMIT = 60;

/// list 参数装配(纯函数,单测钉缺省填充):tab 恒显式(current/history
/// 双页语义不同,不靠 daemon 缺省 history);filter/q/offset/limit 缺省
/// 填 all/""/0/60。参数全量显式发送,桥面(daemon_list 同款)不再整形。
export function clipListParams(
  tab: ClipTab,
  filter: ClipFilter = "all",
  q = "",
  offset = 0,
  limit = CLIP_LIST_DEFAULT_LIMIT,
): { tab: ClipTab; filter: ClipFilter; q: string; offset: number; limit: number } {
  return { tab, filter, q, offset, limit };
}

/// `clipboard.list {tab,filter,q,offset,limit}` → {entries,total}。
export async function listClipboard(
  tab: ClipTab,
  filter?: ClipFilter,
  q?: string,
  offset?: number,
  limit?: number,
): Promise<ClipListPage> {
  return invoke<ClipListPage>("clipboard_list", clipListParams(tab, filter, q, offset, limit));
}

/// `clipboard.get {id}` → 条目全文(text 完整无 4 KiB 预览帽)。未知 id
/// 抛业务错(code 1)。
export async function getEntry(id: string): Promise<WireEntry> {
  return invoke<WireEntry>("clipboard_get", { id });
}

/// `clipboard.thumb {id,index}` → {jpeg_b64}(blob 缺席/越界 = 业务错,
/// UI 回退类型图标)。index 0 基,须 < thumbs_n。
export async function getThumb(id: string, index: number): Promise<{ jpeg_b64: string }> {
  return invoke<{ jpeg_b64: string }>("clipboard_thumb", { id, index });
}

/// `clipboard.make_newest {id}` → {ok:true}(R1 改名自 confirm,「设为
/// 最新」):置顶面 = 翻 last_device/last_copied_ms + 跨端同步;**不再写
/// 系统剪切板**(写入面 = copyEntry 手动 / 自动同步引擎,双开关模型)。
/// 事件无条件广播,UI 刷新面必达。
export async function makeNewest(id: string): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_make_newest", { id });
}

/// `clipboard.copy {id}` → {ok:true}(R1 新增,「复制」):**仅写系统
/// 剪切板**(文字 SetText / 文件延迟渲染壳),零 store 变更零置顶零同步
/// 零事件——列表顺序不动。
export async function copyEntry(id: string): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_copy", { id });
}

/// `clipboard.delete {id}` → {ok:true}(墓碑+广播;幂等恒 ok)。
export async function deleteEntry(id: string): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_delete", { id });
}

/// capture_get 响应(V4-3 T9 增可选 mode 键;未装配/非 Linux = 整键缺省
/// ——前端按 undefined = 非手动形态,不显导入钮)。
export interface CaptureState {
  enabled: boolean;
  /// 剪切板层形态:"auto" = 自动捕获层在场(X11/桥/DataControl),
  /// "manual" = Wayland 降级形态(自动捕获缺席)。缺省 = 未装配/非 Linux。
  mode?: "auto" | "manual";
}

/// `clipboard.capture_get {}` → {enabled, mode?}(settings 权威,R1 默认
/// 开;mode 见 CaptureState)。
export async function captureGet(): Promise<CaptureState> {
  return invoke<CaptureState>("clipboard_capture_get", undefined);
}

/// `clipboard.capture_set {enabled}` → {ok:true}(落 settings 持久化 +
/// 沿命令缝通知 clipwin 挂/摘监听)。
export async function captureSet(enabled: boolean): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_capture_set", { enabled });
}

/// `clipboard.sync_get {}` → {enabled}(R1 新增;自动发送剪切板内容,
/// settings 权威,默认关)。
export async function syncGet(): Promise<{ enabled: boolean }> {
  return invoke<{ enabled: boolean }>("clipboard_sync_get", undefined);
}

/// `clipboard.capture_now {}` → {ok, id}(V4-3 T9 手动导入;经活动层同步
/// 读当前系统板入板,事件刷新两页签)。读失败/无可导入抛业务错(词面直
/// 显——Manual 模式读不中的主呈现面)。仅 Manual 模式的导入钮调达。
export async function captureNow(): Promise<{ ok: boolean; id: string }> {
  return invoke<{ ok: boolean; id: string }>("clipboard_capture_now", undefined);
}

/// `clipboard.sync_set {enabled}` → {ok:true}(R1 新增;落 settings 持久
/// 化;引擎逐变更读权威值,无通知面)。
export async function syncSet(enabled: boolean): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_sync_set", { enabled });
}

// ---------- 事件面 ----------

/// 变更事件窗口名(daemon event.clipboard_changed 经桥转发;payload =
/// {ids:[…]},UI 全量刷新足够)。
export const EV_CLIPBOARD_CHANGED = "daemon://clipboard_changed";

/// 剪切板窗打开路由事件窗口名(单实例回调转发,镜像 daemon://open-update)。
export const EV_OPEN_CLIPBOARD = "daemon://open-clipboard";

/// 订阅剪切板变更事件(payload {ids} 拆包直递)。高频连发场景(批量
/// 记条/对端 push)建议配 [`ClipChangedCoalescer`] 合并后整单重拉。
export function onClipboardChanged(
  cb: (ids: string[]) => void,
): Promise<UnlistenFn> {
  return listen<{ ids: string[] }>(EV_CLIPBOARD_CHANGED, (e) => cb(e.payload.ids));
}

/// 订阅剪切板窗打开路由事件(Task 11):daemon Alt+Shift+V 热键拉起
/// ui.exe --clipboard-page → 第二实例退出 + 单实例回调转发本事件,主窗
/// 前端据此调 openClipboardWindow()。
export function clipboardPageRequested(cb: () => void): Promise<UnlistenFn> {
  return listen(EV_OPEN_CLIPBOARD, () => cb());
}

/// 取走冷启动 `--clipboard-page` 路由标记(Task 11,镜像
/// takeOpenUpdateRequest):ui.exe 直接带参启动(无既有实例转发)时
/// Rust 侧置位;取走即清,幂等。主窗前端挂载时拉一次,有标记即开剪切板
/// 独立窗——与加载耗时解耦的确定式开页面。
export async function takeClipboardPageRequest(): Promise<boolean> {
  return invoke<boolean>("take_clipboard_page_request", undefined);
}

/// 开/置前超级剪切板独立窗(Task 11):单例复用(在场即置前),缺席
/// 运行时创建。侧栏按钮与热键路由双入口共用。
export async function openClipboardWindow(): Promise<void> {
  return invoke<void>("open_clipboard_window", undefined);
}

/// 关闭超级剪切板独立窗(页面 Esc/X 收口;窗 label 定点,仅剪切板页调)。
export async function closeClipboardWindow(): Promise<void> {
  return invoke<void>("close_clipboard_window", undefined);
}

// ---------- 粘贴传输小窗(V4-2 R3b:daemon WM_RENDERFORMAT 远端臂唤起) ----------

/// 目标目录探测失败哨兵(daemon uilaunch::CLIP_TARGET_ERROR 的 TS 镜像,
/// 逐字对齐;`MTDSS_CLIP_TARGET` 载荷等值 = 「无法确定粘贴目标」错误态,
/// 无选择器退路,用户钦定)。
export const CLIP_TARGET_ERROR = "!error";

/// 粘贴传输小窗打开路由事件窗口名(单实例回调转发,镜像
/// daemon://open-clipboard;daemon 粘贴渲染臂拉起 ui.exe
/// `--clipboard-transfer <entry_id>`)。
export const EV_OPEN_CLIPBOARD_TRANSFER = "daemon://open-clipboard-transfer";

/// `clipboard.transfer_claim {entry_id}` 响应(daemon api.rs 投影逐字:
/// 文件清单/总量/来源设备与显示名/缩略图数;truncated_total 仅截断条目
/// 携带)。缩略图另经既有 getThumb 懒取。
export interface TransferClaim {
  files: WireEntryFile[];
  total_size: number;
  truncated_total?: number;
  origin_device: string;
  origin_name: string;
  thumbs_n: number;
}

/// 传输启动冲突策略(skip/overwrite 名单;判定键 = 条目名,与 ctrl 面
/// policy_key(目标目录,名)同口径——窗口预扫产出)。空表 = 无冲突直发。
export interface TransferPolicy {
  skip: string[];
  overwrite: string[];
}

/// `clipboard.transfer_claim {entry_id}` → [`TransferClaim`]。文字条目/
/// 未知 id = 业务错(code 1,调用方呈现)。
/// `clipboard.note_copy {device, paths}` → {ok:true}(in-Synshu Ctrl+C 显式
/// 记条 + 挂延迟渲染壳——Synshu→Explorer 粘贴的接线面,R4c 补)。
/// device = 文件路径坐标系设备(self = 本机);paths = 绝对路径表。
/// `clipboard.arm_shell {device, files}` -> {ok}(R4d:Synshu Ctrl+C **只挂壳
/// 不记条**——用户钦定 Synshu 复制不进超级剪切板;R4i 载荷携 name/size
/// 存 direct claim,传输窗口 claim 面取料)。
export async function armShell(
  device: string,
  files: { path: string; name: string; size: number; is_dir: boolean }[],
): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_arm_shell", { device, files });
}

/// `clipboard.paste_complete {target_dir, names}` → {ok}(R4i 多次粘贴面
/// 收口:传输完成后把落盘文件名表交回 daemon,daemon 直写真实本地
/// HDROP——此后 Ctrl+V = 原生本地粘贴)。fire-and-forget 语义,失败静默
/// (壳滞留 = 下次 Ctrl+V 重开窗口重试,可接受降级)。
export async function pasteComplete(targetDir: string, names: string[], id: string): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_paste_complete", { targetDir, names, id });
}

export async function noteCopy(device: string, paths: string[]): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_note_copy", { device, paths });
}

export async function transferClaim(entryId: string): Promise<TransferClaim> {
  return invoke<TransferClaim>("clipboard_transfer_claim", { entryId });
}

/// `clipboard.transfer_start {entry_id,target_dir,skip?,overwrite?}` →
/// {job_id}(既有 download 作业直落目标目录;策略仅在名单非空时携键,
/// 缺键 = daemon 侧 policy 缺省)。源离线等错误在作业面随传输事件呈现,
/// 同步业务错(dir 非法/条目面)直接抛出。
export async function transferStart(
  entryId: string,
  targetDir: string,
  policy?: TransferPolicy,
): Promise<{ job_id: string }> {
  const params: Record<string, unknown> = {
    entryId,
    targetDir,
  };
  if (policy != null) {
    params.skip = policy.skip;
    params.overwrite = policy.overwrite;
  }
  return invoke<{ job_id: string }>("clipboard_transfer_start", params);
}

/// `clipboard.transfer_window_ack {entry_id}` → {ok:true}(挂载首 RPC,
/// 解 daemon 渲染臂 ≤5s 有界等待;恒 ok 无错误面)。
export async function transferWindowAck(entryId: string): Promise<{ ok: boolean }> {
  return invoke<{ ok: boolean }>("clipboard_transfer_window_ack", { entryId });
}

/// 订阅粘贴传输小窗打开路由事件(镜像 clipboardPageRequested):daemon
/// 渲染臂拉起 ui.exe `--clipboard-transfer <id>` → 单实例回调转发本事件
/// (payload {entry_id}),主窗前端据此调 openTransferWindow();小窗自身
/// 也监听(主窗缺席时的自听补位 + 空闲窗换单)。
export function onClipboardTransferRequested(
  cb: (entryId: string) => void,
): Promise<UnlistenFn> {
  return listen<{ entry_id: string }>(EV_OPEN_CLIPBOARD_TRANSFER, (e) =>
    cb(e.payload.entry_id),
  );
}

/// 取走冷启动 `--clipboard-transfer` 路由标记(镜像
/// takeClipboardPageRequest;载荷 = entry_id):ui.exe 直接带参启动(无
/// 既有实例转发)时 Rust 侧置位;取走即清,幂等。主窗前端挂载时拉一次,
/// 有载荷即开粘贴传输小窗。
export async function takeClipboardTransferRequest(): Promise<string | null> {
  return invoke<string | null>("take_clipboard_transfer_request", undefined);
}

/// 取走 `--clipboard-transfer <entry_id>` 唤起单落盘的目标目录转交载荷
/// (daemon spawn 进程写 `MTDSS_CLIP_TARGET` 值,读走即焚;读失败/缺席 =
/// null,调用方按哨兵同款错误态收口——环境变量不跨单实例进程边界,暖启
/// 转发面靠本缝把目标目录送进窗口进程)。
export async function takeClipboardTransferTarget(entryId: string): Promise<string | null> {
  return invoke<string | null>("take_clipboard_transfer_target", { entryId });
}

/// 开/置前粘贴传输小窗(R3b):单例复用(在场即置前,新单由小窗自听
/// 接),缺席运行时创建(boot 注入 entry_id,initialization_script)。主窗
/// 路由监听与冷启动标记消费共用此入口。
export async function openTransferWindow(entryId: string): Promise<void> {
  return invoke<void>("open_clipboard_transfer_window", { entryId });
}

// ---------- 变更静默窗合并 ----------

/// 静默窗长(毫秒):人手速内连发(批量删除/对端 push 连发)收敛为一轮
/// 刷新的上界延迟——窗内新事件重置计时,末发后满窗才回调。
export const CLIP_CHANGED_QUIET_MS = 120;

/// clipboard_changed 去抖合并器(纯逻辑,单测直驱):push 进的 id 集
/// 在静默窗内累积,末次 push 后满窗一次回调(按首见序去重合并)。经典
/// 尾沿去抖语义:窗内新 push 重置计时。卸载走 [`dispose`](挂起窗取消,
/// 不再触发)。
export class ClipChangedCoalescer {
  private readonly pending = new Set<string>();
  private timer: ReturnType<typeof setTimeout> | null = null;

  constructor(
    private readonly fire: (ids: string[]) => void,
    private readonly quietMs: number = CLIP_CHANGED_QUIET_MS,
  ) {}

  /// 记入一批变更 id 并重置静默窗(经典去抖:窗内新 push 推迟回调)。
  push(ids: readonly string[]): void {
    if (ids.length === 0) return;
    for (const id of ids) this.pending.add(id);
    if (this.timer != null) clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = null;
      const out = [...this.pending];
      this.pending.clear();
      if (out.length > 0) this.fire(out);
    }, this.quietMs);
  }

  /// 收口(组件卸载):取消挂起窗并清累积集,之后不再触发。
  dispose(): void {
    if (this.timer != null) clearTimeout(this.timer);
    this.timer = null;
    this.pending.clear();
  }
}
