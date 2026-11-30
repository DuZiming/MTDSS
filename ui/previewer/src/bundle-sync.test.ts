/// bundle 同步漂移守卫(V4-1b T4,建票#3):previewer bundle 三份手工
/// 同步(ui/previewer/dist 构建产物 → android assets 提交位 → iOS
/// Resources 提交位),T23-M6「bundle 同步无版本比对(已接受风险)」的
/// 守卫面——两提交位**逐字节 hash 相等**(恒验);dist 在场时三份全等
/// (CI ui job 先 `npm run build:previewer` 再 vitest,恒真;本地无
/// dist 跳过该臂)。
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

// happy-dom 下 import.meta.url 非 file scheme,按 cwd 定位(router.test.ts
// 同款;vitest cwd = ui/previewer → 上两级 = 仓根)。
const ANDROID_JS = resolve("../../android/app/src/main/assets/previewer/previewer.js");
const ANDROID_CSS = resolve("../../android/app/src/main/assets/previewer/previewer.css");
const IOS_JS = resolve("../../ios/app/MTDSS/Resources/previewer/previewer.js");
const IOS_CSS = resolve("../../ios/app/MTDSS/Resources/previewer/previewer.css");
const DIST_JS = resolve("dist/previewer.js");
const DIST_CSS = resolve("dist/previewer.css");

const sha256 = (p: string): string =>
  createHash("sha256").update(readFileSync(p)).digest("hex");

describe("bundle-sync(V4-1b T4 漂移守卫)", () => {
  it("android/ios 两提交位逐字节一致(js+css)", () => {
    expect(sha256(ANDROID_JS)).toBe(sha256(IOS_JS), "previewer.js 漂移");
    expect(sha256(ANDROID_CSS)).toBe(sha256(IOS_CSS), "previewer.css 漂移");
  });

  it("dist 在场时三份全等(构建后同步义务)", () => {
    if (!existsSync(DIST_JS) || !existsSync(DIST_CSS)) {
      return; // 本地无构建产物 = 跳 dist 臂(CI 恒在场)
    }
    expect(sha256(DIST_JS)).toBe(sha256(ANDROID_JS), "dist js 与提交位漂移");
    expect(sha256(DIST_CSS)).toBe(sha256(ANDROID_CSS), "dist css 与提交位漂移");
  });
});
