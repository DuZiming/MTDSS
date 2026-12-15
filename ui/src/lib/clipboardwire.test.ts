/// 超级剪切板 wire 面钉板(V4-2 Task 11):TS↔Rust 跨语言缝的第一段——
/// clipboardwire.ts 的 RPC 包装 invoke 线形(命令名逐字+参数装配/缺省
/// 填充)+ 事件订阅名逐字 + 变更静默窗合并器。daemon 契约(Task 7-10
/// clipboard.* 面)另一侧由 api.rs 单测钉死;任一侧改名,本文件先红,
/// 不再静默落到「命令不存在」防御面。手法沿 preview.wire.test.ts
/// (invoke 线形)与 clipkeys.test.ts(纯逻辑直驱)。
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
const listenMock = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

import {
  CLIP_CHANGED_QUIET_MS,
  CLIP_LIST_DEFAULT_LIMIT,
  CLIP_TARGET_ERROR,
  ClipChangedCoalescer,
  EV_CLIPBOARD_CHANGED,
  EV_OPEN_CLIPBOARD,
  EV_OPEN_CLIPBOARD_TRANSFER,
  captureGet,
  captureNow,
  captureSet,
  clipListParams,
  clipboardPageRequested,
  closeClipboardWindow,
  copyEntry,
  deleteEntry,
  getEntry,
  getThumb,
  listClipboard,
  makeNewest,
  onClipboardChanged,
  onClipboardTransferRequested,
  openClipboardWindow,
  openTransferWindow,
  syncGet,
  syncSet,
  takeClipboardPageRequest,
  takeClipboardTransferRequest,
  takeClipboardTransferTarget,
  transferClaim,
  transferStart,
  transferWindowAck,
} from "./clipboardwire";

beforeEach(() => {
  invokeMock.mockReset().mockResolvedValue(undefined);
  listenMock.mockReset().mockResolvedValue(() => {});
});

afterEach(() => {
  vi.useRealTimers();
});

describe("clipListParams(参数装配纯函数,缺省填充)", () => {
  it("只给 tab:filter=all、q=\"\"、offset=0、limit=60(daemon 缺省对齐)", () => {
    expect(clipListParams("history")).toEqual({
      tab: "history",
      filter: "all",
      q: "",
      offset: 0,
      limit: 60,
    });
    expect(clipListParams("current")).toEqual({
      tab: "current",
      filter: "all",
      q: "",
      offset: 0,
      limit: 60,
    });
  });

  it("显式覆盖逐参透传,不整形", () => {
    expect(clipListParams("history", "files", "报告", 120, 200)).toEqual({
      tab: "history",
      filter: "files",
      q: "报告",
      offset: 120,
      limit: 200,
    });
  });

  it("缺省页长常量 = 60(daemon CLIP_LIST_LIMIT_DEFAULT 对齐)", () => {
    expect(CLIP_LIST_DEFAULT_LIMIT).toBe(60);
  });
});

describe("RPC 包装(invoke 线形,命令名逐字)", () => {
  it("listClipboard:clipboard_list,参数=clipListParams 装配原样", async () => {
    await listClipboard("current", "text", "剪", 30, 10);
    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock).toHaveBeenCalledWith("clipboard_list", {
      tab: "current",
      filter: "text",
      q: "剪",
      offset: 30,
      limit: 10,
    });
    // 缺省臂同走装配缺省
    await listClipboard("history");
    expect(invokeMock).toHaveBeenLastCalledWith("clipboard_list", {
      tab: "history",
      filter: "all",
      q: "",
      offset: 0,
      limit: 60,
    });
  });

  it("getEntry:clipboard_get {id}", async () => {
    await getEntry("e-1");
    expect(invokeMock).toHaveBeenCalledWith("clipboard_get", { id: "e-1" });
  });

  it("getThumb:clipboard_thumb {id,index}", async () => {
    await getThumb("e-1", 2);
    expect(invokeMock).toHaveBeenCalledWith("clipboard_thumb", { id: "e-1", index: 2 });
  });

  it("makeNewest:clipboard_make_newest {id}(R1 改名自 confirm;置顶不写系统剪切板)", async () => {
    await makeNewest("e-1");
    expect(invokeMock).toHaveBeenCalledWith("clipboard_make_newest", { id: "e-1" });
  });

  it("copyEntry:clipboard_copy {id}(R1 新增;仅写系统剪切板,零 store 变更)", async () => {
    await copyEntry("e-1");
    expect(invokeMock).toHaveBeenCalledWith("clipboard_copy", { id: "e-1" });
  });

  it("deleteEntry:clipboard_delete {id}", async () => {
    await deleteEntry("e-1");
    expect(invokeMock).toHaveBeenCalledWith("clipboard_delete", { id: "e-1" });
  });

  it("captureGet/captureSet 与 syncGet/syncSet:双开关两对读写形(R1)", async () => {
    await captureGet();
    expect(invokeMock).toHaveBeenCalledWith("clipboard_capture_get", undefined);
    // capture_now(T9 手动导入;Manual 模式导入钮):无参透传,命令名逐字
    invokeMock.mockResolvedValueOnce({ ok: true, id: "e-1" });
    await expect(captureNow()).resolves.toEqual({ ok: true, id: "e-1" });
    expect(invokeMock).toHaveBeenLastCalledWith("clipboard_capture_now", undefined);
    await captureSet(true);
    expect(invokeMock).toHaveBeenCalledWith("clipboard_capture_set", { enabled: true });
    await syncGet();
    expect(invokeMock).toHaveBeenCalledWith("clipboard_sync_get", undefined);
    await syncSet(false);
    expect(invokeMock).toHaveBeenCalledWith("clipboard_sync_set", { enabled: false });
    await syncSet(true);
    expect(invokeMock).toHaveBeenCalledWith("clipboard_sync_set", { enabled: true });
  });

  it("open/close 窗口命令与冷启动标记取走口:命令名逐字", async () => {
    await openClipboardWindow();
    expect(invokeMock).toHaveBeenCalledWith("open_clipboard_window", undefined);
    await closeClipboardWindow();
    expect(invokeMock).toHaveBeenCalledWith("close_clipboard_window", undefined);
    invokeMock.mockResolvedValueOnce(true);
    await expect(takeClipboardPageRequest()).resolves.toBe(true);
    expect(invokeMock).toHaveBeenCalledWith("take_clipboard_page_request", undefined);
  });
});

