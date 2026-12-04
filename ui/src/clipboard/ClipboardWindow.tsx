/// 超级剪切板独立窗壳(V4-2 Task 11):标题栏(「超级剪切板」+ ⚙ 占位 +
/// 关闭)+ 当前/历史两页签的空壳页。本任务只落窗壳,列表/卡片内容随
/// 下一任务点亮;窗体由 ipc_bridge `open_clipboard_window` 运行时创建
/// (label="clipboard" 单例置前),Esc/✕ 经 `close_clipboard_window`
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

import { closeClipboardWindow, type ClipTab } from "../lib/clipboardwire";
import { loadTheme, THEME_STORAGE_KEY } from "../lib/theme";
import { IcGear, IcX } from "../components/icons";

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

/// 标题栏圆钮(齿轮占位/关闭):28px 方位,悬停 --hover 面随主题。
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

/// 页签行:当前/历史两签(本任务纯视觉,无内容面)。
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

/// 内容占位面(flex 1 撑满;居中灰字,列表随下一任务点亮)。
const contentStyle: CSSProperties = {
  flex: "1 1 auto",
  minHeight: 0,
  overflowY: "auto",
  display: "flex",
  alignItems: "center",
  justifyContent: "center",
  padding: 12,
  background: "var(--surface)",
};

const placeholderStyle: CSSProperties = {
  color: "var(--muted)",
  fontSize: 12.5,
  textAlign: "center",
  lineHeight: 1.7,
};

export default function ClipboardWindow() {
  const { t } = useTranslation();
  const [tab, setTab] = useState<ClipTab>("current");

  /// Esc = 关窗(收口面经 close_clipboard_window → Rust destroy;失败
  /// 静默——窗亡即达,无重试面)。
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === "Escape") {
        void closeClipboardWindow().catch(() => {});
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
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
    <div style={{ display: "flex", flexDirection: "column", height: "100%" }}>
      <div style={titleBarStyle}>
        <span style={titleStyle}>{t("clipboardwin.title")}</span>
        {/* ⚙ 占位(捕获开关等设置面随后续任务点亮):禁用态灰显占位,
            位置与语义先占定 */}
        <button
          type="button"
          style={{ ...titleBtnStyle, cursor: "default", opacity: 0.5 }}
          disabled
          title={t("clipboardwin.settingsHint")}
          aria-label={t("clipboardwin.settingsHint")}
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
      {/* 壳占位内容(本任务纯视觉):两签各一枚空占位,内容随下一任务 */}
      <div style={contentStyle} role="tabpanel">
        <div style={placeholderStyle}>{t("clipboardwin.placeholder")}</div>
      </div>
    </div>
  );
}
