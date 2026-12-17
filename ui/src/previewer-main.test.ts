// @vitest-environment happy-dom
/// 弹出独立窗 boot 消费形钉面(V4-1 T20 fix round 1 Important #1,Rust→窗向
/// 的第四段缝):preview_popout 经 eval 注入 `window.__MTDSS_PREVIEW_BOOT__`
/// = <boot JSON>(popout.rs 线形),本文件钉窗内消费侧——previewer-main.ts
/// 读 boot.req/boot.handle:在场 = mountPreview 收同一 req 对象 + 关窗收口
/// 接线;缺席 = 「缺少预览参数」防御面零装配。
///
/// field r12(2026-11-23 多开重构)关窗语义:Esc/X=真销毁——Esc=win.close;
/// CloseRequested 不再 preventDefault(放行原生销毁),收口=销毁挂载+
/// previewClose 释句柄(IPC 已派发,窗亡不碍)。r10 离屏停放(setPosition)
/// 断言为「不得再出现」。
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mountPreviewMock = vi.fn();
const closeMock = vi.fn().mockResolvedValue(undefined);
const destroyWinMock = vi.fn().mockResolvedValue(undefined);
const setPositionMock = vi.fn().mockResolvedValue(undefined);
const hideMock = vi.fn().mockResolvedValue(undefined);
const onCloseRequestedMock = vi.fn().mockResolvedValue(() => {});
const previewCloseMock = vi.fn().mockResolvedValue(undefined);
const daemonStatusMock = vi.fn();
const daemonDevicesMock = vi.fn();

vi.mock("@mtdss/previewer", () => ({
  mountPreview: (...args: unknown[]) => mountPreviewMock(...args),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    close: (...args: unknown[]) => closeMock(...args),
    destroy: (...args: unknown[]) => destroyWinMock(...args),
    hide: (...args: unknown[]) => hideMock(...args),
    setPosition: (...args: unknown[]) => setPositionMock(...args),
    onCloseRequested: (...args: unknown[]) => onCloseRequestedMock(...args),
  }),
}));
vi.mock("./lib/daemon", () => ({
  previewClose: (...args: unknown[]) => previewCloseMock(...args),
  daemonStatus: (...args: unknown[]) => daemonStatusMock(...args),
  daemonDevices: (...args: unknown[]) => daemonDevicesMock(...args),
}));

import type { PreviewRequest } from "@mtdss/previewer";

const REQ: PreviewRequest = {
  kind: "unsupported",
  urls: { raw: "http://127.0.0.1:45678/f/h-1/raw?t=tok" },
  meta: { name: "包.zip", size: 7 },
};

const VIDEO_REQ: PreviewRequest = {
  kind: "video",
  urls: { raw: "http://127.0.0.1:45678/f/h-2/raw?t=tok" },
  meta: { name: "片.mp4", size: 4096 },
};

async function bootWindow(boot: { req: PreviewRequest; handle: string } | null): Promise<HTMLElement> {
  vi.resetModules();
  document.body.innerHTML = "";
  const host = document.createElement("div");
  host.id = "root";
  document.body.appendChild(host);
  if (boot != null) {
    (window as unknown as { __MTDSS_PREVIEW_BOOT__?: unknown }).__MTDSS_PREVIEW_BOOT__ = boot;
  } else {
    delete (window as unknown as { __MTDSS_PREVIEW_BOOT__?: unknown }).__MTDSS_PREVIEW_BOOT__;
  }
  if (boot != null) {
    await import("./previewer-main");
  } else {
    // boot 缺席 = 模块顶层 await 永续轮询(import promise 永不落)——
    // 这正是被测行为:race 一个短窗让断言先行,import 悬置由 vitest 清场。
    await Promise.race([
      import("./previewer-main"),
      new Promise((resolve) => setTimeout(resolve, 250)),
    ]);
  }
  return host;
}

afterEach(() => {
  // 卸载上一模块实例的 boot-set 监听器(happy-dom window 复用防双触发)
  (window as unknown as { __MTDSS_PREVIEW_TEARDOWN__?: () => void }).__MTDSS_PREVIEW_TEARDOWN__?.();
});

