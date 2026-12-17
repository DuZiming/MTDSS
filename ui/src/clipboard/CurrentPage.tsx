/// 当前页(V4-2 Task 12,spec §5):叠卡(每 last_device 最新一张,最新在
/// 最上)+ 滚轮翻面(仅浏览,不动系统剪切板)+ 卡身右下双动作钮(R1 拆分,
/// R2 落面)——「复制」(copyEntry=仅写系统剪切板,零 store 变更,顺序
/// 不动)「设为最新」(makeNewest=置顶翻 last_device/last_copied_ms,不写
/// 系统剪切板;顶卡即最新,该钮在卡组首位卡上隐藏)。
///
/// 数据面:listClipboard("current")(daemon 已投影)进 **原始 entries**,
/// 卡组经 currentCards(纯函数)客户端再投影——Task 14 mergeIncoming 增量
/// 合并后同一管道复原投影,合并语义与刷新语义共用一条路。设备名/点色取
/// devices 快照(daemonDevices;失败降级:id 直显/中性点色,不挡卡组)。
/// refreshKey prop:父级翻转即整单重拉,本页自管翻面索引与动作在途态。
/// mergeTick prop(Task 14):clipboard_changed 去抖节拍,本页拉 current
/// 首页经 mergeIncoming 并入——不整拉,翻面索引/视态不动;新卡前置=最新
/// 在顶(叠卡语义天然显新),devices 快照顺带刷新(失败不覆盖既有)。
/// mergeTick 以挂载时刻值为初值(不追旧拍——换签重挂自整拉,冷拍无义)。
///
/// 翻面:原生非 passive wheel 监听(React onWheel 根节点 passive 化,
/// preventDefault 会失效)叠增量累计(触控板动量一条流翻一档,不逐事件
/// 翻穿),只翻本地索引;卡面动作钮直发,翻面零侧效应。
/// 「复制」:在途禁用;成→toast「已复制」(零变更不重拉);败→底栏内联
/// 错误行(4s 自清)。
/// 「设为最新」:在途禁用;成→toast「剪切板已更新」+重拉(卡序已变)+
/// 回顶;败→底栏内联错误行,卡序不动。
///
/// 样式:React 内联样式 + themes.css 令牌,零字面色(壳同款;叠缝条/卡面
/// 细则见 EntryCard)。
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";

import EntryCard from "./EntryCard";
import { currentCards, mergeIncoming } from "../lib/clipboardui";
import { copyEntry, listClipboard, makeNewest, type WireEntry, type WireEntryFile } from "../lib/clipboardwire";
import { daemonDevices, previewOpen, previewPopout } from "../lib/daemon";
import { previewPopoutPayload } from "../lib/preview";
import type { FsEntry } from "../lib/browse";
import type { DeviceInfo } from "../lib/derived";
import { deviceColorMap } from "../lib/favorites";
import { fileTypeTintKey } from "../lib/filetype";

/// 叠卡几何(R4m 用户钦定 C 方案「微旋牌堆」):正方形同尺寸卡居中,
/// 顶卡完整可见,下层微旋错位露轮廓(±1.5° 随手感,深层定格在第二档
/// 几何防糊成一团),最多可视 4 层(更深的淡出防重复边)。叠位区底部
/// 留 28px 储备(第二档 y 偏移 20 + 边缘余量)。
const MAX_PEEK = 4;
const PEEK_RESERVE = 28;
/// 深度 → (旋转角, x 偏移, y 偏移):C 方案两档几何(深于 2 定格)。
const peekGeom = (d: number): { rot: number; dx: number; dy: number } => {
  if (d <= 0) return { rot: 0, dx: 0, dy: 0 };
  if (d === 1) return { rot: 1.6, dx: 6, dy: 10 };
  return { rot: -2, dx: -4, dy: 20 };
};

