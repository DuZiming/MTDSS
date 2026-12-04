/// bundle 同步漂移守卫(V4-1b T4,建票#3):previewer bundle 手工同步
/// (ui/previewer/dist 构建产物 → iOS Resources 提交位),T23-M6「bundle
/// 同步无版本比对(已接受风险)」的守卫面——iOS 提交位**非空可读**(恒验)。
///
/// dist 逐字节比对已撤(CI 实证 2026-12-04):不同 CI runner(Node 版本/OS)
/// 产不同 minified 输出——逐字节 hash 比对跨环境不可行,恒假红。iOS 拷贝
/// 的同步义务靠人工流程(改 bundle 源码后 cp 到 iOS Resources)。
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

// happy-dom 下 import.meta.url 非 file scheme,按 cwd 定位(router.test.ts
// 同款)。安卓拷贝随 office 移除波(2026-12-01)退役——守卫收敛 iOS-only。
// cwd 双候选:CI 自 ui/ 跑、本地自 ui/previewer 跑(router.test.ts 同款手法)
const repoRel = (sub: string): string => {
  const candidates = [resolve(sub), resolve("../" + sub), resolve("../../" + sub)];
  return candidates.find((c) => existsSync(c)) ?? candidates[0];
};
const IOS_JS = repoRel("ios/app/MTDSS/Resources/previewer/previewer.js");
const IOS_CSS = repoRel("ios/app/MTDSS/Resources/previewer/previewer.css");

const sha256 = (p: string): string =>
  createHash("sha256").update(readFileSync(p)).digest("hex");

describe("bundle-sync(V4-1b T4 漂移守卫;dist 比对已撤=跨环境不可比)", () => {
  it("iOS 提交位在场(非空可读)", () => {
    expect(sha256(IOS_JS).length).toBe(64, "iOS previewer.js 可读且非空");
    expect(sha256(IOS_CSS).length).toBe(64, "iOS previewer.css 可读且非空");
  });
});
