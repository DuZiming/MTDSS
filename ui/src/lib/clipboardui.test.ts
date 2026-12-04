/// 剪切板 UI 纯逻辑钉板(V4-2 Task 12):currentCards(每 last_device 最
/// 新一张+整体降序+双 tie-break)/ relTime(五档边界)/ entrySubtitle
/// (文字字数/文件个数+人读大小,截断附已收录比)/ kindText。Task 14 增
/// mergeIncoming(clipboard_changed 增量合并:新条前置/既有原位更新/
/// 缺席保序/纯函数)。
/// zh 文案单源于 clipboardui.ts 本文件(filetype.ts 同款裁定);UI 只渲染。
/// 设备徽章点色/名不在此钉:色=64 色板 deviceColorMap(favorites.test.ts
/// 已逐字节钉),名=devices 快照投影。手法沿 clipkeys.test.ts(纯逻辑
/// 直驱)与 clipboardwire.test.ts(钉面纪律)。
import { describe, expect, it } from "vitest";

import type { WireEntry } from "./clipboardwire";
import {
  currentCards,
  entrySubtitle,
  filterEntries,
  groupByDay,
  humanSize,
  kindText,
  mergeIncoming,
  relTime,
} from "./clipboardui";

/// 测试夹具:WireEntry 恒在字段给占位缺省,测试只关心被钉的键。
function ent(partial: Partial<WireEntry> & Pick<WireEntry, "id" | "kind">): WireEntry {
  return {
    chars: 5,
    files: [],
    total_size: 0,
    origin_device: "dev-a",
    last_device: "dev-a",
    last_copied_ms: 0,
    thumbs_n: 0,
    ...partial,
  };
}

/// 本地时区构造器(测试双端都走本地分量,断言与时区无关)。
function localMs(y: number, mo: number, d: number, h = 0, mi = 0, s = 0): number {
  return new Date(y, mo - 1, d, h, mi, s).getTime();
}

describe("currentCards(每 last_device 最新一张,整体降序)", () => {
  it("3 设备各 2 条 → 3 张卡,各取本设备最新且按时间降序", () => {
    const t0 = 1_000;
    const entries = [
      ent({ id: "a1", kind: "text", last_device: "pc-a", last_copied_ms: t0 }),
      ent({ id: "a2", kind: "text", last_device: "pc-a", last_copied_ms: t0 + 300 }),
      ent({ id: "b1", kind: "text", last_device: "pc-b", last_copied_ms: t0 + 100 }),
      ent({ id: "b2", kind: "text", last_device: "pc-b", last_copied_ms: t0 + 400 }),
      ent({ id: "c1", kind: "text", last_device: "pc-c", last_copied_ms: t0 + 200 }),
      ent({ id: "c2", kind: "text", last_device: "pc-c", last_copied_ms: t0 + 500 }),
    ];
    const cards = currentCards(entries);
    expect(cards.map((e) => e.id)).toEqual(["c2", "b2", "a2"]);
    expect(cards.map((e) => e.last_device)).toEqual(["pc-c", "pc-b", "pc-a"]);
  });

  it("无条目的设备不出现(只投影 entries 里在场的 last_device)", () => {
    const entries = [
      ent({ id: "a1", kind: "text", last_device: "pc-a", last_copied_ms: 10 }),
      ent({ id: "b1", kind: "text", last_device: "pc-b", last_copied_ms: 20 }),
    ];
    const cards = currentCards(entries);
    expect(cards).toHaveLength(2);
    expect(new Set(cards.map((e) => e.last_device))).toEqual(new Set(["pc-a", "pc-b"]));
  });

  it("同设备同毫秒:id 升序者胜(确定性,不随入参顺序漂)", () => {
    const entries = [
      ent({ id: "b", kind: "text", last_device: "pc-a", last_copied_ms: 500 }),
      ent({ id: "a", kind: "text", last_device: "pc-a", last_copied_ms: 500 }),
    ];
    expect(currentCards(entries).map((e) => e.id)).toEqual(["a"]);
    // 反序入参同结果
    expect(currentCards([...entries].reverse()).map((e) => e.id)).toEqual(["a"]);
  });

  it("跨设备整体并列:id 升序稳定次序", () => {
    const entries = [
      ent({ id: "z", kind: "text", last_device: "pc-z", last_copied_ms: 100 }),
      ent({ id: "y", kind: "text", last_device: "pc-y", last_copied_ms: 100 }),
    ];
    expect(currentCards(entries).map((e) => e.last_device)).toEqual(["pc-y", "pc-z"]);
  });

  it("空输入 → 空卡组;纯函数不改入参", () => {
    expect(currentCards([])).toEqual([]);
    const entries = [ent({ id: "a1", kind: "text", last_device: "pc-a", last_copied_ms: 1 })];
    currentCards(entries);
    expect(entries).toHaveLength(1);
  });
});

