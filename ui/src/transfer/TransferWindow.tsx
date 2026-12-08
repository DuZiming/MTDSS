/// 粘贴传输小窗(V4-2 R3b):daemon WM_RENDERFORMAT 远端臂唤起
/// (ui.exe `--clipboard-transfer <entry_id>` + `MTDSS_CLIP_TARGET` 目标
/// 目录经启动进程落盘转交,lib.rs/ipc_bridge 面)。生命周期:
/// ①挂载即 `transfer_window_ack`(**首 RPC,先于一切其他工作**——解
/// daemon 渲染臂 ≤5s 有界等待);②stash 读走即焚取目标目录,`!error`
/// 哨兵/缺席 = 「无法确定粘贴目标」错误态(无选择器退路,用户钦定);
/// ③`transfer_claim` 渲染文件清单(缩略图懒取,复用 EntryCard 会话级
/// 缓存);④目标目录**重名预扫**(daemon `list` device="self" 短路直调
/// 本机 fs,主窗粘贴预扫同款)——零冲突直发 `transfer_start`,有冲突弹
/// 重名对话(跳过/覆盖逐条 + 全部跳过/全部覆盖批量,四键语义与主窗
/// ConflictDialog 同源,本窗无 App.css 故以内联样式镜像同词面);
/// ⑤进度 = 既有传输事件流(daemon://transfer 按 job_id 过滤);
/// done「打开文件夹」(plugin-opener)/failed「重试」(同参重发
/// transfer_start)/源离线等起步业务错 = 原因+关闭;
/// ⑥**关窗即取消**(Esc/X/取消钮在作业活跃时先 `transfer.cancel`,无
/// 确认层,用户钦定)。
///
/// 单例与路由:窗 label "clipboard-transfer"(capabilities windows 已
/// 点名);运行时创建走 open_clipboard_transfer_window(boot 注入
/// entry_id);窗在场时 `daemon://open-clipboard-transfer` 事件由本窗
/// 自听接(空闲态换单重走全流程,忙态仅聚焦不接——daemon 侧 ≤5s 超时
/// toast 兜底);主窗监听器负责窗缺席时的创建(镜像 open-clipboard)。
///
/// 样式纪律沿 ClipboardWindow 壳:React 内联样式 + themes.css 令牌,零
/// 字面色、零运行时 <style>(field r14 #2 CSP 教训);主题:入口
/// main.tsx 挂载前落 data-theme,挂载后 storage 事件尽力跟随。
import { useCallback, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { getCurrentWindow } from "@tauri-apps/api/window";

import { fetchThumb } from "../clipboard/EntryCard";
import { IcFileTyped, type IconTintKey } from "../components/icons";
import { fmtMtime, fmtSize, type FsEntry } from "../lib/browse";
import {
  CLIP_TARGET_ERROR,
  pasteComplete,
  takeClipboardTransferRequest,
  takeClipboardTransferTarget,
  transferClaim,
  transferStart,
  transferWindowAck,
  type TransferClaim,
  type TransferPolicy,
} from "../lib/clipboardwire";
import {
  daemonList,
  daemonTransferCancel,
  daemonTransferPause,
  daemonTransferResume,
  listenTransfer,
} from "../lib/daemon";
import { fileTypeName, fileTypeTintKey } from "../lib/filetype";
import {
  applyAllDecisions,
  groupConflicts,
  policyFromDecisions,
  scanConflicts,
  undecidedCount,
  type Conflict,
  type ConflictDecision,
  type DecisionMap,
} from "../lib/conflict";
import { fmtSpeed, isTerminalState, progressRatio, type TransferFrame } from "../lib/transfer";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { loadTheme, THEME_STORAGE_KEY } from "../lib/theme";

/// 窗口生命周期相位(base 渲染面 = target 在场后的全部相位;footer 随
/// 相位换装)。
type Phase =
  | "boot" // 解析 entry/target 中(壳,无内容)
  | "targetError" // 无目标(哨兵/转交缺席):错误态+关闭,无选择器退路
  | "loading" // claim 拉取中
  | "ready" // 清单渲染;预扫中或重名对话待决(conflicts 非空 = 叠层)
  | "scanError" // 目标目录预扫失败:重试/关闭
  | "starting" // transfer_start 在途(起步竞态:作业 id 未回)
  | "downloading" // 作业进行(事件流驱动)
  | "done" // 完成:打开文件夹
  | "failed" // 作业失败:重试(同参重发)/关闭
  | "startError"; // transfer_start 业务错(源离线等):原因+关闭

/// boot 载荷(open_clipboard_transfer_window initialization_script 注入;
/// popout.rs boot 缝同款,webview 每次加载先于页面脚本执行)。
interface TransferBoot {
  entry_id: string;
}

function readBootEntryId(): string | null {
  const w = window as unknown as { __MTDSS_TRANSFER_BOOT__?: TransferBoot };
  const id = w.__MTDSS_TRANSFER_BOOT__?.entry_id;
  return typeof id === "string" && id !== "" ? id : null;
}

/// RPC 抛出值 → 人读错误串(daemon 业务错原样上抛为「code N: …」串或
/// JSON 文本;空/异形落回调用方给的兜底词)。
function xferErr(e: unknown, fallback: string): string {
  const m = typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
  const s = m.trim();
  return s !== "" ? s : fallback;
}

// ---------- 样式(内联 + token) ----------

const rootStyle: CSSProperties = {
  display: "flex",
  flexDirection: "column",
  height: "100%",
  background: "var(--surface)",
};

/// 目标块:标签 + 只读路径(可选中复制)+ 来源/项数/总量一行。
const headStyle: CSSProperties = {
  flexShrink: 0,
  display: "flex",
  flexDirection: "column",
  gap: 4,
  padding: "12px 14px 10px",
  borderBottom: "1px solid var(--hair)",
  background: "var(--chrome)",
};

const targetLabelStyle: CSSProperties = {
  fontSize: 11,
  color: "var(--muted)",
};

const targetPathStyle: CSSProperties = {
  fontSize: 12.5,
  fontWeight: 600,
  color: "var(--text)",
  lineHeight: 1.5,
  wordBreak: "break-all",
  userSelect: "text",
  maxHeight: "3.2em",
  overflow: "hidden",
};

const metaStyle: CSSProperties = {
  fontSize: 11.5,
  color: "var(--muted)",
};

/// 文件清单(flex 1 滚动):行 = 缩略格 + 名 + 大小。
/// 列表区行数帽(R4j 用户钦定:≤10 行全显随内容自适应,>10 定 10 行
/// 内部滚动)。46px/行(36 缩略格 + 2×4 行距 + 2 间隙)+ 上下 8px 内衬。
const CLIP_XFER_MAX_ROWS = 10;
const CLIP_XFER_LIST_MAX_H = CLIP_XFER_MAX_ROWS * 46 + 16;

const listStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  overflowY: "auto",
  maxHeight: CLIP_XFER_LIST_MAX_H,
  padding: "8px 14px",
  display: "flex",
  flexDirection: "column",
  gap: 2,
};

const rowStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 10,
  padding: "4px 6px",
  borderRadius: 6,
  minWidth: 0,
};

const rowNameStyle: CSSProperties = {
  fontSize: 12.5,
  color: "var(--text)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
  minWidth: 0,
  flex: "1 1 auto",
};

const rowSizeStyle: CSSProperties = {
  fontSize: 11.5,
  color: "var(--muted)",
  flexShrink: 0,
};

const tileSize = 36;
const tileStyle: CSSProperties = {
  width: tileSize,
  height: tileSize,
  borderRadius: 6,
  border: "1px solid var(--hair)",
  overflow: "hidden",
  display: "inline-flex",
  alignItems: "center",
  justifyContent: "center",
  flexShrink: 0,
};

/// footer:状态/进度 + 右侧动作钮。
const footStyle: CSSProperties = {
  flexShrink: 0,
  display: "flex",
  alignItems: "center",
  gap: 8,
  padding: "10px 14px",
  borderTop: "1px solid var(--hair)",
  background: "var(--chrome)",
  minHeight: 54,
};

const mutedStyle: CSSProperties = {
  fontSize: 12,
  color: "var(--muted)",
};

const errStyle: CSSProperties = {
  fontSize: 12,
  color: "var(--err)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
  flex: "1 1 auto",
  minWidth: 0,
};

const okStyle: CSSProperties = {
  fontSize: 12.5,
  fontWeight: 600,
  color: "var(--ok)",
  flex: "1 1 auto",
  minWidth: 0,
};

const btnStyle: CSSProperties = {
  border: "1px solid var(--hair)",
  borderRadius: 4,
  padding: "6px 14px",
  background: "var(--surface)",
  color: "var(--text)",
  cursor: "pointer",
  fontSize: 12.5,
  flexShrink: 0,
};

const btnPrimaryStyle: CSSProperties = {
  ...btnStyle,
  background: "var(--accent)",
  borderColor: "var(--accent)",
  color: "var(--on-accent)",
};

const barTrackStyle: CSSProperties = {
  height: 6,
  borderRadius: 999,
  background: "var(--rowhair)",
  overflow: "hidden",
};

const barFillStyle: CSSProperties = {
  height: "100%",
  borderRadius: 999,
  background: "var(--accent)",
};

const progressBoxStyle: CSSProperties = {
  flex: "1 1 auto",
  minWidth: 0,
  display: "flex",
  flexDirection: "column",
  gap: 5,
};