beforeEach(() => {
  mountPreviewMock.mockReset().mockImplementation(() => ({ destroy: destroyMock }));
  closeMock.mockReset().mockResolvedValue(undefined);
  onCloseRequestedMock.mockReset().mockResolvedValue(() => {});
  hideMock.mockReset().mockResolvedValue(undefined);
  setPositionMock.mockReset().mockResolvedValue(undefined);
  previewCloseMock.mockReset().mockResolvedValue(undefined);
  daemonStatusMock.mockReset().mockResolvedValue({
    device: { device_id: "d-self", name: "本机" },
  });
  daemonDevicesMock.mockReset().mockResolvedValue({
    devices: [{ device_id: "d-self", name: "本机", platform: "linux", online: true }],
  });
});

const destroyMock = vi.fn();

describe("previewer-main(boot 消费形,四段缝第四段;r12 关窗=preventDefault+destroy)", () => {
  it("boot 在场:mountPreview 收 boot.req;Esc=destroy 真销毁;X=preventDefault+destroy+收口句柄", async () => {
    const host = await bootWindow({ req: REQ, handle: "h-9" });
    expect(mountPreviewMock).toHaveBeenCalledTimes(1);
    expect(mountPreviewMock.mock.calls[0][0]).toBe(host); // 挂载点 = #root
    expect(mountPreviewMock.mock.calls[0][1]).toBe(REQ); // req 原样透传(消费 boot.req)
    expect(destroyMock).not.toHaveBeenCalled();
    // Esc = destroy 强销毁(close() 与 CloseRequested 互喂死循环,r12 定形)
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    await Promise.resolve();
    expect(destroyWinMock).toHaveBeenCalledTimes(1);
    expect(closeMock).not.toHaveBeenCalled();
    expect(setPositionMock).not.toHaveBeenCalled(); // r10 离屏停放退役
    expect(hideMock).not.toHaveBeenCalled();
    expect(destroyMock).toHaveBeenCalledTimes(1); // 收口链:销毁挂载+释句柄
    expect(previewCloseMock).toHaveBeenCalledWith("h-9");
    // X 关:注册了 CloseRequested;handler 吞原生回合(preventDefault)+
    // destroy 强销毁 + 同面收口
    expect(onCloseRequestedMock).toHaveBeenCalledTimes(1);
    const handler = onCloseRequestedMock.mock.calls[0][0] as (e: {
      preventDefault: () => void;
    }) => void;
    const event = { preventDefault: vi.fn() };
    handler(event);
    await Promise.resolve();
    expect(event.preventDefault).toHaveBeenCalledTimes(1);
    expect(destroyWinMock).toHaveBeenCalledTimes(2);
    // 幂等面:Esc 已收口(current=null),二次关窗不再重复销毁挂载/释句柄
    expect(destroyMock).toHaveBeenCalledTimes(1);
    expect(previewCloseMock).toHaveBeenCalledTimes(1);
    // 非Esc按键零动作
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    expect(destroyWinMock).toHaveBeenCalledTimes(2);
  });

  it("boot 缺席:轮询永续等待;boot-set 事件后补挂载", async () => {
    const host = await bootWindow(null);
    expect(mountPreviewMock).not.toHaveBeenCalled();
    expect(hideMock).not.toHaveBeenCalled();
    expect(setPositionMock).not.toHaveBeenCalled();
    expect(closeMock).not.toHaveBeenCalled();
    expect(onCloseRequestedMock).not.toHaveBeenCalled();
    expect(previewCloseMock).not.toHaveBeenCalled();
    expect(host.textContent).not.toContain("缺少预览参数");
    // 后补:boot-set 事件到达即挂(eval 注入派事件;首挂后事件=换面)
    (window as unknown as { __MTDSS_PREVIEW_BOOT__?: unknown }).__MTDSS_PREVIEW_BOOT__ = {
      req: REQ,
      handle: "h-late",
    };
    window.dispatchEvent(new Event("mtdss-boot-set"));
    expect(mountPreviewMock).toHaveBeenCalledTimes(1);
    expect(mountPreviewMock.mock.calls[0][1]).toBe(REQ);
  }, 8000);
});

