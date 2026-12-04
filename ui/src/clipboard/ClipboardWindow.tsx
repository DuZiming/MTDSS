/// 超级剪切板独立窗(V4-2):标题栏(「超级剪切板」+「导入系统剪切板」
/// + ⚙ 自动捕获开关弹层 + 关闭)+ 当前/历史两页签。Task 11 落窗壳;
/// Task 12 点亮当前页(CurrentPage 叠卡)+ 热键唤起自听(主窗已关时
/// `daemon://open-clipboard` 只达本窗,自听补位开/置前——ACL 面
/// capabilities default.json windows 已补 "clipboard");Task 13 点亮
/// 历史页(HistoryPage:过滤/搜索/按天分组/行展开/删除/续载);Task 14
/// 接实时层:onClipboardChanged 经 ClipChangedCoalescer 去抖合并(连发
/// =一轮拉取)翻 mergeTick,活动页各自拉首页增量 mergeIncoming 并入
/// (不整拉——滚动/展开/翻面视态不动)。「导入系统剪切板」=
/// importClipboard(daemon CaptureNow 读现行剪切板,条目经事件回流;
/// 反馈启发式:2s 反馈窗内见事件=「已导入」,未见=「剪切板无新内容」
/// ——同内容 hash 去重不发事件,恰好落「无新内容」面,见 onImport 注);
/// ⚙ 弹层 capture_get/set,开层读 daemon 权威值(默认不预设),翻转变
/// 乐观更新败回滚(CaptureNow 手动导入不问开关=daemon 钉死);Task 15:
/// refreshKey 有界收敛——focus/visibilitychange 回归 + 30s 空闲节拍(仅
/// 可见时翻)驱动两页签整拉,收敛远端删除/置顶(mergeIncoming 增量只进
/// 不删——daemon 不发删除事件,离线/空闲窗的收敛靠本节拍兜底,30s=上限)。
///
/// 去抖窗长:沿用 wire 侧 CLIP_CHANGED_QUIET_MS(120ms,带单测的专用
/// 合并器)——「连发收敛为一轮」意图一致且上界延迟更低(实时性优先),
/// 非任务文本的 ~500ms 档;要调窗长只动该常量。
/// 窗体由 ipc_bridge `open_clipboard_window` 运行时
/// 创建(label="clipboard" 单例置前),Esc/✕ 经 `close_clipboard_window`
/// 收口(Rust destroy,自定义命令面免 capabilities)。
///
/// 样式纪律:全部走 React 内联样式 + themes.css 令牌(零字面色)——
/// field r14 #2 教训:运行时 <style> 注入会被服务面 CSP 拒,内联样式
/// 属性走 CSSOM 不受限;themes.css 由入口 main.tsx 构建期引入(<link>
/// 同源放行)。主题:入口 main.tsx 挂载前落 data-theme(无闪烁);挂载
/// 后监听 storage 事件尽力跟随主窗切换(同源 localStorage 共享,跨窗
/// 事件为尽力面,窗重开必然正确)。
import { useEffect, useRef, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";

import {
  CLIP_CHANGED_QUIET_MS,
  ClipChangedCoalescer,
  captureGet,
  captureSet,
  closeClipboardWindow,
  clipboardPageRequested,
  importClipboard,
  onClipboardChanged,
  openClipboardWindow,
  type ClipTab,
} from "../lib/clipboardwire";
import { loadTheme, THEME_STORAGE_KEY } from "../lib/theme";
import { IcGear, IcX } from "../components/icons";
import CurrentPage from "./CurrentPage";
import HistoryPage from "./HistoryPage";

/// 导入反馈窗长(启发式,文档面):importClipboard 即返 pending,真读取
/// 异步落 store 才发事件——发钮后 2s 内见到 clipboard_changed 即认「已
/// 导入」;未见(无可捕获内容/同内容 hash 去重不发事件)认「无新内容」。
const IMPORT_FEEDBACK_MS = 2000;
/// 反馈小字短驻时长(反馈兑出后 2.5s 自清,单槽后到换前)。
const HINT_TTL_MS = 2500;
/// 空闲收敛节拍(Task 15):30s 恒定档翻一次 refreshKey(不重置计时,
/// 稳态节拍即可);focus/可见性回归即时翻——两路都只在本窗可见时生效。
const REFRESH_IDLE_MS = 30000;

/// 标题栏:chrome 面 + 发丝底缘,左题右钮(单行 40px,420px 窗宽不折行)。
const titleBarStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 6,
  height: 40,
  flexShrink: 0,
  padding: "0 8px 0 12px",
  background: "var(--chrome)",
  borderBottom: "1px solid var(--hair)",
};

