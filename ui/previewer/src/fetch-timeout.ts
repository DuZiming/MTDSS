/// 取数看门狗(r70g field #1):文档族取数(pdf 首窗/续 range、text 头窗/
/// 续窗、office 全量)此前**无超时**——远端 ctrl 拨号在切网/对端失联窗
/// 挂起时,fetch 连接建立后永无应答 = 页面恒黑/白无错误面(实机:回环
/// ESTABLISHED 挂死,加载圈转天荒地老)。本助手给每次取数 bounded:
/// 超时 = abort → 调用方既有 catch → 覆盖层 + 重试钮(用户可感知可重试,
/// 不再静默死等)。外层 destroy-abort(调用方自有 AbortController)经
/// 监听穿透合并。
///
/// 预算口径:45s——r42「用户等不及自退」族(300s 属媒体播放首帧窗;文档
/// 取数单窗 45s 已远超正常回环+远端读时延,再长即失联态,错误面更有用)。

/// 单次取数超时(毫秒;常量锚,改值须同步测试)。
export const FETCH_TIMEOUT_MS = 45_000;

// ---------- 在飞覆盖层(V4-1b T5,建票票源 r70g follow-up)----------
// 45s 看门狗窗内零反馈 = 用户无从分辨「在取数」vs「挂死」(r70g 实机
// 黑/白屏拉锯的直接观感)。取数在飞期显全屏 pending 面;引用计数:文档
// 三路(pdf/text/office)可并发,单覆盖层,归零摘除。文案硬编码中文
// (T17-M1 i18n 缺缝既有口径);样式走静态 css(.mtdss-preview__fetch-pending,
// styles.css——CSP 纪律,无运行时注入面)。

let pendingCount = 0;
let pendingEl: HTMLElement | null = null;

/// 取数在飞:覆盖层计数 +1,首枚挂载(body 级固定覆盖,跨容器单件)。
export function fetchPendingEnter(): void {
  pendingCount += 1;
  if (pendingEl != null || typeof document === "undefined") return;
  const el = document.createElement("div");
  el.className = "mtdss-preview__fetch-pending";
  const spinner = document.createElement("div");
  spinner.className = "mtdss-preview__spinner";
  const note = document.createElement("div");
  note.className = "mtdss-preview__fetch-pending__note";
  note.textContent = "正在取数…";
  el.append(spinner, note);
  document.body.append(el);
  pendingEl = el;
}

/// 取数落定(resolve/reject 同面):计数 -1,归零摘除。
export function fetchPendingExit(): void {
  pendingCount = Math.max(0, pendingCount - 1);
  if (pendingCount === 0 && pendingEl != null) {
    pendingEl.remove();
    pendingEl = null;
  }
}

/// fetch + 有界等待(超时 abort;外层 signal 穿透)。在飞期挂 pending
/// 覆盖层(enter/finally-exit 对称;异常路径同面)。
export async function fetchWithTimeout(
  url: string,
  init: RequestInit = {},
  timeoutMs: number = FETCH_TIMEOUT_MS,
): Promise<Response> {
  fetchPendingEnter();
  const outer: AbortSignal | null | undefined = init.signal;
  const ctrl = new AbortController();
  const onOuterAbort = (): void => ctrl.abort();
  if (outer != null) outer.addEventListener("abort", onOuterAbort);
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    return await fetch(url, { ...init, signal: ctrl.signal });
  } finally {
    clearTimeout(timer);
    if (outer != null) outer.removeEventListener("abort", onOuterAbort);
    fetchPendingExit();
  }
}