// ---- 视频缺件降级 toast(V4-3 T6;spec §7/§13#4)----
// mountPreview 第三参 onEvent 此前恒空函;T6 起消费失败事件 → 平台×事件
// 映射(纯函数 previewVideoToast,文案钉面在 previewToast.test.ts)→
// 命中才出窗内 pv-toast(本组钉接线面:事件消费/平台来源 IPC/静默面)。
describe("previewer-main 视频缺件 toast 接线(T6)", () => {
  /// flush 微观任务链(onEvent → selfPlatform IPC 两跳 → DOM 追加)。
  const flush = (): Promise<void> =>
    new Promise((r) => setTimeout(r, 0)).then(() => new Promise((r) => setTimeout(r, 0)));

  function onEventOf(): (e: unknown) => void {
    expect(mountPreviewMock).toHaveBeenCalledTimes(1);
    return mountPreviewMock.mock.calls[0][2] as (e: unknown) => void;
  }

  it("linux + video retry_needed → pv-toast 出(缺件词+apt 命令;平台=self 设备 IPC 面)", async () => {
    await bootWindow({ req: VIDEO_REQ, handle: "h-v1" });
    onEventOf()({ type: "retry_needed", message: "视频加载失败" });
    await flush();
    const toast = document.querySelector(".pv-toast");
    expect(toast).not.toBeNull();
    expect(toast?.textContent).toContain("缺少视频解码组件");
    expect(toast?.textContent).toContain("gstreamer1.0-plugins-good");
    expect(daemonStatusMock).toHaveBeenCalledTimes(1);
    expect(daemonDevicesMock).toHaveBeenCalledTimes(1);
  });

  it("macos + video 失败 → 通用失败词 toast(无 gst/apt 词面)", async () => {
    daemonDevicesMock.mockResolvedValue({
      devices: [{ device_id: "d-self", name: "本机", platform: "macos", online: true }],
    });
    await bootWindow({ req: VIDEO_REQ, handle: "h-v2" });
    onEventOf()({ type: "error", message: "视频加载失败" });
    await flush();
    const toast = document.querySelector(".pv-toast");
    expect(toast?.textContent).toContain("视频加载失败");
    expect(toast?.textContent).not.toContain("gstreamer");
  });

  it("video + meta 成功事件 → 零 toast(成功面不弹)", async () => {
    await bootWindow({ req: VIDEO_REQ, handle: "h-v3" });
    onEventOf()({ type: "meta", bytes: VIDEO_REQ.meta.size });
    await flush();
    expect(document.querySelector(".pv-toast")).toBeNull();
  });

  it("非视频 kind 失败 → 零 toast(内联覆盖层承担)", async () => {
    await bootWindow({ req: REQ, handle: "h-v4" });
    onEventOf()({ type: "retry_needed", message: "原图加载失败" });
    await flush();
    expect(document.querySelector(".pv-toast")).toBeNull();
  });

  it("同文案失败连发 → 幂等不叠(重试连败不重复同词)", async () => {
    await bootWindow({ req: VIDEO_REQ, handle: "h-v5" });
    const onEvent = onEventOf();
    onEvent({ type: "retry_needed", message: "视频加载失败" });
    await flush();
    onEvent({ type: "retry_needed", message: "视频加载失败" });
    await flush();
    expect(document.querySelectorAll(".pv-toast")).toHaveLength(1);
  });

  it("IPC 平台双拉失败 → 通用失败词兜底(不嗅探不猜测)", async () => {
    daemonStatusMock.mockRejectedValue(new Error("ipc down"));
    daemonDevicesMock.mockRejectedValue(new Error("ipc down"));
    await bootWindow({ req: VIDEO_REQ, handle: "h-v6" });
    onEventOf()({ type: "retry_needed", message: "视频加载失败" });
    await flush();
    const toast = document.querySelector(".pv-toast");
    expect(toast?.textContent).toContain("视频加载失败");
    expect(toast?.textContent).not.toContain("gstreamer");
  });
});