const titleStyle: CSSProperties = {
  fontSize: 13,
  fontWeight: 600,
  color: "var(--text)",
  flex: "1 1 auto",
  minWidth: 0,
  overflow: "hidden",
  textOverflow: "ellipsis",
  whiteSpace: "nowrap",
};

/// 标题栏圆钮(⚙/关闭):28px 方位,悬停 --hover 面随主题。
const titleBtnStyle: CSSProperties = {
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

/// ⚙ 激活态(弹层开着):sel 面 + accent 色,随主题。
const titleBtnActiveStyle: CSSProperties = {
  ...titleBtnStyle,
  background: "var(--sel)",
  color: "var(--accent)",
};

/// 「导入系统剪切板」文字钮(标题栏右侧 ⚙ 左,常驻——spec §5:OFF 手动
/// 入条的落点,ON 时也可用):发丝边胶囊,surface 面。
const importBtnStyle: CSSProperties = {
  flexShrink: 0,
  border: "1px solid var(--hair)",
  borderRadius: "var(--rctl)",
  padding: "4px 10px",
  fontSize: 12,
  background: "var(--surface)",
  color: "var(--text)",
  cursor: "pointer",
  whiteSpace: "nowrap",
};

/// 导入反馈小字(标题栏内短驻):ok=绿 / muted=灰 / err=红,色随主题。
const titleHintBaseStyle: CSSProperties = {
  flexShrink: 0,
  fontSize: 11.5,
  whiteSpace: "nowrap",
};

/// 页签行:当前/历史两签(互斥渲染——换签卸旧挂新,页面重挂自整拉)。
const tabBarStyle: CSSProperties = {
  display: "flex",
  gap: 4,
  flexShrink: 0,
  padding: "8px 12px",
  borderBottom: "1px solid var(--hair)",
  background: "var(--surface)",
};

const tabBtnStyle: CSSProperties = {
  border: "none",
  borderRadius: 6,
  padding: "5px 14px",
  fontSize: 12.5,
  background: "transparent",
  color: "var(--muted)",
  cursor: "pointer",
};

const tabActiveStyle: CSSProperties = {
  ...tabBtnStyle,
  background: "var(--sel)",
  color: "var(--accent)",
  fontWeight: 600,
};

/// 内容面(flex 1 撑满):当前页 = CurrentPage 叠卡(Task 12,自管装载/
/// 翻面/确认);历史页 = HistoryPage(Task 13,自管过滤/搜索/续载)。
const contentStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  display: "flex",
  flexDirection: "column",
  overflow: "hidden",
  background: "var(--surface)",
};

/// ⚙ 弹层(捕获开关):标题栏正下右挂小卡(menu 面:发丝边+菜单影)。
const popoverStyle: CSSProperties = {
  position: "absolute",
  top: 44,
  right: 8,
  zIndex: 300,
  width: 236,
  display: "flex",
  flexDirection: "column",
  gap: 8,
  padding: "10px 12px",
  background: "var(--surface)",
  border: "1px solid var(--hair)",
  borderRadius: "var(--rctl)",
  boxShadow: "var(--shadow-menu)",
};

const popRowStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  justifyContent: "space-between",
  gap: 8,
};

const popLabelStyle: CSSProperties = {
  fontSize: 12.5,
  color: "var(--text)",
};

/// 开关(内联复刻主窗 .settings-switch 胶囊滑钮——本窗不引 App.css,壳
/// 纪律=内联样式+themes.css 令牌;几何一致 34×20/钮 14,accent 点亮)。
const switchBaseStyle: CSSProperties = {
  flexShrink: 0,
  position: "relative",
  width: 34,
  height: 20,
  borderRadius: 10,
  border: "1px solid var(--hair)",
  background: "var(--surface)",
  cursor: "pointer",
  padding: 0,
};

const switchOnStyle: CSSProperties = {
  ...switchBaseStyle,
  background: "color-mix(in srgb, var(--accent) 22%, var(--surface))",
  borderColor: "var(--accent)",
};

