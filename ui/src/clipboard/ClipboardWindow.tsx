/// 超级剪切板独立窗(V4-2):标题栏(「超级剪切板」+ 关闭)+ 当前/历史
/// 两页签。Task 11 落窗壳;Task 12 点亮当前页(CurrentPage 叠卡)+ 热键
/// 唤起自听(主窗已关时 `daemon://open-clipboard` 只达本窗,自听补位开/
/// 置前——ACL 面 capabilities default.json windows 已补 "clipboard");
/// Task 13 点亮历史页(HistoryPage:过滤/搜索/按天分组/行展开/删除/续载);
/// Task 14 接实时层:onClipboardChanged 经 ClipChangedCoalescer 去抖合并
/// (连发=一轮拉取)翻 mergeTick,活动页各自拉首页增量 mergeIncoming 并入
/// (不整拉——滚动/展开/翻面视态不动);Task 15:refreshKey 有界收敛——
/// focus/visibilitychange 回归 + 30s 空闲节拍(仅可见时翻)驱动两页签整拉,
/// 收敛远端删除/置顶(mergeIncoming 增量只进不删——daemon 不发删除事件,
/// 离线/空闲窗的收敛靠本节拍兜底,30s=上限)。
///
/// **R1/R2 双开关模型收口(2026-12-05 用户重裁定)**:旧标题栏「⚙ 自动捕获
/// 弹层」与「导入系统剪切板」钮整面摘除——双开关迁主窗 设置 ▸ 超级剪切板
/// 组(自动捕获复制默认 ON / 自动同步到系统剪切板默认 OFF,与托盘子菜单
/// 同一 settings 权威,clipboardwire capture_get/set + sync_get/set);手动
/// 导入臂随 clipboard.import 退役(捕获默认 ON 后无 OFF 落点,空态文案指
/// 路 Ctrl+C)。标题栏只剩窗口 chrome + 关闭;动作面归两页签卡身(复制/
/// 设为最新,见 EntryCard/CurrentPage/HistoryPage)。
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
import { useEffect, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";

import {
  CLIP_CHANGED_QUIET_MS,
  ClipChangedCoalescer,
  closeClipboardWindow,
  clipboardPageRequested,
  onClipboardChanged,
  openClipboardWindow,
  type ClipTab,
} from "../lib/clipboardwire";
import { loadTheme, THEME_STORAGE_KEY } from "../lib/theme";
import { IcX } from "../components/icons";
import CurrentPage from "./CurrentPage";
import HistoryPage from "./HistoryPage";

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

/// 标题栏圆钮(关闭):28px 方位,悬停 --hover 面随主题。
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
/// 翻面/复制/设为最新);历史页 = HistoryPage(Task 13,自管过滤/搜索/
/// 续载)。
const contentStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  display: "flex",
  flexDirection: "column",
  overflow: "hidden",
  background: "var(--surface)",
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

  /// Esc = 关窗(收口面经 close_clipboard_window → Rust destroy;失败
  /// 静默——窗亡即达,无重试面)。R2 起 ⚙ 弹层摘除,两段式收口退化为
  /// 单段直关。
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") {
        void closeClipboardWindow().catch(() => {});
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  /// 实时刷新(Task 14):daemon://clipboard_changed 连发(批量记条/对端
  /// push/捕获)经 ClipChangedCoalescer 尾沿去抖收敛为一轮(窗内新事件
  /// 重置计时),满窗翻 mergeTick——只活动页在挂(两页签互斥渲染,换签
  /// 重挂自整拉),各自拉首页增量并入。
  useEffect(() => {
    const coalescer = new ClipChangedCoalescer(() => {
      setMergeTick((n) => n + 1);
    }, CLIP_CHANGED_QUIET_MS);
    const un = onClipboardChanged((ids) => coalescer.push(ids));
    return () => {
      coalescer.dispose();
      void un.then((u) => u());
    };
  }, []);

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

  return (
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        height: "100%",
      }}
    >
      <div style={titleBarStyle}>
        <span style={titleStyle}>{t("clipboardwin.title")}</span>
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
