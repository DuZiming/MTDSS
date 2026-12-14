# Task 16 报告:全量回归收口

日期:2026-12-05 | 分支:v4p2(worktree)| 起点:8be9f2e(15 任务全落)| 本地工具链 rustc/clippy 1.99.1

## 结论

全绿收官。工作区全套件一次通过(**零 flake 触发,零隔离重跑**);clippy 6 条本波新增警告全修 +
3 条存量顺手清;fmt/cross-gate 判定如题;docs §F1 一行措辞落地。共 2 个 commit。

## Commits

1. **925b0ce** `docs(v4p2): smoke §F1 可见性措辞——未聚焦但可见 30s 上限,最小化恢复时收敛`
   - docs/smoke-v4p2.md §F1(T15 评审携带项):
     - 标题头「(30s 上界)」→「(可见窗口 30s 上限;最小化恢复时收敛)」
     - 步骤②「后台/前台皆可」→「**未聚焦但可见**(不被最小化/隐藏即可)」+ 新增最小化/
       隐藏分支说明(30s 节拍不翻,不可见不计数,收敛顺延到 ③ 恢复时)
     - 预期②补「**可见**时」限定;③扩「焦点回归/最小化还原即时收敛」
     - 与 T15 实现(visibilitychange→立即翻、30s tick 查 visibilityState)逐面核对一致
2. **9e4140f** `fix(v4p2): 回归收口——clippy 6 新增全修+存量 9 顺手清`
   - crates/daemon/src/{api.rs, clipboard/capture.rs, clipboard/merge.rs, clipboard/store.rs}(4 files,+18/-15)

## Step 1:Rust 全工作区(cargo test --workspace --no-fail-fast)

**EXIT=0,一次通过。** 85 个测试二进制 + doc-tests,**1049 passed / 0 failed**。
**flake 记录:本波已知的全部 flake 族(login/contract_golden_frames_match、preview timing
trio、daemon_e2e slow-transfer、jobs timing)整轮无一触发**——无任何隔离重跑发生。
逐 crate(passed):

- mtdss-core:lib 7 + 20 个集成测试文件(ctrl 12/dual_endpoint 1/e2e 1/envelope 10/fs 24/
  identity 5/intake 12/manifest 19/punch 4/quic_pinning 3/relay_sock 4/signaling_client 17/
  stun_client 6/transfer 13/transfer_mux 3/transfer_v2 24/transport_tuning 2)= **185**
- mtdss-daemon:lib 单测 **418** + clipboard_api_e2e 10/clipboard_render 1/clipboard_serve 1/
  clipboard_sync 3/contract_golden 1/ctrl_e2e 31/daemon_basic 7/daemon_e2e 34/flow_unit 7/
  jobs_e2e 23/login 6/login_v3p1 10/online 4/ops_unit 7/relay_e2e 18/tray_logic 14/
  update_e2e 12/v3p1_e2e 3 = **590**;inbox_layout/inbox_staging/photo_serve/rendition/
  seek_source/serve/thumb_bridge/upload_bridge 8 个二进制=0 测试(cfg 门空壳,ok 0/0)
- mtdss-ipc:lib 4 + ipc 12 = **16**;proto:proto_roundtrip **10**
- mtdss-cli:lib 31 + ipc_cli 36 = **67**;mtdss-sign:sign_cli **5**;ios-bridge:lib **4**
- signaling:lib 23 + admin 12/admin_cli 6/approval 18/auth 13/data_kv 6/devices 6/
  mail_throttle 17/plain 5/qr 11/quota 14/relay 21/tls 5/ws 11 = **168**;stun:lib 1 + stun 5 = **6**

进程活体核查:ctrl_e2e/daemon_e2e 慢传输族期间多次 >60s「running」提示均正常收敛
(preview_read_range_segments_and_bulk_independence 60s+ 后 ok;peer_daemon_killed/
reinitiate 族各数分钟 ok)——慢而非败。

## Step 2:UI

- `npm test`:**821/821**(69 文件)✓(72s)
- `npm run build`(vite+tsc):✓(EXIT=0;chunk 大小警告=既有;previewer dist 已在)

## Step 3:静态

### clippy(--workspace --all-targets,隔离 target-clippy 目录跑,EXIT=0)

| 警告 | 位置 | 判定 | 处置 |
|---|---|---|---|
| doc_lazy_continuation ×8 | store.rs:11-18 | 存量(台账 9 条之内) | 顺手修:模块注「写面」段重排换行(行首 `+ mpsc` 被 markdown 当 list marker,后续 8 行成 lazy continuation;重排后无行首 list 字符) |
| ptr_arg(&mut Vec→&mut[_])×1 | store.rs:540 canonicalize_files | 存量(台账 9 条之内) | 顺手修:签名 `&mut Vec<ClipFile>`→`&mut [ClipFile]`(私有 fn,两处调用 `&mut e.files` 自动 coerce) |
| cloned_ref_to_slice_refs ×3 | capture.rs:425 + merge.rs:326(×2) | **本波新增**(capture/merge 均本波新建文件) | 修:`std::slice::from_ref(&x)` 替 `&[x.clone()]`(测试面);merge 侧加 `use std::slice::from_ref;` |
| inconsistent_digit_grouping ×2 | capture.rs:311 | **本波新增** | 修:`73856_093`→`73_856_093`、`19349_663`→`19_349_663` |
| unused import `Path` ×1 | api.rs:57 | **本波新增**(merge-base 无此 import 行;本波加 `{Path, PathBuf}` 只用到 PathBuf,Path 全文仅全限定名用法) | 修:改 `use std::path::PathBuf;` |