const knobBaseStyle: CSSProperties = {
  position: "absolute",
  top: 2,
  left: 2,
  width: 14,
  height: 14,
  borderRadius: "50%",
  background: "var(--muted)",
  transition: "left 0.15s ease, background 0.15s ease",
};

const knobOnStyle: CSSProperties = {
  ...knobBaseStyle,
  left: 16,
  background: "var(--accent)",
};

const popCaptionStyle: CSSProperties = {
  fontSize: 11,
  lineHeight: 1.6,
  color: "var(--muted)",
};

const popErrStyle: CSSProperties = {
  ...popCaptionStyle,
  color: "var(--err)",
};

export default function ClipboardWindow() {
  const { t } = useTranslation();
  const [tab, setTab] = useState<ClipTab>("current");
  /// 实时刷新节拍(Task 14):clipboard_changed 去抖合并后 +1,活动页
  /// 各自拉首页增量并入(mergeIncoming),不整拉。
  const [mergeTick, setMergeTick] = useState(0);
  /// 有界收敛节拍(Task 15):focus/可见性回归 + 30s 空闲档 +1,活动页
  /// 整拉(refreshKey 全量重拉路径)——远端删除无事件,增量层收不掉,
  /// 本节拍保证开窗闲置也能收敛到远端真值(上界 30s;即时性归 mergeTick)。
  const [refreshKey, setRefreshKey] = useState(0);
  /// 导入反馈小字(单槽;kind 定色)。
  const [importHint, setImportHint] = useState<{
    kind: "ok" | "muted" | "err";
    text: string;
  } | null>(null);
  /// ⚙ 弹层与捕获开关:开层读 daemon 权威值(null=读取中,不预设默认),
  /// 翻转乐观更新败回滚;busy 在途禁点防连点竞写。
  const [gearOpen, setGearOpen] = useState(false);
  const [capEnabled, setCapEnabled] = useState<boolean | null>(null);
  const [capBusy, setCapBusy] = useState(false);
  const [capErr, setCapErr] = useState<string | null>(null);

  const gearBtnRef = useRef<HTMLButtonElement | null>(null);
  const popRef = useRef<HTMLDivElement | null>(null);
  /// 导入反馈窗(发钮后 2s 内见事件=已导入;句柄供事件先到时取消)。
  const importWaitRef = useRef(false);
  const importTimerRef = useRef<number | null>(null);

  const clearImportTimer = (): void => {
    if (importTimerRef.current != null) {
      window.clearTimeout(importTimerRef.current);
      importTimerRef.current = null;
    }
  };
  /// 卸载收口:挂起的导入反馈窗取消(不再兑「无新内容」)。
  useEffect(() => () => clearImportTimer(), []);

  /// Esc = 收口两段式:弹层开着先收弹层,再按才关窗(收口面经
  /// close_clipboard_window → Rust destroy;失败静默——窗亡即达,无重试面)。
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") {
        if (gearOpen) {
          setGearOpen(false);
          return;
        }
        void closeClipboardWindow().catch(() => {});
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [gearOpen]);

  /// 实时刷新(Task 14):daemon://clipboard_changed 连发(批量记条/对端
  /// push/捕获)经 ClipChangedCoalescer 尾沿去抖收敛为一轮(窗内新事件
  /// 重置计时),满窗翻 mergeTick——只活动页在挂(两页签互斥渲染,换签
  /// 重挂自整拉),各自拉首页增量并入。同一回调顺带兑导入反馈窗(「已
  /// 导入」启发式的见事件半边)。
  useEffect(() => {
    const coalescer = new ClipChangedCoalescer(() => {
      if (importWaitRef.current) {
        importWaitRef.current = false;
        clearImportTimer();
        setImportHint({ kind: "ok", text: t("clipboardwin.importOk") });
      }
      setMergeTick((n) => n + 1);
    }, CLIP_CHANGED_QUIET_MS);
    const un = onClipboardChanged((ids) => coalescer.push(ids));
    return () => {
      coalescer.dispose();
      void un.then((u) => u());
    };
  }, [t]);

  /// 有界收敛驱动(Task 15 carried fix):三路翻 refreshKey——①window
  /// focus(含后台→前台);②visibilitychange 回到 visible(hidden→visible
  /// 计一次;开窗首挂载两页自整拉,首拍无义但整拉幂等,无害);③30s 恒定
  /// 档(不重置计时,稳态节拍;tick 内查 visibilityState,不可见不翻——
  /// WebView2 隐藏窗省掉无谓拉取,回前台由①②即时补)。收口:卸载全清。
  useEffect(() => {
    const bump = (): void => setRefreshKey((k) => k + 1);
    const onFocus = (): void => bump();
    const onVisibility = (): void => {
      if (document.visibilityState === "visible") bump();
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") bump();
    }, REFRESH_IDLE_MS);
    return () => {
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
      window.clearInterval(timer);
    };
  }, []);

  /// 热键唤起自听(V4-2 Task 12 carried fix):daemon Alt+Shift+V 拉起
  /// ui.exe --clipboard-page → 单实例回调转发 `daemon://open-clipboard`。
  /// 主窗在场时主窗监听器开窗(既有);**主窗已关**(托盘模式)时转发
  /// 只达本窗——自听补位,同样走 openClipboardWindow(窗在场=单例置前,
  /// 缺席不可能——本监听器就活在该窗里)。ACL 面:capabilities
  /// default.json windows 数组已补 "clipboard",event.listen 方可达。
  useEffect(() => {
    const un = clipboardPageRequested(() => void openClipboardWindow().catch(() => {}));
    return () => {
      void un.then((u) => u());
    };
  }, []);

  /// 主题跟随(尽力面):主窗切换主题落 localStorage,同源 storage 事件
  /// 到达即重落 data-theme;事件不达(WebView2 跨窗实现差异)不碍正确性
  /// ——窗重开时入口 main.tsx 必取最新持久化主题。
  useEffect(() => {
    const onStorage = (e: StorageEvent): void => {
      if (e.key === THEME_STORAGE_KEY || e.key === null) {
        document.documentElement.dataset.theme = loadTheme();
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  /// 反馈小字自清(短驻,单槽后到换前)。
  useEffect(() => {
    if (importHint == null) return;
    const h = window.setTimeout(() => setImportHint(null), HINT_TTL_MS);
    return () => window.clearTimeout(h);
  }, [importHint]);

  /// 「导入系统剪切板」(常驻;CaptureNow 不问捕获开关=daemon 钉死「手
  /// 动导入无视开关」,无双重捕获面):发 clipboard.import 即返 pending,
  /// daemon 泵线程读现行剪切板→入 store→变更才广播(同内容 hash 去重
  /// 不发),条目经事件→合并器→mergeTick 回流上屏。反馈启发式(文档
  /// 面,见 IMPORT_FEEDBACK_MS 注):2s 反馈窗内见事件=「已导入」;窗满
  /// 未见=「剪切板无新内容」;RPC 失败=直落「导入失败」。窗内禁点防重
  /// 入(重复导入同内容恒无新条,禁点免误导性「无新内容」回执)。
  const onImport = (): void => {
    if (importWaitRef.current) return;
    setImportHint(null);
    importWaitRef.current = true;
    importTimerRef.current = window.setTimeout(() => {
      importWaitRef.current = false;
      importTimerRef.current = null;
      setImportHint({ kind: "muted", text: t("clipboardwin.importNone") });
    }, IMPORT_FEEDBACK_MS);
    void importClipboard().catch(() => {
      if (!importWaitRef.current) return; // 事件已先兑「已导入」,失败回执作废
      importWaitRef.current = false;
      clearImportTimer();
      setImportHint({ kind: "err", text: t("clipboardwin.importFailed") });
    });
  };

  /// ⚙ 开层:读 daemon settings 权威值(captureGet;默认关由 daemon 定,
  /// UI 不预设),读取中开关灰显。
  const openGear = (): void => {
    setGearOpen(true);
    setCapErr(null);
    setCapEnabled(null);
    void captureGet()
      .then((r) => setCapEnabled(r.enabled))
      .catch(() => setCapErr(t("clipboardwin.captureLoadFailed")));
  };

  /// 翻转自动捕获(乐观+回滚):先落期望值再 captureSet;失败回滚并落
  /// 错误行(弹层内小字,不关层)。在途禁点防连点竞写。
  const onToggleCapture = (): void => {
    if (capBusy || capEnabled == null) return;
    const next = !capEnabled;
    setCapEnabled(next);
    setCapErr(null);
    setCapBusy(true);
    void captureSet(next)
      .catch(() => {
        setCapEnabled(!next);
        setCapErr(t("clipboardwin.captureSetFailed"));
      })
      .finally(() => setCapBusy(false));
  };

  /// 弹层外点收层(mousedown):⚙ 钮自身豁免——再点 ⚙ 走 onClick 翻转,
  /// 不被「外点先收后开」吞掉;Esc 收层在键盘 effect(弹层先行不关窗)。
  useEffect(() => {
    if (!gearOpen) return;
    const onDown = (e: MouseEvent): void => {
      const target = e.target as Node | null;
      if (target == null) return;
      if (popRef.current?.contains(target)) return;
      if (gearBtnRef.current?.contains(target)) return;
      setGearOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [gearOpen]);

  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        height: "100%",
        position: "relative", // ⚙ 弹层 absolute 挂点
      }}
    >
      <div style={titleBarStyle}>
        <span style={titleStyle}>{t("clipboardwin.title")}</span>
        {importHint != null && (
          <span
            role="status"
            style={{
              ...titleHintBaseStyle,
              color:
                importHint.kind === "ok"
                  ? "var(--ok)"
                  : importHint.kind === "err"
                    ? "var(--err)"
                    : "var(--muted)",
            }}
          >
            {importHint.text}
          </span>
        )}
        <button type="button" style={importBtnStyle} onClick={onImport}>
          {t("clipboardwin.importBtn")}
        </button>
        <button
          type="button"
          ref={gearBtnRef}
          style={gearOpen ? titleBtnActiveStyle : titleBtnStyle}
          title={t("clipboardwin.settingsHint")}
          aria-label={t("clipboardwin.settingsHint")}
          aria-expanded={gearOpen}
          onClick={() => (gearOpen ? setGearOpen(false) : openGear())}
        >
          <IcGear size={15} />
        </button>
        <button
          type="button"
          style={titleBtnStyle}
          title={t("clipboardwin.close")}
          aria-label={t("clipboardwin.close")}
          onClick={() => void closeClipboardWindow().catch(() => {})}
        >
          <IcX size={15} />
        </button>
      </div>
      {/* ⚙ 弹层(捕获开关):开层才挂;外点/Esc/再点 ⚙ 收 */}
      {gearOpen && (
        <div style={popoverStyle} ref={popRef}>
          <div style={popRowStyle}>
            <span style={popLabelStyle}>{t("clipboardwin.captureLabel")}</span>
            <button
              type="button"
              role="switch"
              aria-checked={capEnabled === true}
              aria-label={t("clipboardwin.captureLabel")}
              disabled={capEnabled == null || capBusy}
              style={
                capEnabled == null || capBusy
                  ? {
                      ...(capEnabled ? switchOnStyle : switchBaseStyle),
                      opacity: 0.55,
                      cursor: "default",
                    }
                  : capEnabled
                    ? switchOnStyle
                    : switchBaseStyle
              }
              onClick={onToggleCapture}
            >
              <span aria-hidden="true" style={capEnabled ? knobOnStyle : knobBaseStyle} />
            </button>
          </div>
          <div style={popCaptionStyle}>{t("clipboardwin.captureCaption")}</div>
          {capErr != null && (
            <div style={popErrStyle} role="alert">
              {capErr}
            </div>
          )}
        </div>
      )}
      <div style={tabBarStyle} role="tablist">
        <button
          type="button"
          role="tab"
          aria-selected={tab === "current"}
          style={tab === "current" ? tabActiveStyle : tabBtnStyle}
          onClick={() => setTab("current")}
        >
          {t("clipboardwin.tabCurrent")}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={tab === "history"}
          style={tab === "history" ? tabActiveStyle : tabBtnStyle}
          onClick={() => setTab("history")}
        >
          {t("clipboardwin.tabHistory")}
        </button>
      </div>
      {/* 当前页=叠卡(Task 12);历史页=过滤/搜索/分组列表(Task 13);
          mergeTick=Task 14 实时节拍(两页签互斥渲染,只活动页在挂收拍);
          refreshKey=Task 15 有界收敛(整拉;远端删除/置顶 30s 内收敛) */}
      <div style={contentStyle} role="tabpanel">
        {tab === "current" ? (
          <CurrentPage refreshKey={refreshKey} mergeTick={mergeTick} />
        ) : (
          <HistoryPage refreshKey={refreshKey} mergeTick={mergeTick} />
        )}
      </div>
    </div>
  );
}
