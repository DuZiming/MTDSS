/// HTML 查看器(V4-1c HTML 查看器波):sandbox iframe 渲染 HTML 文件。
///
/// 安全红线(不可信内容):
/// - `sandbox` 属性**不带** `allow-same-origin`/`allow-scripts`/`allow-forms`
///   /`allow-popups`——JS 全禁、同源全断、表单/弹窗全断
/// - CSS 照渲(大多数保存页的样式可看)
/// - 外链资源(http:// https:// 图片/CSS)不拦——sandbox 已断 JS,静态
///   资源加载不构成执行面;真正的攻击面(JS)已被 sandbox 属性封死
/// - srcdoc 而非 src URL——内容直接内嵌,不经网络二次取
///
/// 消费面:previewer bundle(桌面 Tauri WebView + iOS WKWebView 共用)。
import type { PreviewEvent, PreviewHandle, PreviewRequest } from "./types";
import type { PreviewStrings } from "./strings";

export function mountHtml(
  el: HTMLElement,
  req: PreviewRequest,
  onEvent: (e: PreviewEvent) => void,
  strings: PreviewStrings,
): PreviewHandle {
  let destroyed = false;
  const root = document.createElement("div");
  root.className = "mtdss-preview mtdss-preview--html";

  async function load(): Promise<void> {
    if (req.urls.raw === undefined) {
      onEvent({ type: "error", message: strings.htmlLoadFailed });
      return;
    }
    const res = await fetch(req.urls.raw);
    if (!res.ok) {
      onEvent({ type: "error", message: strings.htmlLoadFailed });
      return;
    }
    const html = await res.text();
    if (destroyed) return;

    // sandbox 无 allow-* 旗 = 最大限制:JS 禁、同源断、表单/弹窗/导航全断
    const iframe = document.createElement("iframe");
    iframe.setAttribute("sandbox", "");
    iframe.setAttribute("srcdoc", html);
    iframe.className = "mtdss-preview__html-frame";
    root.appendChild(iframe);
  }

  load().catch(() => {
    if (!destroyed) {
      onEvent({ type: "error", message: strings.htmlLoadFailed });
    }
  });

  el.appendChild(root);
  return {
    destroy(): void {
      destroyed = true;
      root.remove();
    },
  };
}
