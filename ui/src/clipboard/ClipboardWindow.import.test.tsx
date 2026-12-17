/// 导入钮条件渲染钉板(V4-3 T9):「导入当前系统剪切板」钮**仅 Manual
/// 模式显**(Wayland 降级形态;auto/未装配 = 不渲染)——SSR 首帧直驱
/// (沿 Toolbar.test 手法):mode 三值矩阵 + i18n 词面 + busy 禁用态。
/// mode 缺省(undefined = capture_get 未带 mode 键:未装配/非 Linux)与
/// "auto" 同收。
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn().mockResolvedValue(() => {}) }));

import "../i18n";

import i18n from "../i18n";
import { ImportButton } from "./ClipboardWindow";

const noop = () => {};

/// i18n 词表取词(zh 内联装配,与 main.tsx 同源)。
const label = (): string => i18n.t("clipboardwin.import") as string;

describe("ImportButton (T9 手动导入条件渲染)", () => {
  it("manual 模式渲染导入钮(词面 = clipboardwin.import)", () => {
    const html = renderToStaticMarkup(
      createElement(ImportButton, { mode: "manual", busy: false, onImport: noop }),
    );
    expect(html).toContain("<button");
    expect(html).toContain(label());
    expect(html).toContain("导入当前系统剪切板");
  });

  it("auto / 缺省 mode 不渲染(自动捕获层在场/未装配均无导入钮)", () => {
    for (const mode of ["auto", undefined] as const) {
      const html = renderToStaticMarkup(
        createElement(ImportButton, { mode, busy: false, onImport: noop }),
      );
      expect(html, `mode=${mode} 应零渲染`).toBe("");
    }
  });

  it("busy 在途禁用(disabled 属性行内呈现)", () => {
    const html = renderToStaticMarkup(
      createElement(ImportButton, { mode: "manual", busy: true, onImport: noop }),
    );
    expect(html).toContain("disabled");
  });
});