const statStyle: CSSProperties = {
  fontSize: 11.5,
  color: "var(--muted)",
  whiteSpace: "nowrap",
  overflow: "hidden",
  textOverflow: "ellipsis",
};

/// 整幅居中态(boot 错误面)。
const centerStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  display: "flex",
  flexDirection: "column",
  alignItems: "center",
  justifyContent: "center",
  gap: 8,
  padding: 20,
  textAlign: "center",
};

/// 重名对话叠层(mask + 面板;App.css .dialog-mask/.dialog 面的内联镜像
/// ——本窗独立页不进主窗样式包)。
const maskStyle: CSSProperties = {
  position: "fixed",
  inset: 0,
  zIndex: 60,
  background: "var(--mask)",
  display: "flex",
  alignItems: "center",
  justifyContent: "center",
};

const panelStyle: CSSProperties = {
  width: 360,
  maxWidth: "calc(100vw - 32px)",
  background: "var(--surface)",
  borderRadius: 8,
  boxShadow: "var(--shadow-card)",
  padding: "16px 18px",
};

const panelTitleStyle: CSSProperties = {
  margin: "0 0 8px",
  fontSize: 14,
  fontWeight: 600,
  color: "var(--text)",
};

const panelBodyStyle: CSSProperties = {
  margin: "0 0 12px",
  fontSize: 12.5,
  color: "var(--muted)",
  lineHeight: 1.7,
};

const conflictRowStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 8,
  padding: "6px 0",
  borderTop: "1px solid var(--rowhair)",
};

const conflictNameStyle: CSSProperties = {
  fontSize: 12.5,
  fontWeight: 600,
  color: "var(--text)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
  minWidth: 0,
  flex: "1 1 auto",
};

const conflictMetaStyle: CSSProperties = {
  fontSize: 11,
  color: "var(--muted)",
  flexShrink: 0,
};

const decidedStyle: CSSProperties = {
  fontSize: 11.5,
  color: "var(--muted)",
  flexShrink: 0,
};

const actionsStyle: CSSProperties = {
  display: "flex",
  justifyContent: "flex-end",
  gap: 8,
};

// ---------- 子件 ----------

/// 动作钮(文本;primary = accent 实底)。
function Btn({
  primary = false,
  onClick,
  children,
}: {
  primary?: boolean;
  onClick(): void;
  children: ReactNode;
}) {
  return (
    <button type="button" style={primary ? btnPrimaryStyle : btnStyle} onClick={onClick}>
      {children}
    </button>
  );
}

/// 类型淡染占位格(缩略图缺位;EntryCard TintedTile 的 36px 缩配)。
function MiniTint({ name }: { name: string }) {
  const tint = fileTypeTintKey(name, false);
  const tintVar =
    tint === "generic" || tint === "folder"
      ? "var(--icon-file-edge)"
      : `var(--icon-tint-${tint})`;
  return (
    <span
      style={{ ...tileStyle, background: `color-mix(in srgb, ${tintVar} 10%, var(--rowhair))` }}
      title={name}
    >
      <IcFileTyped tintKey={tint as IconTintKey} size={18} />
    </span>
  );
}

/// 单格缩略图:得图出图,缺图落类型淡染占位(懒取复用 EntryCard 的会话
/// 级缓存 fetchThumb——同一 (id,index) 双窗共享,失败不毒化格位)。
function MiniThumb({ id, index, name }: { id: string; index: number; name: string }) {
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
  if (url != null) {
    return (
      <span style={{ ...tileStyle, background: "var(--rowhair)" }} title={name}>
        <img
          src={url}
          alt=""
          draggable={false}
          style={{ width: "100%", height: "100%", objectFit: "cover", display: "block" }}
        />
      </span>
    );
  }
  return <MiniTint name={name} />;
}

/// 冲突问询行单侧描述:类型 + 大小(文件)+ 修改时间(目标侧且非 0)。
/// 主窗 ConflictDialog sideText 逐字镜像(类型词与三视图同源
/// fileTypeName,spec §8;空名取词表的「文件夹」/「文件」两词)。
function sideText(isDir: boolean, size: number, mtime?: number): string {
  const type = fileTypeName("", isDir);
  if (isDir) return type;
  const sizePart = `${type},${fmtSize(size, false)}`;
  return mtime != null && mtime !== 0 ? `${sizePart},${fmtMtime(mtime)}` : sizePart;
}