/// 滚轮翻面语义(单手势单档,评审 F2):
/// - 静默间隔 >QUIET_WHEEL_MS 无滚轮事件 = 新手势(重置累计与单翻闩);
/// - 同手势内累计过 WHEEL_STEP 只翻一档并闩住,动量长尾(触控板一滑
///   连发数百 px/数十事件)被闩吞掉,不再一路翻到底;
/// - 鼠标一格 notch(事件 ≈100px、间隔通常 >静默窗)仍一格一翻。
const WHEEL_STEP = 24;
const QUIET_WHEEL_MS = 160;

/// 窗内小 toast / 内联错误自清时长(确认成功回执短驻;错误行稍长)。
const TOAST_TTL_MS = 2000;
const ERR_TTL_MS = 4000;

// ---------- 样式(内联 + token) ----------

const rootStyle: CSSProperties = {
  position: "relative",
  display: "flex",
  flexDirection: "column",
  height: "100%",
  minHeight: 0,
  background: "var(--surface)",
};

const stackStyle: CSSProperties = {
  position: "relative",
  flex: "1 1 auto",
  minHeight: 0,
  margin: "12px 12px 0",
};

/// 卡槽(R4m C 方案):居中正方形(边长 side 由 ResizeObserver 量叠位
/// 区取 min(宽, 高-储备),JS 定边避开 aspect-ratio 在 abs 盒上的拉伸
/// 歧义);transform 留给逐深度微旋几何。R4n:transition 提到 200ms
/// ease-out(翻面/循环滚动手感)。
const cardSlotStyle: CSSProperties = {
  position: "absolute",
  top: 0,
  transition: "transform 200ms ease-out, opacity 200ms ease-out",
};


/// 下层 ghost 卡面(R4n):纯表面(白卡 + 发丝边),无内容零取数。
const ghostFaceStyle: CSSProperties = {
  width: "100%",
  height: "100%",
  borderRadius: 10,
  background: "var(--surface)",
  border: "1px solid var(--hair)",
};

const barStyle: CSSProperties = {
  flexShrink: 0,
  display: "flex",
  alignItems: "center",
  gap: 8,
  height: 44,
  padding: "0 12px",
  borderTop: "1px solid var(--hair)",
  background: "var(--chrome)",
};

const hintStyle: CSSProperties = {
  fontSize: 11.5,
  color: "var(--muted)",
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
  minWidth: 0,
};

const errStyle: CSSProperties = {
  ...hintStyle,
  color: "var(--err)",
};

