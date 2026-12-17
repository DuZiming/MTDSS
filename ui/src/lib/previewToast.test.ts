// @vitest-environment happy-dom
/// 视频缺件降级提示映射纯函数钉面(V4-3 T6;spec §7/§13#4):查看器失败
/// 事件 × 本机平台 → 窗内 toast 文案。平台判定不搞前端嗅探(沿 T5
/// download_page 先例):linux=webkit2gtk 系统解码,gst H.264 插件缺席是
/// 伞形风险面 → 引导词携 apt 装件命令;macos(原生编解码)/windows(
/// WebView2)/未知(null/缺)→ 通用失败词。非视频 kind 与 meta/nav 事件
/// 恒 null(查看器内联覆盖层已承担失败呈现,toast 不重复)。
import { describe, expect, it } from "vitest";

import {
  GST_INSTALL_CMD,
  previewVideoToast,
} from "./previewToast";

describe("previewVideoToast(平台 × 事件 → 文案映射)", () => {
  it("常量锚:GST_INSTALL_CMD 逐字(spec §13#4 缓解词面,改词须过本锚)", () => {
    expect(GST_INSTALL_CMD).toBe(
      "sudo apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav",
    );
  });

  it("linux + video 失败(error/retry_needed)→ gst 缺件引导(缺件词+apt 命令+FAQ 指引)", () => {
    for (const type of ["error", "retry_needed"] as const) {
      const out = previewVideoToast("video", { type }, "linux");
      expect(out, `type=${type}`).not.toBeNull();
      expect(out!.title).toBe("视频播放失败");
      expect(out!.body).toContain("缺少视频解码组件");
      expect(out!.body).toContain(GST_INSTALL_CMD);
      expect(out!.body).toContain("FAQ");
    }
  });

  it("macos/windows + video 失败 → 通用失败词(不携 gst/apt 词面)", () => {
    for (const platform of ["macos", "windows"] as const) {
      const out = previewVideoToast("video", { type: "retry_needed" }, platform);
      expect(out, `platform=${platform}`).not.toBeNull();
      expect(out!.title).toBe("视频播放失败");
      expect(out!.body).not.toContain("sudo");
      expect(out!.body).not.toContain("gstreamer");
    }
  });

  it("平台未知(null/undefined/空)→ 通用失败词(嗅探缺位不猜)", () => {
    for (const platform of [null, undefined, ""] as const) {
      const out = previewVideoToast("video", { type: "error" }, platform);
      expect(out).not.toBeNull();
      expect(out!.body).not.toContain("gstreamer");
    }
  });

  it("非视频 kind(image/pdf/audio/text/md/unsupported)失败 → null(内联覆盖层已承担)", () => {
    for (const kind of ["image", "pdf", "audio", "text", "md", "unsupported"] as const) {
      expect(previewVideoToast(kind, { type: "retry_needed" }, "linux"), kind).toBeNull();
    }
  });

  it("video + 非失败事件(meta/nav)→ null(成功/导航不弹 toast)", () => {
    for (const type of ["meta", "nav"] as const) {
      expect(previewVideoToast("video", { type }, "linux"), type).toBeNull();
    }
  });
});
