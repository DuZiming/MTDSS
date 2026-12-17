/// 更新页覆盖层渲染面(V4-3 T5):发现新版本词面 + 「前往下载页」按钮
/// (daemon download_page 锚点单一消费面)。组件 SSR 冒烟纪律(沿
/// settings.test.tsx:react-dom/server 纯字符串渲染,不跑 effects;
/// plugin-opener 的 openUrl 不在本面——点击行为归浏览器形态,SSR 只钉
/// 渲染契约)。
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import "../i18n";

import type { UpdateSnapshot } from "../lib/update";
import UpdatePage from "./UpdatePage";

/// 快照合成(缺省字段 = normalize 归一形态)。
function snap(over: Partial<UpdateSnapshot>): UpdateSnapshot {
  return {
    state: "idle",
    current: "1.6.0",
    latest: null,
    notes: null,
    progress: null,
    error: null,
    download_page: null,
    url: null,
    ...over,
  };
}

function render(snapshots: UpdateSnapshot, busy = false): string {
  return renderToStaticMarkup(
    createElement(UpdatePage, {
      snapshot: snapshots,
      busy,
      onApply: () => {},
      onCheck: () => {},
      onClose: () => {},
    }),
  );
}

describe("更新页(V4-3 T5 下载页跳转面)", () => {
  /// available:发现新版本词面 + 版本号 + 「前往下载页」按钮(daemon
  /// download_page 在场即渲染,前端不嗅探平台)。
  it("available renders new-version tier and download-page button", () => {
    const html = render(
      snap({
        state: "available",
        latest: "1.7.0",
        download_page: "https://www.mtdss.top/dl/#linux",
        url: "https://dl.example.invalid/dl/synshu/linux/1.7.0/Synshu.tar.gz",
      }),
    );
    expect(html).toContain("发现新版本");
    expect(html).toContain("1.7.0");
    expect(html).toContain("前往下载页");
  });

  /// idle:检查更新入口照旧,无下载页按钮(无跳转面不渲染)。
  it("idle renders check entry without download-page button", () => {
    const html = render(snap({ state: "idle" }));
    expect(html).toContain("已是最新版本");
    expect(html).toContain("检查更新");
    expect(html).not.toContain("前往下载页");
  });

  /// download_page 缺省(旧 daemon/字段缺席):available 也不出按钮
  /// (按钮渲染完全由锚点字段驱动,无值不猜测)。
  it("available without download_page suppresses the button", () => {
    const html = render(snap({ state: "available", latest: "1.7.0", download_page: null }));
    expect(html).not.toContain("前往下载页");
  });

  /// failed:重试面照旧(下载页按钮不进失败面——失败文案已带引导词时
  /// 由 daemon 侧通知承载)。
  it("failed keeps retry face without download-page button", () => {
    const html = render(
      snap({
        state: "failed",
        latest: "1.7.0",
        error: "下载失败:超时",
        download_page: "https://www.mtdss.top/dl/#linux",
      }),
    );
    expect(html).toContain("重试");
    expect(html).not.toContain("前往下载页");
  });
});