describe("relTime(五档:刚刚/N 分钟前/N 小时前/昨天 HH:mm/YYYY-MM-DD)", () => {
  // now = 本地 2026-12-05 12:00:00(所有边界相对它钉)
  const now = localMs(2026, 12, 5, 12, 0, 0);

  it("刚刚:<60s(含时钟轻漂的负差)", () => {
    expect(relTime(now - 0, now)).toBe("刚刚");
    expect(relTime(now - 59_000, now)).toBe("刚刚");
    expect(relTime(now + 5_000, now)).toBe("刚刚"); // 未来戳(对端时钟快)→ 刚刚
  });

  it("N 分钟前:[60s,60m),向下取整", () => {
    expect(relTime(now - 60_000, now)).toBe("1 分钟前");
    expect(relTime(now - 90_000, now)).toBe("1 分钟前");
    expect(relTime(now - 120_000, now)).toBe("2 分钟前");
    expect(relTime(now - 59 * 60_000, now)).toBe("59 分钟前");
  });

  it("N 小时前:[60m,24h),向下取整;跨午夜仍走小时档(<24h 优先)", () => {
    expect(relTime(now - 3_600_000, now)).toBe("1 小时前");
    expect(relTime(now - 90 * 60_000, now)).toBe("1 小时前");
    expect(relTime(now - 23 * 3_600_000, now)).toBe("23 小时前");
    // 23:30 复制,次日 09:00 看(9.5h):跨日但 <24h → 小时档,不跳「昨天」
    const now2 = localMs(2026, 12, 5, 9, 0, 0);
    const copied = localMs(2026, 12, 4, 23, 30, 0);
    expect(relTime(copied, now2)).toBe("9 小时前");
  });

  it("昨天 HH:mm:本地日历昨天(≥24h 之外才落到本档),分钟补零", () => {
    expect(relTime(now - 24 * 3_600_000, now)).toBe("昨天 12:00");
    const now2 = localMs(2026, 12, 5, 10, 0, 0);
    expect(relTime(localMs(2026, 12, 4, 9, 30, 0), now2)).toBe("昨天 09:30");
    expect(relTime(localMs(2026, 12, 4, 9, 5, 0), now2)).toBe("昨天 09:05");
  });

  it("YYYY-MM-DD:前天及更早(补零日期)", () => {
    expect(relTime(localMs(2026, 12, 3, 12, 0, 0), now)).toBe("2026-12-03");
    expect(relTime(localMs(2025, 1, 5, 8, 0, 0), now)).toBe("2025-01-05");
  });
});

describe("humanSize(B/KB/MB/GB,1024 进制,KB 起 1 位小数)", () => {
  it("B 档整数不进位", () => {
    expect(humanSize(0)).toBe("0 B");
    expect(humanSize(1)).toBe("1 B");
    expect(humanSize(1023)).toBe("1023 B");
  });

  it("KB/MB/GB 边界与 1 位小数", () => {
    expect(humanSize(1024)).toBe("1.0 KB");
    expect(humanSize(1536)).toBe("1.5 KB");
    expect(humanSize(1024 * 1024)).toBe("1.0 MB");
    expect(humanSize(1024 * 1024 * 5 + 1024 * 200)).toBe("5.2 MB");
    expect(humanSize(1024 * 1024 * 1024)).toBe("1.0 GB");
  });

  it("GB 封顶(无 TB 档)", () => {
    expect(humanSize(1024 ** 4)).toBe("1024.0 GB");
  });
});

