# Task 2 报告:条目模型与常量(model.rs)

**Status: DONE_WITH_CONCERNS**(两处超 brief 的必要处置,见「偏差与关切」)

## 实现内容

- `crates/daemon/src/clipboard/mod.rs`(新建):模块文档 + `pub(crate) mod model` + `pub(crate) use` 汇出面(4 类型/4 函数/10 常量)。
- `crates/daemon/src/clipboard/model.rs`(新建):
  - 类型(全部 `#[serde(default, rename_all = "camelCase")]`,沿 TaskRec 先例):`ClipFile`、`ClipEntry`、`ThumbRef`、`ClipTomb`,字段与 brief 逐一对齐。
  - id 哈希:`text_entry_id` = sha256(text UTF-8) hex;`files_entry_id` = sha256(设备长前缀 + 逐文件(path 长前缀 + path + size + mtime) 拼接) hex——不含 name(严格按 brief「device+有序 path+size+mtime」);长前缀防跨字段边界歧义。稳定、确定、与 last_device/last_copied_ms 无关。
  - proto 转换(控制器裁决形态,见下):`to_proto(&ClipEntry, thumb_jpegs: &[Vec<u8>])`、`from_proto(proto::ClipboardEntry, thumb_refs: Vec<ThumbRef>)`;`ClipFile`/`ClipTomb` 走 `From` 纯映射(无 thumbs 歧义)。model 层零 IO。
  - 10 个常量逐值按 brief。
- `crates/daemon/src/lib.rs`:`mod clipboard;` 注册(带 V4-2 注释)。
- **`crates/daemon/src/ctrl.rs`(+12 行,计划外必要)**:分支在 HEAD 处本就编译不过——Task 1 落的 proto 变体使 ctrl.rs 两处穷尽 match(guard_local_paths 与 handle_ctrl_request)缺 Clipboard* 臂(E0004)。沿同文件「预览组未接线占位」先例补臂:守卫面 Clipboard* 无本机路径 → `Ok(())` 直通;分画面 → `INTERNAL("剪切板同步未接线")` 占位(真变体仍列出,穷尽性与「未接线即显形」双保留,Task 3 接线时置换)。不改任何既有行为。

## proto 转换裁决落实(控制器 resolution)

brief Interfaces 写 `impl From<ClipEntry> for proto::ClipboardEntry` 与反向;按控制器裁决改为具名函数 `to_proto`/`from_proto`,thumbs 走参数面(线上=调用方读出的 JPEG 字节,本地=调用方落 blob 后的 ThumbRef 引用),model 保持纯函数,Task 3 store 供给两侧。已记入本报告,代码模块注释同步写明。

## TDD 证据

- **RED**:`cargo test -p mtdss-daemon --lib clipboard::model` → `proto_conversions_roundtrip ... FAILED`,panic at model.rs:143 "not yet implemented"(todo!() 占位);3 通过(id/serde 部分先行实现——数据+哈希一次成形,RED 只覆盖转换面)。原始编译 RED 更早:E0004(ctrl.rs 缺臂)先于本次修复显形,证明分支 HEAD 不可编译。
- **GREEN**:同命令 → `test result: ok. 5 passed; 0 failed`(5 = id 稳定/文件 id 与置顶无关/serde 往返+缺字段/常量值面钉死/proto 转换往返)。
- `cargo test -p mtdss-proto` → 10 passed。
- `cargo clippy -p mtdss-daemon --all-targets -- -D warnings` → 干净(CI 同口径;曾抓出 doc list 续行一处,已修)。

## 自检结论

- brief 全部类型/常量/函数齐备且名字逐字一致;serde camelCase+容器级 default;id 稳定且忽略置顶字段(有测试钉死);中文注释沿 house 风格(重理由)。
- 测试补强:常量逐值断言(constants_match_spec,防后续任务静默挪值);文件 id 加了顺序敏感性断言(两文件倒序必换 id)。

## 偏差与关切

1. **ctrl.rs 越 brief 修改(+12 行)**:不修则分支不可编译、本任务测试无法跑。占位语义(INTERNAL 未接线)与预览组先例一致,行为面无既有变更;提请评审确认归属(或并入 Task 3 接线票)。
2. **模块级 `#![allow(dead_code, unused_imports)]`(mod.rs)**:T2 只落模型,消费面归 Task 3+;接线前生产构建全是 dead code,且 dead 项不为其 impl 消费兜底,逐项 allow 需 20+ 处且级联易漏,故模块级豁免+注释留因+承诺 Task 3 摘除。仓库无此先例(逐项 cfg_attr 为主),是本任务唯一风格偏离。
3. RED 阶段 id/serde 测试已绿(todo!() 只在转换函数):数据+哈希与转换分两步落,转换面严格 RED→GREEN;前者的性质是纯声明,编译即证。

## 文件清单

- 新建:`crates/daemon/src/clipboard/mod.rs`、`crates/daemon/src/clipboard/model.rs`
- 修改:`crates/daemon/src/lib.rs`(+3)、`crates/daemon/src/ctrl.rs`(+12)