修后复核:`cargo clippy -p mtdss-daemon --all-targets`(同隔离 target)→ **0 warning 0 error**。
台账口径「~9 条存量(本地工具链较新)」对上:8 doc-list + 1 ptr_arg 全数在册,无一多无一少。
CI 口径(ci.yml:33 `cargo clippy --workspace --all-targets -- -D warnings`):本地工具链
1.99.1 比 T4 时更老 lint 更严——3 条 cloned_ref_to_slice_refs/2 条 digit/1 条 unused 若不修,
新工具链 CI 会红;修完后本地全零,CI 面无险。

### fmt --check

**repo 级既有漂移,非本波引入,未动(守「禁 cargo fmt」纪律)。** 证据:漂移文件清单 ~140 个,
覆盖本波从未触及的 crates/cli、crates/core、server/signaling、crates/ipc 等(与 main 逐字节
相同的文件也漂移,如 crates/cli/src/client.rs 的 `CliError { .. }` 单行结构体被新版 rustfmt
要求展开)= 本地 rustfmt 1.99 与仓库既有格式的**全仓工具链风格差**,非本波产物。本波只新增
6 处代码改动,均为 rustfmt 规范形(短 import/宽度内单行/from_ref;store 重排为 doc 注释,
rustfmt 默认不重排注释)——无新增漂移行。

## Step 4:跨平台闸(cargo tree -p mtdss-daemon --target aarch64-linux-android)

**运行面零命中,判定 PASS。** 裸 `grep -i windows` 有 2 处命中,逐一溯源:

- `windows-sys v0.61.2` 全部经 **build-dependency**(宿主侧构建脚本)边进入:
  prost-build(→tempfile)与 jni(→walkdir/winapi-util)——两者皆本波之前既有,本波
  Cargo.toml 新增仅 prost(既有传递依赖转正式)/image(jpeg 特性)/windows crate 特性位
  (后者在 windows-only target 段),零新增 build-dep。
- `--edges normal,dev`(排除 build 边,即真正链进 android 二进制的面):**grep windows = 0**。

注:任务指令给的裸 grep 预期「零命中」未区分 build-dep 宿主边;按闸的本意(android 链接面
不含 windows crate)以 `--edges normal,dev` 计,零命中,PASS。cargo check for
android/ios targets:env-blocked(aws-lc-sys NDK),沿前任务口径记 **CI-authoritative**。

## Step 5:docs 一行(见 Commit 1)

## Step 6:fix 落盘

- clippy 六处改动(api.rs/capture.rs ×2/merge.rs ×2/store.rs ×2)= Commit 2。
- **fix 后 targeted 复跑**(改动仅 mtdss-daemon 5 文件,均为 warning-only:删 unused import/
  数字下划线/测试面 from_ref/私有签名 coerce/注释重排,运行时语义零变):见下「fix 后复跑」。

### fix 后复跑(cargo test -p mtdss-daemon --lib + clipboard×4 e2e + contract_golden + login)

**全绿 EXIT=0**:lib 单测 **418/418**(26.3s)+ clipboard_api_e2e 10 + clipboard_render 1 +
clipboard_serve 1 + clipboard_sync 3 + contract_golden 1 + login 6 = **440 passed / 0 failed**。
修复代码在链,语义零变得到测试面复核。

终态:HEAD = **9e4140f**(8be9f2e → 925b0ce docs → 9e4140f fix);工作树净(仅余 T15 已录的
pdf-worker-vendor.mjs 空 diff,现场原样);target-clippy 隔离构建目录已清。

## 关注点/遗留

- 8 个 daemon e2e 空壳二进制(inbox/photo/rendition/seek/serve/thumb/upload bridge)本机
  0 测试(cfg 门),沿既有形态,非本波产物。
- fmt 全仓漂移:本地工具链风格差;若未来 CI/其他协作者 rustfmt 版本对齐,会有一次性大
  重排决策点——建议留档给控制器(非本波义务)。
- `ui/previewer/src/pdf-worker-vendor.mjs` 的先于本任务的空 diff 未触碰(T15 报告已录,
  现场原样)。
- 本报告写就时 task-16-brief.md 文件尚未生成;按控制器消息中的步骤清单执行,已逐条覆盖。

## 自查清单

- [x] cargo test --workspace 全绿(1049/0,EXIT=0,零 flake 重跑)
- [x] npm test 821/821 + npm run build 绿
- [x] clippy:6 新增全修 + 存量 9 顺手清,复跑零警告
- [x] fmt --check 判定为全仓既有漂移,未跑 fmt,未新增漂移
- [x] cross-gate:android 运行面零 windows(crate),build-dep 宿主边已溯源放行;NDK check 记 CI-authoritative
- [x] docs §F1 措辞(未聚焦但可见 vs 最小化恢复)落地并与 T15 实现核对一致
- [x] 不 push、不开 PR(控制器收尾)