describe("entrySubtitle(卡面 kind/size 徽章文案,zh 单源)", () => {
  it("文字条目:文字 · N 字", () => {
    expect(entrySubtitle(ent({ id: "t", kind: "text", chars: 123 }))).toBe("文字 · 123 字");
    expect(entrySubtitle(ent({ id: "t", kind: "text", chars: 0 }))).toBe("文字 · 0 字");
  });

  it("文件条目:N 个文件 · 人读大小", () => {
    const files = [
      { name: "a.png", size: 1024 },
      { name: "b.png", size: 512 },
    ];
    expect(entrySubtitle(ent({ id: "f", kind: "files", files, total_size: 1536 }))).toBe(
      "2 个文件 · 1.5 KB",
    );
  });

  it("截断文件条目:追加(已收录 X/共 Y)(X=files.length,Y=truncated_total)", () => {
    const files = Array.from({ length: 64 }, (_, i) => ({ name: `f${i}.txt`, size: 1 }));
    expect(
      entrySubtitle(ent({ id: "f", kind: "files", files, total_size: 1048576, truncated_total: 100 })),
    ).toBe("64 个文件 · 1.0 MB(已收录 64/共 100)");
  });
});

describe("kindText(叠缝小字 kind 词,zh 单源)", () => {
  it("text→文字 / files→文件", () => {
    expect(kindText("text")).toBe("文字");
    expect(kindText("files")).toBe("文件");
  });
});

describe("filterEntries(kind 闸 + q 子串,镜像 daemon clipboard_filter_entries)", () => {
  const t1 = ent({ id: "t1", kind: "text", text: "Hello World" });
  const t2 = ent({ id: "t2", kind: "text", text: "会议纪要:周五评审" });
  const f1 = ent({
    id: "f1",
    kind: "files",
    files: [
      { name: "Report.PDF", size: 1 },
      { name: "b.png", size: 2 },
    ],
    total_size: 3,
  });
  const f2 = ent({ id: "f2", kind: "files", files: [{ name: "会议纪要.txt", size: 5 }], total_size: 5 });
  const all = [t1, f1, t2, f2];

  it("三态:all 全保序 / text 只文字 / files 只文件;返回新数组不改入参", () => {
    expect(filterEntries(all, "all", "").map((e) => e.id)).toEqual(["t1", "f1", "t2", "f2"]);
    expect(filterEntries(all, "text", "").map((e) => e.id)).toEqual(["t1", "t2"]);
    expect(filterEntries(all, "files", "").map((e) => e.id)).toEqual(["f1", "f2"]);
    const out = filterEntries(all, "text", "");
    expect(out).not.toBe(all);
    expect(all).toHaveLength(4); // 纯函数:入参不动
  });

  it("q 命中:text 对内容、files 对任一文件名;空白 q 按字面子串(不 trim,daemon 同语义)", () => {
    expect(filterEntries(all, "all", "hello").map((e) => e.id)).toEqual(["t1"]);
    expect(filterEntries(all, "all", "纪要").map((e) => e.id)).toEqual(["t2", "f2"]); // 内容+文件名双臂
    expect(filterEntries(all, "all", "report.pdf").map((e) => e.id)).toEqual(["f1"]);
    expect(filterEntries(all, "all", "不存在").map((e) => e.id)).toEqual([]);
    expect(filterEntries(all, "all", " ").map((e) => e.id)).toEqual(["t1"]); // "Hello World" 含字面空格
  });

  it("大小写不敏感(needle 与被搜面双向下)", () => {
    expect(filterEntries(all, "all", "HELLO").map((e) => e.id)).toEqual(["t1"]);
    expect(filterEntries(all, "all", "REPORT").map((e) => e.id)).toEqual(["f1"]);
  });

  it("双闸取交:kind 闸先行,q 后行", () => {
    expect(filterEntries(all, "text", "纪要").map((e) => e.id)).toEqual(["t2"]);
    expect(filterEntries(all, "files", "纪要").map((e) => e.id)).toEqual(["f2"]);
    expect(filterEntries(all, "files", "hello")).toEqual([]);
  });

  it("空输入 → 空数组", () => {
    expect(filterEntries([], "all", "x")).toEqual([]);
  });
});