/// 重名对话(R3b):逻辑面与主窗 ConflictDialog 同源(lib/conflict 全套
/// 纯函数 + conflict.* 同词面),样式以内联镜像(独立页无 App.css)。
/// 四键:跳过/覆盖逐条 + 批量 全部跳过/全部覆盖(只作用剩余未决项);
/// 全部决完自动放行。取消(Esc 经窗级收口/遮罩点击)= 放弃本次(关窗,
/// 作业尚未起)。
function TransferConflictDialog({
  conflicts,
  onResolve,
  onCancel,
}: {
  conflicts: Conflict[];
  onResolve(policy: TransferPolicy): void;
  onCancel(): void;
}) {
  const { t } = useTranslation();
  const [decisions, setDecisions] = useState<DecisionMap>({});
  // 冲突集翻批即清决策(同一会话内预扫结果变化属异常路径,重置最诚实)。
  useEffect(() => {
    setDecisions({});
  }, [conflicts]);

  const { single, rows } = groupConflicts(conflicts);
  const undecided = undecidedCount(rows, decisions);

  // 单行决策:决策表在 setState 外计算(StrictMode 双调 updater 防御,
  // 主窗 ConflictDialog 同款纪律),最后一条未决即刻落定放行。
  const decide = (rel: string, d: ConflictDecision) => {
    const next = { ...decisions, [rel]: d };
    setDecisions(next);
    if (undecidedCount(rows, next) === 0) {
      onResolve(policyFromDecisions(rows, next));
    }
  };
  const decideAll = (d: ConflictDecision) => {
    const next = applyAllDecisions(decisions, rows, d);
    setDecisions(next);
    onResolve(policyFromDecisions(rows, next));
  };

  return (
    <div style={maskStyle} role="presentation" onClick={onCancel}>
      <div
        style={panelStyle}
        role="alertdialog"
        aria-modal="true"
        aria-label={t("conflict.title")}
        onClick={(e) => e.stopPropagation()}
      >
        <p style={panelTitleStyle}>{t("conflict.title")}</p>
        <p style={panelBodyStyle}>
          {single
            ? t("conflict.singleBody", { name: rows[0]?.rel ?? "" })
            : t("conflict.batchBody", { count: rows.length })}
        </p>
        <div style={{ marginBottom: 14, maxHeight: 240, overflowY: "auto" }}>
          {rows.map((c) => (
            <div key={c.rel} style={conflictRowStyle}>
              <div style={{ minWidth: 0, flex: "1 1 auto" }}>
                <div style={conflictNameStyle} title={c.rel}>
                  {c.rel}
                </div>
                <div style={conflictMetaStyle}>
                  {t("conflict.src")} {sideText(c.src_is_dir, c.src_size)}
                  {" · "}
                  {t("conflict.dst")} {sideText(c.dst_is_dir, c.dst_size, c.dst_mtime_ms)}
                </div>
              </div>
              {decisions[c.rel] == null ? (
                <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
                  <button type="button" style={btnStyle} onClick={() => decide(c.rel, "skip")}>
                    {t("conflict.skip")}
                  </button>
                  <button
                    type="button"
                    style={btnStyle}
                    onClick={() => decide(c.rel, "overwrite")}
                  >
                    {t("conflict.overwrite")}
                  </button>
                </div>
              ) : (
                <span style={decidedStyle}>
                  {decisions[c.rel] === "skip"
                    ? t("conflict.willSkip")
                    : t("conflict.willOverwrite")}
                </span>
              )}
            </div>
          ))}
        </div>
        <div style={actionsStyle}>
          <Btn onClick={onCancel}>{t("common.cancel")}</Btn>
          {!single && (
            <>
              <Btn onClick={() => decideAll("skip")}>
                {t("conflict.skipAll", { count: undecided })}
              </Btn>
              <Btn primary onClick={() => decideAll("overwrite")}>
                {t("conflict.overwriteAll", { count: undecided })}
              </Btn>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

// ---------- 主件 ----------

export default function TransferWindow() {
  const { t } = useTranslation();
  const [phase, setPhase] = useState<Phase>("boot");
  const [entryId, setEntryId] = useState<string>("");
  const [target, setTarget] = useState<string>("");
  const [claim, setClaim] = useState<TransferClaim | null>(null);
  const [conflicts, setConflicts] = useState<Conflict[] | null>(null);
  const [job, setJob] = useState<TransferFrame | null>(null);
  const [errText, setErrText] = useState<string>("");
  const [lastPolicy, setLastPolicy] = useState<TransferPolicy>({ skip: [], overwrite: [] });

  /// 唤起顶替序(每次 begin/preScan/start 递增;await 返回后比对,过期
  /// 即弃——自听换单/重试的竞态收口面)。
  const runSeqRef = useRef(0);
  const startedRef = useRef(false);
  const phaseRef = useRef<Phase>("boot");
  const entryIdRef = useRef("");
  const targetRef = useRef("");
  const claimRef = useRef<TransferClaim | null>(null);
  const jobIdRef = useRef<string | null>(null);
  const jobStateRef = useRef<string | null>(null);
  const startPromiseRef = useRef<Promise<void> | null>(null);
  /// 高度自适应量高锚(R4j):head/list/foot 三段实测高,claim 到手后
  /// 按文件数(≤10 全显,>10 列表内滚)一次性 set_size。
  const headElRef = useRef<HTMLDivElement | null>(null);
  const listElRef = useRef<HTMLDivElement | null>(null);
  const footElRef = useRef<HTMLDivElement | null>(null);
  /// 最近一次发班的冲突裁决(R4i 回写面:done 时按 skip 名单扣除落盘
  /// 文件表;直接读 state 在 [t] 依赖的事件流闭包里会拿到陈旧值,走 ref)。
  const lastPolicyRef = useRef<TransferPolicy>({ skip: [], overwrite: [] });
  /// 回写一次性闸(R4i:done 帧只回写一次;换单/重试时重置)。
  const pasteBackRef = useRef(false);
  /// 本轮回写守卫 id(R4i:发班时记 id,done 回写恰配 daemon 在场 pending
  /// 壳;传输期间剪贴板被翻动则 daemon 侧整笔跳过,不覆写用户内容)。
  const runIdRef = useRef<string | null>(null);
  useEffect(() => {
    phaseRef.current = phase;
  }, [phase]);

  /// R4k 高度自适应修正:列表是 flex:1 在定高根里被压过,offsetHeight
  /// 量到的是「窗口剩多少」不是「内容要多少」(R4j 恒 260 的根因)——
  /// 改量 scrollHeight(真实内容高,maxHeight 收口前),按 [claim,phase]
  /// 复量(下载相位的 footer 更高),只增不减(高度基准 ref,防相位回
  /// 落闪跳)。下限 220、上限 720。
  const heightRef = useRef(220);
  useEffect(() => {
    if (claim == null) return;
    const raf = requestAnimationFrame(() => {
      const head = headElRef.current?.offsetHeight ?? 88;
      const listContent = listElRef.current?.scrollHeight ?? 0;
      const list = Math.min(listContent, CLIP_XFER_LIST_MAX_H);
      const foot = footElRef.current?.offsetHeight ?? 56;
      const h = Math.min(720, Math.max(220, head + list + foot + 2));
      if (h > heightRef.current) {
        heightRef.current = h;
        void getCurrentWindow()
          .setSize(new LogicalSize(440, h))
          .catch(() => {});
      }
    });
    return () => cancelAnimationFrame(raf);
  }, [claim, phase]);

  /// 同参重试面(failed 相位):重发 transfer_start(引擎侧续传),沿用
  /// 上次冲突裁决。
  const lastRunRef = useRef<{ id: string; tgt: string } | null>(null);

  /// 起作业(/dialog 放行、failed 重试共用):作业 id 回填前 phase=
  /// starting(起步竞态面),回填后 downloading,事件流接管。
  const startTransfer = useCallback(
    (id: string, tgt: string, policy: TransferPolicy) => {
      const seq = ++runSeqRef.current;
      const live = () => runSeqRef.current === seq;
      setConflicts(null);
      setLastPolicy(policy);
      lastPolicyRef.current = policy;
      pasteBackRef.current = false;
      runIdRef.current = id;
      setPhase("starting");
      const p = (async () => {
        try {
          const { job_id } = await transferStart(
            id,
            tgt,
            policy.skip.length + policy.overwrite.length > 0 ? policy : undefined,
          );
          if (!live()) return;
          jobIdRef.current = job_id;
          jobStateRef.current = null;
          // R4j 进度种子:download 作业的 bytes_total 在源端 manifest 到达
          // 前为 0(活动帧 1s 节流窗内条恒空)——claim 的精确大小表起班
          // 即种子,活动帧到达后接管刷新(首帧起就是真实比例)。
          const c = claimRef.current;
          setJob({
            id: job_id,
            kind: "download",
            state: "running",
            files_done: 0,
            files_total: c?.files.length ?? 0,
            bytes_done: 0,
            bytes_total: c?.total_size ?? 0,
            speed_bps: 0,
            transferring: false,
            error: null,
          });
          setPhase("downloading");
        } catch (e) {
          if (!live()) return;
          setErrText(xferErr(e, t("clipxfer.startFailed")));
          setPhase("startError");
        } finally {
          // 在途引用收口:仍属本轮才清(被顶替时新 run 已持有自己的引用)
          if (live()) startPromiseRef.current = null;
        }
      })();
      startPromiseRef.current = p;
    },
    [t],
  );

  /// 重名预扫(daemon list device="self" 短路本机 fs):零冲突直发,
  /// 有冲突置对话(ready 基底叠层),list 失败 = scanError(重试/关闭;
  /// 不静默裸发——用户钦定冲突预扫口径,预扫不可得就明示)。
  const preScan = useCallback(
    (id: string, tgt: string, c: TransferClaim) => {
      const seq = ++runSeqRef.current;
      const live = () => runSeqRef.current === seq;
      (async () => {
        let entries: FsEntry[];
        try {
          const listing = await daemonList("self", tgt);
          entries = listing.entries;
        } catch {
          if (live()) setPhase("scanError");
          return;
        }
        if (!live()) return;
        const found = scanConflicts(
          c.files.map((f) => ({ name: f.name, is_dir: false, size: f.size })),
          entries,
        );
        if (found.length > 0) {
          setConflicts(found);
          return;
        }
        startTransfer(id, tgt, { skip: [], overwrite: [] });
      })();
    },
    [startTransfer],
  );

  /// 唤起主流程(冷启动 boot 载荷 / 自听换单共用):①首 RPC ack →
  /// ②stash 目标目录(哨兵=错误态)→ ③claim → ④预扫/直发。
  const begin = useCallback(
    (id: string) => {
      const seq = ++runSeqRef.current;
      const live = () => runSeqRef.current === seq;
      // ① 挂载首 RPC:ack(先于一切其他工作;daemon 渲染臂 ≤5s 有界等待)
      void transferWindowAck(id).catch(() => {});
      entryIdRef.current = id;
      setEntryId(id);
      setClaim(null);
      setConflicts(null);
      setJob(null);
      setErrText("");
      jobIdRef.current = null;
      jobStateRef.current = null;
      startPromiseRef.current = null;
      pasteBackRef.current = false;
      runIdRef.current = null;
      setPhase("loading");
      (async () => {
        // ② 目标目录:daemon 拉起的带参进程落盘转交,本窗读走即焚;哨兵/
        // 缺席 = 「无法确定粘贴目标」错误态(无选择器退路,用户钦定)。
        let tgt: string | null = null;
        try {
          tgt = await takeClipboardTransferTarget(id);
        } catch {
          tgt = null;
        }
        if (!live()) return;
        if (tgt == null || tgt === CLIP_TARGET_ERROR) {
          setPhase("targetError");
          return;
        }
        targetRef.current = tgt;
        setTarget(tgt);
        // ③ claim 清单(文字条目/未知 id = 业务错 → 原因+关闭)
        let c: TransferClaim;
        try {
          c = await transferClaim(id);
        } catch (e) {
          if (!live()) return;
          setErrText(xferErr(e, t("clipxfer.claimFailed")));
          setPhase("startError");
          return;
        }
        if (!live()) return;
        claimRef.current = c;
        setClaim(c);
        lastRunRef.current = { id, tgt };
        setPhase("ready");
        // ④ 重名预扫 → 零冲突直发 / 有冲突对话
        preScan(id, tgt, c);
      })();
    },
    [preScan, t],
  );

  /// 挂载:boot 载荷优先(运行时创建),缺席落冷启动标记取走口(防御
  /// 面——正常路径标记由主窗消费)。StrictMode 双调防御:boot 消费只跑
  /// 一次(ack 幂等无害,但取走口消费必须单次)。
  useEffect(() => {
    if (startedRef.current) return;
    startedRef.current = true;
    const bootId = readBootEntryId();
    if (bootId != null) {
      begin(bootId);
      return;
    }
    void takeClipboardTransferRequest()
      .then((id) => {
        if (id != null) begin(id);
        else setPhase("targetError");
      })
      .catch(() => setPhase("targetError"));
  }, [begin]);

  /// 传输事件流(既有面,零新 RPC):按 job_id 过滤;终态翻相位——done
  /// / failed(错误保词)/ cancelled(已取消,关闭收口)/ interrupted
  /// (按失败呈现,重试面同款)。迟到帧经 live 序自然作废(换单/重试后
  /// jobIdRef 已换)。
  useEffect(() => {
    const un = listenTransfer((frame) => {
      if (frame.id !== jobIdRef.current) return;
      jobStateRef.current = frame.state;
      setJob(frame);
      if (frame.state === "done") {
        setPhase("done");
        // R4j 用户钦定:完成即自动收窗(~1s 给 ✓ 一个可见瞬间;done 相位
        // 无交互面,关窗对终态作业是纯销毁)。
        window.setTimeout(() => {
          void getCurrentWindow().close().catch(() => {});
        }, 1000);
        // R4i 多次粘贴收口:done 即把落盘文件名表(扣除 skip 裁决)交回
        // daemon,daemon 直写真实本地 HDROP → 后续 Ctrl+V = 原生本地
        // 粘贴。fire-and-forget(失败静默:壳滞留 = 下次 Ctrl+V 重开窗口
        // 重试,可接受降级);一次性闸防重复帧。
        const runId = runIdRef.current;
        if (!pasteBackRef.current && runId != null && claimRef.current != null && targetRef.current !== "") {
          pasteBackRef.current = true;
          const skip = lastPolicyRef.current.skip;
          const names = claimRef.current.files
            .map((f) => f.name)
            .filter((n) => !skip.includes(n));
          if (names.length > 0) {
            void pasteComplete(targetRef.current, names, runId).catch(() => {});
          }
        }
      } else if (frame.state === "cancelled") {
        setErrText(t("transfer.state.cancelled"));
        setPhase("startError");
      } else if (isTerminalState(frame.state)) {
        setErrText(frame.error ?? t("clipxfer.failedLabel"));
        setPhase("failed");
      }
    });
    return () => {
      void un.then((u) => u());
    };
  }, [t]);

  /// 关窗即取消(用户钦定,无确认层):作业活跃(starting 起步竞态含)
  /// 时先发 transfer.cancel(短竞速只保证 invoke 出 webview,不等回执),
  /// 随后销毁;终态/无作业 = 原生关闭直通。Esc 与取消钮同走 close()
  /// 汇入本收口(单一代码路径)。
  useEffect(() => {
    const un = getCurrentWindow().onCloseRequested(async (e) => {
      const activeJob =
        jobIdRef.current != null && !isTerminalState(jobStateRef.current ?? "");
      if (activeJob || phaseRef.current === "starting") {
        e.preventDefault();
        // R3 评审 Important#1 收口:先藏窗(观感即关),再**顺序等 cancel
        // 落地**(3s 帽,webview 存活期间 invoke 必达 daemon)才销毁——
        // 竞速窗形态下 destroy 先于 invoke 到达=取消丢失、作业孤儿后台
        // 续跑,违「不放后台」钦定;顺序化后唯一残留面=IPC 断连(进程
        // 亡),任务卡可见可手取消为兜底。
        void getCurrentWindow().hide().catch(() => {});
        try {
          if (phaseRef.current === "starting" && startPromiseRef.current != null) {
            // 起步竞态:作业 id 未回,先等 transfer_start 落定(带超时)
            await Promise.race([
              startPromiseRef.current.catch(() => {}),
              new Promise((r) => setTimeout(r, 3000)),
            ]);
          }
          const jid = jobIdRef.current;
          if (jid != null && !isTerminalState(jobStateRef.current ?? "")) {
            await Promise.race([
              daemonTransferCancel(jid).catch(() => {}),
              new Promise((r) => setTimeout(r, 3000)),
            ]);
          }
        } catch {
          // 收口放行:关窗优先,取消尽力面
        }
      }
      void getCurrentWindow().destroy().catch(() => {});
    });
    return () => {
      void un.then((u) => u());
    };
  }, []);

  /// Esc = 关窗(汇入 onCloseRequested 单一收口;重名对话在场时对话自身
  /// 不拦 Esc——放弃本次 = 关窗,同一语义)。
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") {
        void getCurrentWindow().close().catch(() => {});
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  /// 主题跟随(尽力面,ClipboardWindow 同款):storage 事件到达即重落
  /// data-theme;窗重开时入口 main.tsx 必取最新持久化主题。
  useEffect(() => {
    const onStorage = (e: StorageEvent): void => {
      if (e.key === THEME_STORAGE_KEY || e.key === null) {
        document.documentElement.dataset.theme = loadTheme();
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  const closeWindow = useCallback(() => {
    void getCurrentWindow().close().catch(() => {});
  }, []);

  const retryScan = useCallback(() => {
    const c = claimRef.current;
    const id = entryIdRef.current;
    const tgt = targetRef.current;
    if (c == null || id === "" || tgt === "") return;
    setConflicts(null);
    setPhase("ready");
    preScan(id, tgt, c);
  }, [preScan]);

  const retryStart = useCallback(() => {
    const run = lastRunRef.current;
    if (run == null) return;
    startTransfer(run.id, run.tgt, lastPolicy);
  }, [lastPolicy, startTransfer]);

  /// R4j:暂停/继续(transfer.pause/resume 透传;状态翻转由活动帧回报,
  /// 按钮随 job.state 自换)。
  const togglePause = useCallback(() => {
    const jid = jobIdRef.current;
    if (jid == null) return;
    if (jobStateRef.current === "paused") {
      void daemonTransferResume(jid).catch(() => {});
    } else {
      void daemonTransferPause(jid).catch(() => {});
    }
  }, []);

  // ---- 渲染 ----

  if (phase === "boot") {
    return <div style={rootStyle} />;
  }

  if (phase === "targetError") {
    return (
      <div style={rootStyle}>
        <div style={centerStyle}>
          <div style={{ ...panelTitleStyle, margin: 0, fontSize: 15 }}>
            {t("clipxfer.noTarget")}
          </div>
          <div style={mutedStyle}>{t("clipxfer.noTargetHint")}</div>
          <Btn onClick={closeWindow}>{t("clipxfer.close")}</Btn>
        </div>
      </div>
    );
  }

  const ratio = job != null ? progressRatio(job.bytes_done, job.bytes_total) : null;
  const pct = ratio != null ? Math.round(ratio * 100) : null;
  const preparing =
    job == null || job.state !== "running" || job.transferring === false;
  const paused = job?.state === "paused";

  return (
    <div style={rootStyle}>
      {/* 目标块(只读路径 + 来源/项数/总量) */}
      <div ref={headElRef} style={headStyle}>
        <div style={targetLabelStyle}>{t("clipxfer.targetLabel")}</div>
        <div style={targetPathStyle} title={target}>
          {target}
        </div>
        {claim != null && (
          <div style={metaStyle}>
            {t("clipxfer.metaLine", {
              origin: claim.origin_name,
              count: claim.files.length,
              size: fmtSize(claim.total_size, false),
            })}
          </div>
        )}
      </div>

      {/* 文件清单(缩略格懒取;EntryCard 会话缓存共享;>10 行内滚) */}
      <div ref={listElRef} style={listStyle}>
        {claim?.files.map((f, i) => (
          <div key={`${i}:${f.name}`} style={rowStyle}>
            {i < claim.thumbs_n && entryId !== "" ? (
              <MiniThumb id={entryId} index={i} name={f.name} />
            ) : (
              <MiniTint name={f.name} />
            )}
            <span style={rowNameStyle} title={f.name}>
              {f.name}
            </span>
            <span style={rowSizeStyle}>{fmtSize(f.size, false)}</span>
          </div>
        ))}
      </div>

      {/* footer 随相位换装 */}
      <div ref={footElRef} style={footStyle}>
        {(phase === "loading" || (phase === "ready" && conflicts == null)) && (
          <span style={mutedStyle}>{t("clipxfer.prepare")}</span>
        )}

        {phase === "scanError" && (
          <>
            <span style={errStyle} title={t("clipxfer.scanFailed")}>
              {t("clipxfer.scanFailed")}
            </span>
            <Btn onClick={retryScan}>{t("common.retry")}</Btn>
            <Btn onClick={closeWindow}>{t("clipxfer.close")}</Btn>
          </>
        )}

        {phase === "starting" && <span style={mutedStyle}>{t("clipxfer.prepare")}</span>}

        {phase === "downloading" && (
          <>
            <div style={progressBoxStyle}>
              <div style={barTrackStyle}>
                <div style={{ ...barFillStyle, width: `${pct ?? 0}%` }} />
              </div>
              <div style={statStyle}>
                {pct != null ? `${pct}%` : "…"}
                {" · "}
                {paused
                  ? t("transfer.state.paused")
                  : preparing
                    ? t("clipxfer.prepare")
                    : fmtSpeed(job?.speed_bps ?? 0)}
                {" · "}
                {t("transfer.filesProgress", {
                  done: job?.files_done ?? 0,
                  total: job?.files_total ?? 0,
                })}
              </div>
            </div>
            {/* R4j:暂停/继续(任务卡同款 RPC;暂停态随活动帧 state 翻转) */}
            <Btn onClick={togglePause}>
              {paused ? t("transfer.resume") : t("transfer.pause")}
            </Btn>
            <Btn onClick={closeWindow}>{t("transfer.cancelBtn")}</Btn>
          </>
        )}

        {phase === "done" && (
          // R4j 用户钦定:完成即自动收窗,无按钮面(✓ 短暂可见后自毁)。
          <span style={okStyle}>{`✓ ${t("clipxfer.done")}`}</span>
        )}

        {phase === "failed" && (
          // R4j 用户钦定:失败只留重试(X/Esc 关窗语义不变,关闭钮撤)。
          <>
            <span style={errStyle} title={errText}>
              {errText !== "" ? errText : t("clipxfer.failedLabel")}
            </span>
            <Btn onClick={retryStart}>{t("common.retry")}</Btn>
          </>
        )}

        {phase === "startError" && (
          <>
            <span style={errStyle} title={errText}>
              {errText !== "" ? errText : t("clipxfer.startFailed")}
            </span>
            <Btn onClick={closeWindow}>{t("clipxfer.close")}</Btn>
          </>
        )}
      </div>

      {/* 重名对话叠层(ready 基底之上;放行 = 按裁决起作业,取消 = 关窗) */}
      {conflicts != null && (
        <TransferConflictDialog
          conflicts={conflicts}
          onResolve={(policy) => {
            const id = entryIdRef.current;
            const tgt = targetRef.current;
            if (id === "" || tgt === "") return;
            startTransfer(id, tgt, policy);
          }}
          onCancel={closeWindow}
        />
      )}
    </div>
  );
}
