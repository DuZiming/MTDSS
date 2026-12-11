/// 粘贴传输小窗入口(V4-2 R3b):壳页挂载。主题无闪烁起步同主窗
/// main.tsx(createRoot 前同步落 data-theme,首帧即用持久化主题);
/// i18n/themes.css 自本入口引入(独立页不进主窗 index 面的 chunk 图)。
import React from "react";
import ReactDOM from "react-dom/client";

import TransferWindow from "./TransferWindow";
import "../i18n";
import "../themes.css";
import { loadTheme } from "../lib/theme";

document.documentElement.dataset.theme = loadTheme();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <TransferWindow />
  </React.StrictMode>,
);
