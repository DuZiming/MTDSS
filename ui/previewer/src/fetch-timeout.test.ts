// @vitest-environment happy-dom
/// 取数看门狗 + 在飞覆盖层测试(V4-1b T5):fetchWithTimeout 在飞期挂
/// 全屏 pending 面(「正在取数…」),落定( resolve/reject)归零摘除;
/// 文档三路并发(pdf/text/office)单覆盖层。
import { afterEach, describe, expect, it, vi } from "vitest";
import { FETCH_TIMEOUT_MS, fetchWithTimeout } from "./fetch-timeout";

const overlay = (): HTMLElement | null =>
  document.querySelector<HTMLElement>(".mtdss-preview__fetch-pending");

afterEach(() => {
  vi.unstubAllGlobals();
  document.querySelectorAll(".mtdss-preview__fetch-pending").forEach((e) => e.remove());
});

describe("fetchWithTimeout 在飞覆盖层(V4-1b T5)", () => {
  it("在飞期覆盖层在场,resolve 即摘除(体含「正在取数…」)", async () => {
    let release!: (v: Response) => void;
    vi.stubGlobal(
      "fetch",
      vi.fn(
        () =>
          new Promise<Response>((res) => {
            release = res;
          }),
      ),
    );
    const p = fetchWithTimeout("http://x/y");
    await vi.waitFor(() => expect(overlay()).not.toBeNull(), "在飞应挂覆盖层");
    expect(overlay()!.textContent).toContain("正在取数…");
    release({ ok: true } as unknown as Response);
    await p;
    expect(overlay()).toBeNull();
  });

  it("reject 路径覆盖层同面摘除(finally 对称)", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(() => Promise.reject(new Error("boom"))),
    );
    await expect(fetchWithTimeout("http://x/y")).rejects.toThrow("boom");
    expect(overlay()).toBeNull();
  });

  it("双路并发单覆盖层,归零才摘", async () => {
    const gates: Array<(v: Response) => void> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(
        () =>
          new Promise<Response>((res) => {
            gates.push(res);
          }),
      ),
    );
    const p1 = fetchWithTimeout("http://x/1");
    const p2 = fetchWithTimeout("http://x/2");
    await vi.waitFor(() => expect(overlay()).not.toBeNull());
    gates[0]({ ok: true } as unknown as Response);
    await p1;
    expect(overlay()).not.toBeNull("另一路仍在飞,覆盖层保留");
    gates[1]({ ok: true } as unknown as Response);
    await p2;
    expect(overlay()).toBeNull("归零才摘");
  });

  it("超时窗常量锚(45s;改值须同步本断言)", () => {
    expect(FETCH_TIMEOUT_MS).toBe(45_000);
  });
});
