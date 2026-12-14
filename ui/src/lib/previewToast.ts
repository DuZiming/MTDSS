/// 视频缺件降级提示映射(V4-3 T6;spec §7/§13#4):预览查看器的失败事件
/// × 本机设备平台 → 窗内 toast 文案(独立预览窗 previewer-main 消费)。
///
/// 平台判定不搞前端嗅探(沿 T5 download_page 先例):本机 platform 来自
/// devices store 里 self 设备(daemon `devices` RPC,`platform === "linux"
/// |"macos"|"windows"|…`),取值面与 address.ts 路径语法分流同源。linux =
/// webkit2gtk 系统解码,gstreamer H.264 插件缺席是伞形风险面(AppImage
/// 不捆 gst)→ 引导词携 apt 装件命令 + 手册 FAQ 指引;macos 原生编解码、
/// windows WebView2 均无此面(平台未知/缺位也不猜)→ 通用失败词。
///
/// 非视频 kind 与非失败事件恒 null:查看器(umd previewer 包)对全部 kind
/// 的失败已出内联覆盖层(失败词+重试钮+下载链接),toast 只补「视频缺件
/// 引导」这一覆盖层词替代不了的平台面(覆盖层 guide 词是跨平台通用文案,
/// 不能按端分流——分流在容器侧事件消费处完成,本函数即该单点)。
///
/// 运行时零 import(仅类型引用),测试直驱纯函数。

import type { PreviewKind } from "@mtdss/previewer";

/// gst 装件命令(spec §13#4 缓解词面钉死;Ubuntu 系三件套,改词须过
/// previewToast.test.ts 常量锚)。
export const GST_INSTALL_CMD =
  "sudo apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav";

/// toast 文案切片(title/body 与 NotifyToasts 的 ToastItem 同名段对齐;
/// 独立预览窗无 id/tone 队列面,失败词恒 error 色由渲染侧钉死)。
export interface PreviewToastCopy {
  title: string;
  body: string;
}

/// 查看器失败事件 → toast 文案;非「视频 kind 的失败事件」恒 null。
/// selfPlatform = 本机设备 platform(devices store self 行;null/缺 = 未知,
/// 落通用失败词,绝不嗅探 navigator)。
export function previewVideoToast(
  kind: PreviewKind,
  ev: { type: string },
  selfPlatform: string | null | undefined,
): PreviewToastCopy | null {
  if (ev.type !== "error" && ev.type !== "retry_needed") return null;
  if (kind !== "video") return null;
  if (selfPlatform === "linux") {
    return {
      title: "视频播放失败",
      body: `缺少视频解码组件(H.264):${GST_INSTALL_CMD};安装后重新打开预览窗,详见使用手册 FAQ。`,
    };
  }
  return { title: "视频播放失败", body: "视频加载失败,可点重试或下载后查看。" };
}