describe("粘贴传输小窗 RPC(R3b,invoke 线形,命令名逐字)", () => {
  it("transferClaim:clipboard_transfer_claim {entry_id};响应拆包", async () => {
    invokeMock.mockResolvedValueOnce({
      files: [{ name: "a.png", size: 12 }],
      total_size: 12,
      origin_device: "d-1",
      origin_name: "我的电脑",
      thumbs_n: 1,
    });
    const claim = await transferClaim("e-1");
    expect(invokeMock).toHaveBeenCalledWith("clipboard_transfer_claim", { entryId: "e-1" });
    expect(claim.files).toEqual([{ name: "a.png", size: 12 }]);
    expect(claim.origin_name).toBe("我的电脑");
    expect(claim.thumbs_n).toBe(1);
  });

  it("transferStart:clipboard_transfer_start {entry_id,target_dir};无策略不携 skip/overwrite 键", async () => {
    invokeMock.mockResolvedValueOnce({ job_id: "j-1" });
    await expect(transferStart("e-1", "C:\\t")).resolves.toEqual({ job_id: "j-1" });
    expect(invokeMock).toHaveBeenCalledWith("clipboard_transfer_start", {
      entryId: "e-1",
      targetDir: "C:\\t",
    });
  });

  it("transferStart:策略非空逐键透传(skip/overwrite 名单原样)", async () => {
    invokeMock.mockResolvedValueOnce({ job_id: "j-2" });
    await transferStart("e-1", "C:\\t", { skip: ["a.txt"], overwrite: ["b.txt"] });
    expect(invokeMock).toHaveBeenLastCalledWith("clipboard_transfer_start", {
      entryId: "e-1",
      targetDir: "C:\\t",
      skip: ["a.txt"],
      overwrite: ["b.txt"],
    });
  });

  it("transferWindowAck:clipboard_transfer_window_ack {entry_id}(挂载首 RPC)", async () => {
    invokeMock.mockResolvedValueOnce({ ok: true });
    await expect(transferWindowAck("e-9")).resolves.toEqual({ ok: true });
    expect(invokeMock).toHaveBeenCalledWith("clipboard_transfer_window_ack", { entryId: "e-9" });
  });

  it("takeClipboardTransferRequest/takeClipboardTransferTarget:取走口命令名逐字(载荷/缺席 null)", async () => {
    invokeMock.mockResolvedValueOnce("e-1");
    await expect(takeClipboardTransferRequest()).resolves.toBe("e-1");
    expect(invokeMock).toHaveBeenCalledWith("take_clipboard_transfer_request", undefined);
    invokeMock.mockResolvedValueOnce(null);
    await expect(takeClipboardTransferRequest()).resolves.toBeNull();
    invokeMock.mockResolvedValueOnce("C:\\t");
    await expect(takeClipboardTransferTarget("e-1")).resolves.toBe("C:\\t");
    expect(invokeMock).toHaveBeenCalledWith("take_clipboard_transfer_target", { entryId: "e-1" });
  });

  it("openTransferWindow:open_clipboard_transfer_window {entry_id}", async () => {
    await openTransferWindow("e-1");
    expect(invokeMock).toHaveBeenCalledWith("open_clipboard_transfer_window", { entryId: "e-1" });
  });

  it("哨兵与事件名常量钉死(跨端缝面,漂移即显形)", () => {
    expect(CLIP_TARGET_ERROR).toBe("!error");
    expect(EV_OPEN_CLIPBOARD_TRANSFER).toBe("daemon://open-clipboard-transfer");
  });
});