describe("groupByDay(本地日历日分组:今天/昨天/YYYY-MM-DD)", () => {
  const now = localMs(2026, 12, 5, 12, 0, 0);
  const eToday = ent({ id: "d1", kind: "text", last_copied_ms: localMs(2026, 12, 5, 9, 30, 0) });
  const eToday2 = ent({ id: "d2", kind: "text", last_copied_ms: localMs(2026, 12, 5, 8, 0, 0) });
  const eYest = ent({ id: "d3", kind: "text", last_copied_ms: localMs(2026, 12, 4, 23, 50, 0) });
  const eOld = ent({ id: "d4", kind: "text", last_copied_ms: localMs(2026, 11, 30, 10, 0, 0) });

  it("三组:今天/昨天/更早;组间日历日倒序(今天在前),乱序入参不影响", () => {
    const g = groupByDay([eOld, eYest, eToday, eToday2], now);
    expect(g.map((x) => x.label)).toEqual(["今天", "昨天", "2026-11-30"]);
    expect(g[0].entries.map((e) => e.id)).toEqual(["d1", "d2"]); // 组内序保持
    expect(g[1].entries.map((e) => e.id)).toEqual(["d3"]);
    expect(g[2].entries.map((e) => e.id)).toEqual(["d4"]);
  });

  it("跨午夜边界:now 刚过午夜,昨日深夜仍归昨天组(now-24h 日历日,relTime 同炉)", () => {
    const now2 = localMs(2026, 12, 5, 0, 30, 0);
    const late = ent({ id: "n1", kind: "text", last_copied_ms: localMs(2026, 12, 4, 23, 59, 0) });
    const early = ent({ id: "n2", kind: "text", last_copied_ms: localMs(2026, 12, 5, 0, 10, 0) });
    const g = groupByDay([late, early], now2);
    expect(g.map((x) => x.label)).toEqual(["今天", "昨天"]);
    expect(g[0].entries.map((e) => e.id)).toEqual(["n2"]);
    expect(g[1].entries.map((e) => e.id)).toEqual(["n1"]);
  });

  it("与 relTime 的关系:分组按日历日,relTime 时长档(<24h)不影响归属", () => {
    // 23:30 复制,次日 09:00 看:relTime 是「9 小时前」,分组仍归昨天
    const now2 = localMs(2026, 12, 5, 9, 0, 0);
    const late = ent({ id: "n3", kind: "text", last_copied_ms: localMs(2026, 12, 4, 23, 30, 0) });
    expect(groupByDay([late], now2).map((x) => x.label)).toEqual(["昨天"]);
    expect(relTime(late.last_copied_ms, now2)).toBe("9 小时前");
  });

  it("空组省略:只有两天的条目 → 两组", () => {
    const g = groupByDay([eOld, eToday], now);
    expect(g.map((x) => x.label)).toEqual(["今天", "2026-11-30"]);
  });

  it("空输入 → 空数组;纯函数不改入参", () => {
    expect(groupByDay([], now)).toEqual([]);
    const input = [eToday, eYest];
    groupByDay(input, now);
    expect(input.map((e) => e.id)).toEqual(["d1", "d3"]);
  });

  it("同日多条全落同组,组内序保持(不重排)", () => {
    const a = ent({ id: "z", kind: "text", last_copied_ms: localMs(2026, 12, 4, 8, 0, 0) });
    const b = ent({ id: "a", kind: "text", last_copied_ms: localMs(2026, 12, 4, 20, 0, 0) });
    const c = ent({ id: "m", kind: "text", last_copied_ms: localMs(2026, 12, 4, 12, 0, 0) });
    const g = groupByDay([a, b, c], now); // 故意乱序入参
    expect(g).toHaveLength(1);
    expect(g[0].label).toBe("昨天");
    expect(g[0].entries.map((e) => e.id)).toEqual(["z", "a", "m"]);
  });
});