const centerStyle: CSSProperties = {
  position: "absolute",
  inset: 0,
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
  lineHeight: 1.9,
  textAlign: "center",
  maxWidth: 300,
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
  bottom: 54,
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

// ---------- 主件 ----------

export default function CurrentPage({
  refreshKey = 0,
  mergeTick = 0,
  manualMode = false,
}: {
  refreshKey?: number;
  mergeTick?: number;
  /// V4-3 T9:Manual 降级形态(自动捕获缺席)——空态提示文案随之切换
  /// (默认文案指路 Ctrl+C 自动进入,Manual 下是误导;改指导入钮)。
  manualMode?: boolean;
}) {
  const { t } = useTranslation();
  /// 原始 entries(daemon current 投影;null=首拉中)→ 卡组客户端再投影
  /// (currentCards 幂等,Task 14 merge 后同管道复原投影)。
  const [entries, setEntries] = useState<WireEntry[] | null>(null);
  const [loadFailed, setLoadFailed] = useState(false);
  const [devices, setDevices] = useState<DeviceInfo[] | null>(null);
  /// 相对时间基准(装载/刷新时刻;不逐帧 Date.now,免时间戳抖动)。
  const [now, setNow] = useState(() => Date.now());
  const [flip, setFlip] = useState(0);
  const [actBusy, setActBusy] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [errLine, setErrLine] = useState<string | null>(null);

  /// 首拉判位 ref:失败时无旧数据才落错误面;有旧数据静默保旧。
  const loadedRef = useRef(false);
  /// 实时合并判位(初值=挂载时刻节拍:不追旧拍,换签重挂自整拉)。
  const lastMergeRef = useRef(mergeTick);
  /// wheel 处理器读卡组长度用(ref 免重绑监听器)。
  const countRef = useRef(0);
  const stackRef = useRef<HTMLDivElement | null>(null);
  /// 滚轮手势态(累计增量/单翻闩/末事件时刻,performance.now 单调)。
  const accRef = useRef(0);
  const latchRef = useRef(false);
  const lastWheelRef = useRef(0);
  /// 正方形卡边长(R4m C 方案):量叠位区 min(宽, 高-储备),下限 220。
  const [side, setSide] = useState(340);

  const cards = useMemo(() => (entries != null ? currentCards(entries) : null), [entries]);
  /// 翻面索引渲染期钳制(卡组缩水/重拉后不悬空)。
  const idx = cards != null && cards.length > 0 ? Math.min(flip, cards.length - 1) : 0;
  /// 叠卡上屏布尔(wheel 监听绑定的 effect 键):装载/错误/**空态**分支
  /// stack 都不在场(ref 空)——空→复填后 effect 须重跑重绑(评审 F3,
  /// 仅判 cards != null 会漏空态回填)。
  const stackMounted = cards != null && cards.length > 0;

  /// 设备名/点色投影(devices 快照失败 → null,卡面回退 id/中性点)。
  const nameById = useMemo(() => {
    const m = new Map<string, string>();
    for (const d of devices ?? []) m.set(d.device_id, d.name ?? d.device_id);
    return m;
  }, [devices]);
  const colorById = useMemo(
    () => (devices != null ? deviceColorMap(devices) : new Map<string, string>()),
    [devices],
  );
  const badgeOf = useCallback(
    (id: string): { name: string; color: string } => ({
      name: nameById.get(id) ?? id,
      color: colorById.get(id) ?? "var(--muted)",
    }),
    [nameById, colorById],
  );

  /// 整单重拉:entries + devices 并行(devices 失败不拖累卡组);成功清
  /// 错误面。首拉失败落错误面(带重试钮),复拉失败保旧数据。
  const reload = useCallback(async () => {
    try {
      const [page, devs] = await Promise.all([
        listClipboard("current"),
        daemonDevices().catch(() => null),
      ]);
      setDevices(devs?.devices ?? null);
      setEntries(page.entries);
      setNow(Date.now());
      setLoadFailed(false);
      loadedRef.current = true;
    } catch {
      if (!loadedRef.current) setLoadFailed(true);
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload, refreshKey]);

  /// 实时合并(Task 14,Review Focus 5):父级收 clipboard_changed 去抖
  /// 翻 mergeTick,本页拉 current 首页 mergeIncoming 并入——**不整拉**,
  /// entries 原位更新,卡组经 currentCards 同一管道复原投影(useMemo 随
  /// entries 重算);翻面索引不动(新卡前置=最新在顶,叠卡语义天然显新;
  /// 深翻位随前置右移一格,可接受的稳定序代价,不主动追平)。合并拉取
  /// 失败静默保旧(与 reload 失败同口径);devices 快照顺带刷新(失败不
  /// 覆盖既有命名)。无互斥闸:与「设为最新」后的 reload 并发时,谁后到谁覆盖,
  /// 两者都取自服务端新态,收敛一致。
  useEffect(() => {
    if (mergeTick === lastMergeRef.current) return;
    lastMergeRef.current = mergeTick;
    void listClipboard("current")
      .then((page) => {
        setEntries((prev) => (prev == null ? page.entries : mergeIncoming(prev, page.entries)));
        setNow(Date.now());
        return daemonDevices().catch(() => null);
      })
      .then((devs) => {
        if (devs != null) setDevices(devs.devices);
      })
      .catch(() => {
        // 增量拉取失败静默:已有卡面保旧,下一事件/整拉自愈
      });
  }, [mergeTick]);

  /// 卡组长度镜像(effect 同步,不在渲染期写 ref);wheel 处理器事件期读。
  useEffect(() => {
    countRef.current = cards?.length ?? 0;
  }, [cards]);

  /// 正方形边长(R4m C 方案):ResizeObserver 量叠位区(空态回填/装载
  /// 上屏后 ref 在场,同 wheel 监听的 stackMounted 键)。
  useEffect(() => {
    if (!stackMounted) return;
    const el = stackRef.current;
    if (el == null) return;
    const ro = new ResizeObserver(() => {
      const r = el.getBoundingClientRect();
      const v = Math.floor(Math.min(r.width, r.height - PEEK_RESERVE));
      if (v >= 220) setSide(v);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [stackMounted]);

  /// 滚轮翻面(原生非 passive;React 根面 wheel 监听 passive 化,
  /// preventDefault 会失效——翻面绝不滚动壳页)。单手势单档(见
  /// QUIET_WHEEL_MS 注):静默间隔开新手势,同手势累计过阈只翻一档并闩,
  /// 动量长尾不连翻;首尾钳制;≤1 张卡不响应。仅动本地索引,零剪贴板
  /// 侧效应。依赖 stackMounted:装载/错误/空态分支 stack 不上屏,空→
  /// 复填(及装载→上屏)后 effect 重跑重绑(评审 F3)。
  useEffect(() => {
    if (!stackMounted) return;
    const el = stackRef.current;
    if (el == null) return;
    const onWheel = (e: WheelEvent): void => {
      const n = countRef.current;
      if (n <= 1) return;
      const d = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      if (d === 0) return;
      e.preventDefault();
      const now = performance.now();
      if (now - lastWheelRef.current > QUIET_WHEEL_MS) {
        accRef.current = 0; // 静默间隔 = 新手势:重置累计与单翻闩
        latchRef.current = false;
      }
      lastWheelRef.current = now;
      accRef.current += d;
      if (latchRef.current || Math.abs(accRef.current) < WHEEL_STEP) return;
      latchRef.current = true; // 本手势已翻:吞后续动量
      accRef.current = 0;
      // R4n 用户钦定:循环滚动(上滚下翻都 wrap,首尾相接)。
      setFlip((i) => (i + (d > 0 ? 1 : -1) + n) % n);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [stackMounted]);

  /// toast / 内联错误自清(短驻回执,不堆叠——单槽后到换前)。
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

  /// R4u 用户钦定:图/视频缩略格点击展开预览(preview_popout 独立窗,
  /// 主窗 ⧉ 同款;preview_open 对 self 设备 id 走本机臂,origin_device
  /// 直传即可;失败静默——预览是增值面不反噬卡面)。
  const previewFileFor = useCallback((device: string, f: WireEntryFile): void => {
    const fp = f.path;
    if (fp == null || f.is_dir) return;
    const tint = fileTypeTintKey(f.name, false);
    if (tint !== "img" && tint !== "vid") return;
    void (async () => {
      try {
        const entry: FsEntry = {
          name: f.name,
          path: fp,
          size: f.size,
          mtime_ms: 0,
          is_dir: false,
        };
        const info = await previewOpen(device, fp, 0, f.size);
        await previewPopout(previewPopoutPayload(entry, info));
      } catch {
        // 静默:预览开不起(源离线等)不弹错
      }
    })();
  }, []);

  /// 「复制」(R1 拆分):仅写系统剪切板,零 store 变更零事件——成功只
  /// 出 toast 不重拉(顺序不动);失败落底栏内联错误行。在途禁用防重入。
  /// id 由卡面动作钮直递(= 当前面卡;叠卡后卡 pointerEvents none 不可达)。
  const onCopyEntry = (id: string): void => {
    if (actBusy) return;
    setActBusy(true);
    void copyEntry(id)
      .then(() => setToast(t("clipact.copied")))
      .catch(() => setErrLine(t("clipact.copyFailed")))
      .finally(() => setActBusy(false));
  };

  /// 「设为最新」(R1 拆分):置顶翻 last_device/last_copied_ms——成功
  /// toast + 重拉(卡序已变)+回顶;败→底栏内联错误行,卡序不动。
  const onMakeNewest = (id: string): void => {
    if (actBusy) return;
    setActBusy(true);
    void makeNewest(id)
      .then(() => {
        setToast(t("clipact.madeNewest"));
        return reload();
      })
      .then(() => setFlip(0))
      .catch(() => setErrLine(t("clipact.newestFailed")))
      .finally(() => setActBusy(false));
  };

  // ---- 分态渲染:首拉错误 / 首拉中 / 空态 / 叠卡 ----
  if (loadFailed) {
    return (
      <div style={rootStyle}>
        <div style={centerStyle}>
          <div style={mutedTextStyle}>{t("clipcur.loadFailed")}</div>
          <button type="button" style={retryBtnStyle} onClick={() => void reload()}>
            {t("common.retry")}
          </button>
        </div>
      </div>
    );
  }
  if (cards == null) {
    return (
      <div style={rootStyle}>
        <div style={centerStyle}>
          <div style={mutedTextStyle}>{t("clipcur.loading")}</div>
        </div>
      </div>
    );
  }
  if (cards.length === 0) {
    return (
      <div style={rootStyle}>
        <div style={centerStyle}>
          <div style={emptyStyle}>
            {manualMode ? t("clipcur.emptyManual") : t("clipcur.empty")}
          </div>
        </div>
      </div>
    );
  }

  return (
    <div style={rootStyle}>
      <div style={stackStyle} ref={stackRef}>
        {cards.map((e, j) => {
          if (j < idx) return null; // 已翻过的新卡:全遮无交互,不进 DOM(评审 M②)
          const isTop = j === idx;
          const depth = Math.min(Math.max(j - idx, 0), MAX_PEEK);
          const g = peekGeom(Math.min(depth, 2));
          // R4r 用户钦定:卡面归属恒显 origin_device(内容真正来源)——
          // last_device 是叠堆分组/置顶的排序机制面(设为最新会翻成本
          // 机),不得进显示(此前置顶后归属设备跟着翻=「内容变了」观感)。
          const badge = badgeOf(e.origin_device);
          return (
            <div
              key={e.id}
              style={{
                ...cardSlotStyle,
                width: side,
                height: side,
                left: "50%",
                marginLeft: -side / 2,
                transform: `rotate(${g.rot}deg) translate(${g.dx}px, ${g.dy}px)`,
                zIndex: isTop ? cards.length + 1 : cards.length - j,
                pointerEvents: "auto",
                opacity: depth > MAX_PEEK ? 0 : 1,
                boxShadow: isTop
                  ? "0 2px 6px rgba(31,31,38,0.10), 0 10px 28px rgba(31,31,38,0.12)"
                  : "0 1px 3px rgba(31,31,38,0.08)",
                borderRadius: 10,
                cursor: isTop ? "default" : "pointer",
              }}
              onClick={isTop ? undefined : () => setFlip(j)}
            >
              {isTop ? (
                // R6c#3:顶卡内容翻入动画(entry id 键控——翻面换卡时重挂
                // 触发 keyframes;themes.css .clip-flip-in)
                <div key={`flip:${e.id}`} className="clip-flip-in" style={{ width: "100%", height: "100%" }}>
                <EntryCard
                  entry={e}
                  now={now}
                  deviceName={badge.name}
                  dotColor={badge.color}
                  canMakeNewest={j > 0}
                  actionBusy={actBusy}
                  onCopy={onCopyEntry}
                  onMakeNewest={onMakeNewest}
                  isNewest={j === 0}
                  onPreviewFile={(f) => previewFileFor(e.origin_device, f)}
                />
                </div>
              ) : (
                // R4n 用户钦定(mockup 同形):下层=纯卡面轮廓(无内容无
                // 按钮,不取缩略图零成本),点击轮廓翻到该卡。
                <div style={ghostFaceStyle} />
              )}
            </div>
          );
        })}
      </div>
      {/* R4n 用户钦定:底栏提示行撤(无用且丑);仅错误行在场时渲染。 */}
      {errLine != null && (
        <div style={barStyle}>
          <span style={errStyle} role="alert">{errLine}</span>
        </div>
      )}
      {toast != null && (
        <div role="status" style={toastStyle}>
          {toast}
        </div>
      )}
    </div>
  );
}