describe("事件订阅(事件名逐字,payload 拆包)", () => {
  it("onClipboardChanged:daemon://clipboard_changed;ids 直递回调", async () => {
    let handler!: (e: { payload: { ids: string[] } }) => void;
    listenMock.mockImplementation(async (_event: string, h: typeof handler) => {
      handler = h;
      return () => {};
    });
    const seen: string[][] = [];
    const un = await onClipboardChanged((ids) => seen.push(ids));
    expect(listenMock).toHaveBeenCalledWith(EV_CLIPBOARD_CHANGED, expect.any(Function));
    handler({ payload: { ids: ["a", "b"] } });
    expect(seen).toEqual([["a", "b"]]);
    expect(typeof un).toBe("function");
  });

  it("clipboardPageRequested:daemon://open-clipboard(镜像 open-update)", async () => {
    let handler!: () => void;
    listenMock.mockImplementation(async (_event: string, h: () => void) => {
      handler = h;
      return () => {};
    });
    let n = 0;
    const un = await clipboardPageRequested(() => n++);
    expect(listenMock).toHaveBeenCalledWith(EV_OPEN_CLIPBOARD, expect.any(Function));
    handler();
    expect(n).toBe(1);
    expect(typeof un).toBe("function");
  });

  it("onClipboardTransferRequested:daemon://open-clipboard-transfer;entry_id 拆包直递(R3b)", async () => {
    let handler!: (e: { payload: { entryId: string } }) => void;
    listenMock.mockImplementation(async (_event: string, h: typeof handler) => {
      handler = h;
      return () => {};
    });
    const seen: string[] = [];
    const un = await onClipboardTransferRequested((id) => seen.push(id));
    expect(listenMock).toHaveBeenCalledWith(EV_OPEN_CLIPBOARD_TRANSFER, expect.any(Function));
    (handler as (e: unknown) => void)({ payload: { entry_id: "e-7" } });
    expect(seen).toEqual(["e-7"]);
    expect(typeof un).toBe("function");
  });

  it("事件名常量钉死(跨端缝面,漂移即显形)", () => {
    expect(EV_CLIPBOARD_CHANGED).toBe("daemon://clipboard_changed");
    expect(EV_OPEN_CLIPBOARD).toBe("daemon://open-clipboard");
  });
});

describe("ClipChangedCoalescer(变更静默窗合并,纯逻辑)", () => {
  it("静默窗内多次 push 合并为一次回调,id 集按首见序去重合并", () => {
    vi.useFakeTimers();
    const fired: string[][] = [];
    const c = new ClipChangedCoalescer((ids) => fired.push(ids), 120);
    c.push(["a"]);
    c.push(["b", "a"]);
    vi.advanceTimersByTime(CLIP_CHANGED_QUIET_MS - 1);
    expect(fired).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(fired).toEqual([["a", "b"]]);
    c.dispose();
  });

  it("经典去抖语义:窗内新 push 重置静默窗(末次 push 后满窗才触发)", () => {
    vi.useFakeTimers();
    const fired: string[][] = [];
    const c = new ClipChangedCoalescer((ids) => fired.push(ids), 120);
    c.push(["a"]);
    vi.advanceTimersByTime(100);
    c.push(["b"]);
    vi.advanceTimersByTime(100);
    expect(fired).toEqual([]);
    vi.advanceTimersByTime(20);
    expect(fired).toEqual([["a", "b"]]);
    c.dispose();
  });

  it("触发后新 push 开新窗(连发流分批到达)", () => {
    vi.useFakeTimers();
    const fired: string[][] = [];
    const c = new ClipChangedCoalescer((ids) => fired.push(ids), 120);
    c.push(["a"]);
    vi.advanceTimersByTime(120);
    c.push(["b"]);
    vi.advanceTimersByTime(120);
    expect(fired).toEqual([["a"], ["b"]]);
    c.dispose();
  });

  it("dispose 收口:挂起窗取消,不再触发", () => {
    vi.useFakeTimers();
    const fired: string[][] = [];
    const c = new ClipChangedCoalescer((ids) => fired.push(ids), 120);
    c.push(["a"]);
    c.dispose();
    vi.advanceTimersByTime(1000);
    expect(fired).toEqual([]);
  });

  it("空 push 不触发回调(防御面)", () => {
    vi.useFakeTimers();
    const fired: string[][] = [];
    const c = new ClipChangedCoalescer((ids) => fired.push(ids), 120);
    c.push([]);
    vi.advanceTimersByTime(120);
    expect(fired).toEqual([]);
    c.dispose();
  });
});