describe("mergeIncoming(增量合并:新条前置/既有原位更新/缺席保序;Task 14)", () => {
  const old1 = ent({ id: "o1", kind: "text", last_copied_ms: 100, chars: 3 });
  const old2 = ent({ id: "o2", kind: "text", last_copied_ms: 200, chars: 4 });
  const old3 = ent({ id: "o3", kind: "text", last_copied_ms: 300, chars: 5 });

  it("新条前置:不在旧表的 id 按入流序补在最前", () => {
    const n1 = ent({ id: "n1", kind: "text", last_copied_ms: 400 });
    const n2 = ent({ id: "n2", kind: "text", last_copied_ms: 500 });
    const out = mergeIncoming([old1, old2, old3], [n1, n2]);
    expect(out.map((e) => e.id)).toEqual(["n1", "n2", "o1", "o2", "o3"]);
  });

  it("既有条原位更新:位置不动,字段整体换成入流版", () => {
    const upd2 = ent({ id: "o2", kind: "text", last_copied_ms: 999, chars: 42, last_device: "pc-b" });
    const out = mergeIncoming([old1, old2, old3], [upd2]);
    expect(out.map((e) => e.id)).toEqual(["o1", "o2", "o3"]); // 次序不动
    expect(out[1].chars).toBe(42); // 字段已换
    expect(out[1].last_copied_ms).toBe(999);
    expect(out[1].last_device).toBe("pc-b");
    expect(out[1]).toBe(upd2); // 整对象置换(引用即入流条)
  });

  it("入流缺席的旧条保序不动;混合批(新+更+缺席)一次到位", () => {
    const n1 = ent({ id: "n1", kind: "text", last_copied_ms: 400 });
    const upd3 = ent({ id: "o3", kind: "text", last_copied_ms: 888, chars: 9 });
    const out = mergeIncoming([old1, old2, old3], [n1, upd3]);
    expect(out.map((e) => e.id)).toEqual(["n1", "o1", "o2", "o3"]);
    expect(out[3].chars).toBe(9);
  });

  it("纯函数:两入参数组与旧条对象都不被改写,返回新数组", () => {
    const olds = [old1, old2];
    const inc = [ent({ id: "n1", kind: "text" }), ent({ id: "o1", kind: "text", chars: 77 })];
    const out = mergeIncoming(olds, inc);
    expect(out).not.toBe(olds);
    expect(olds.map((e) => e.id)).toEqual(["o1", "o2"]); // 旧表不动
    expect(old1.chars).toBe(3); // 旧条对象不被覆写(原位更新=换引用)
    expect(inc.map((e) => e.id)).toEqual(["n1", "o1"]); // 入流不动
  });

  it("空入流:旧表原样复制(次序与引用保持)", () => {
    const olds = [old1, old2];
    const out = mergeIncoming(olds, []);
    expect(out.map((e) => e.id)).toEqual(["o1", "o2"]);
    expect(out[0]).toBe(old1);
    expect(out).not.toBe(olds);
  });

  it("空旧表:入流序直出(首拉为空表的冷启面)", () => {
    const n1 = ent({ id: "n1", kind: "text" });
    const n2 = ent({ id: "n2", kind: "text" });
    const out = mergeIncoming([], [n1, n2]);
    expect(out.map((e) => e.id)).toEqual(["n1", "n2"]);
  });

  it("双侧皆空 → 空数组", () => {
    expect(mergeIncoming([], [])).toEqual([]);
  });

  it("入流内重复 id:去重只前置一次(位置取首见,字段末见胜)", () => {
    const dupA = ent({ id: "n1", kind: "text", chars: 1 });
    const dupB = ent({ id: "n1", kind: "text", chars: 2 });
    const n2 = ent({ id: "n2", kind: "text", chars: 3 });
    const out = mergeIncoming([], [dupA, n2, dupB]);
    expect(out.map((e) => e.id)).toEqual(["n1", "n2"]); // 前置一次
    expect(out[0].chars).toBe(2); // 末见胜
  });
});
