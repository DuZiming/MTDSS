# Task 10 Report: 延迟渲染拉取链(WM_RENDERFORMAT→下载→HDROP)

**Status: DONE** — commit `801cb69`(v4p2,单提交 7 文件 +1060/−37,含 TDD 红绿证据;brief 允许的"one if cleaner"形态——拉取链与 note_copy 臂经 e2e 相互咬合,拆开提交两端都不可测)

## 交付面

- `crates/daemon/src/clipboard/render.rs`(新,~410 行):窗口无关渲染核心——`RenderPlan`(Local/Pull/Fail)、`render_plan` 决策纯函数、`cache_hit` 缓存快路径纯函数、`build_hdrop_bytes` CF_HDROP 字节装配纯函数(手铺 DROPFILES 20 字节头 + 双 NUL 宽表,**全平台编译**)、`execute_pull` 计划执行 async(Local 存在性过滤 / Pull 缓存快路径 + start_download + `RENDER_WATCHDOG=10min` 包 `jobs().wait`,超时尽力 cancel 作业);内联测试 6 个(决策三臂矩阵 / cache_hit 全量判定 / HDROP 布局钉面 / **build→clipwin::parse_hdrop_wide 往返**(cfg(windows),含 `size_of::<DROPFILES>()==20` 对拍))
- `crates/daemon/src/clipwin.rs`:WM_RENDERFORMAT/WM_RENDERALLFORMATS 臂换真体——`render_deferred_files`(槽定位→store 条目→render_plan→**`ctx.rt.block_on` 桥接 daemon 运行时驱动 execute_pull**,catch_unwind 吞执行面 panic)→ `set_hdrop_on_clipboard`(GMEM_MOVEABLE 装配投递;**open_first 纪律**:RENDERFORMAT 剪贴板已隐式打开不得再 Open(MSDN remarks),RENDERALLFORMATS 须自行 Open/Close 配对);失败臂恒空 HDROP + `notify_one("超级剪切板","粘贴拉取失败:<原因>")`,恒回 0(win32 约定);**槽不消费**(重渲染经缓存快路径幂等)
- `crates/daemon/src/api.rs`:`clipboard.note_copy {device, paths} → {ok:true}` 第八臂——本机源 `build_files_entry`(存在性过滤+本机缩略图,剔空→ERR_BUSINESS);远端源 `remote_thumbs` 尽力拉缩略图(离线=空表合法降级)+ 合成 meta(size/mtime=0「不可得」口径)走 `build_files_entry_with_thumbs`;**origin_device=device(路径坐标系,spec §1#10)、last_device=本机**(复制动作发生地,confirm 臂同口径;id 不含 last_*,同集合跨端折叠仍单条);入库+变更三连+`SetDeferredFiles` 挂壳
- `crates/daemon/src/clipboard/capture.rs`:**T8 评审携带修复落地**——`remote_thumbs` 改走 `pick_thumb_paths`(图片类扩展名过滤后再取前 4,与本机臂同一来源同语义;此前无过滤直取前 4,非图路径占满名额)
- `crates/daemon/src/clipboard/mod.rs`:`render` 模块挂入 + 三面 re-export;`capture` 的 `#[allow(dead_code)]` **豁免摘除**(T9 build_* + T10 remote_thumbs/核心全部接线,模块注同步)
- `crates/daemon/tests/clipboard_render_e2e.rs`(新):双 daemon(spawn_test_server 同 sync_e2e 模板)单用例顺序演进五面

## 文件清单偏差(需评审知悉)

任务钉「Nothing else」五文件,**实际另动 lib.rs 增一个 doc(hidden) 测试缝**:`Daemon::clipboard_render_execute(&self, entry_id)`——e2e 集成测试是独立 crate,`execute_pull`/`render_plan` 是 pub(crate) 不出 lib,直驱缝是既有先例的唯一通道(clipboard_ctrl/preview_read_range/clipboard_upsert_* 等十余个同款先例);「PLAN+拉取逻辑不经消息窗可测」的钉死形态由本缝成立(泵臂与 e2e 同体)。render.rs 的 `CLIP_CACHE_DIRNAME` 与 store.rs 私有 `CLIP_CACHE_DIR` 是同一目录的两处拼写(文件清单钉死不改 store.rs,两处注释互指的字面量同步纪律,已入模块注)。

## 关键裁定与偏差(需评审知悉)

1. **绑定形态(控制器 pinned)**:渲染同步在泵线程,异步经 `PumpCtx.rt`(T9 已捕获的 daemon 主运行时句柄——多线程运行时句柄可自外部 std 线程 block_on)桥接;看门狗 `timeout(RENDER_WATCHDOG)` **住在 execute_pull 的 Pull 臂内**(包 jobs wait,超时尽力 `jobs().cancel` 不留僵尸下载)而非 clipwin 侧 block_on 外再包一层——单点收口,泵臂/lib 缝两个调用方同得 10 分钟上界(泵臂最坏 10 分钟解锁 ✓)。运行时收尾瞬窗的 timer panic 由泵臂 catch_unwind 吞掉转空表+toast(notify_changed 同款纪律)。
2. **Local 臂存在性语义(brief 两案)**:取「filter + 全缺 Fail」——交出的 HDROP 全部指向在场文件,不产 Explorer 点开报缺失的表项;部分缺照交在场子集(残缺可见性归 store 文件表)。`render_plan` 决策面不碰盘(纯函数),过滤在 `execute_pull` Local 臂(执行面职责)。
3. **失败臂渲染空 HDROP(合法空表 = 头 + 双 NUL)**而非不 Set:return 0 不 Set 会被系统删格式,空表 Set 后对端粘贴得零文件、不炸不挂——brief「set empty HDROP + return 0」逐字落地;槽空(无壳在途)静默空表不 toast(无用户动作在途,条目缺席才 toast「条目已不在」)。
4. **WM_RENDERFORMAT 回 0**:win32 约定「处理即回 0」,成败以 SetClipboardData 是否发生为准(系统据此保留/删除格式)——成功也回 0,与 brief「Return 0」一致。
5. **note_copy 远端源合成 meta**:size/mtime 恒 0(远端无 stat 面,「不可得」proto 口径,与 remote_thumbs 的 0 值稳定键同源);total_size 随之为 0,拉取坐标以 path 为准——brief 钉死走 build_files_entry_with_thumbs,不追加 ctrl stat 往返。
6. **note_copy last_device=本机**(brief 未钉,查证后裁量):confirm 臂先例「last=复制动作发生者」;origin 保持坐标系设备不动。id 不含 last_*,A 自己捕获同集合 → 同 id 折叠单条,max-wins 记「谁最近复制」,语义自洽。
7. **e2e 直驱断言快路径**:④重贴以 `transfer.list` 上 clip-cache 落点 download 卡计数不变为「零新下载作业」铁证(比 byte-equal 更强的行为面);③幽灵设备走 ctrl 离线预检快错(<2s,「设备离线」文案进 Err)。
8. **HDROP 往返测试住 render.rs 内联**(brief 说 e2e 做 ⑤,但 `parse_hdrop_wide` 是 pub(crate) 不出 lib,集成测试无消费面——查证可见性后归位 crate 内缝,e2e 文件注说明此裁定,不重复该面)。

## TDD 证据

- **红**:`cargo test -p mtdss-daemon --lib clipboard::render` → **6 failed**(todo!() 阶段:决策三臂/cache_hit/布局/往返全红)
- **绿**:同命令 → **6 passed**(含空表双 NUL 规范形修正一轮)
- **lib 全量**:`cargo test -p mtdss-daemon --lib` ✅ **418/418**(412 既有 + 6 新)
- **clipboard e2e 家族**:clipboard_api_e2e **10/10**、clipboard_serve_e2e **1/1**、clipboard_sync_e2e **3/3**、clipboard_render_e2e **1/1**(新,13s)
- **全量**:`cargo test -p mtdss-daemon --no-fail-fast` → 见文末「全量记录」
- **clippy**:`cargo clippy -p mtdss-daemon --all-targets -- -D warnings` → 本任务五文件 + render.rs/e2e **零新告警**(修掉一处自己的 doc_lazy_continuation;store.rs/merge.rs/capture.rs 既有 lint 为 T9 报告已录的历史面,本机 clippy 1.99 触发,未触碰)
- **e2e 迭代记录**:红→绿途中修两处**测试侧**错:①CJK path 码点序期望写反(报 U+62A5 < 数 U+6570);④基线取点(③幽灵拉取的失败卡也在 clip-cache 计数面,基线移到③后)——实现侧零改动

## 自审清单(控制器问句逐条)

- HDROP builder 往返对解析器?✅ 内联 cfg(windows) 测试 build→parse_hdrop_wide 三形态(多路径 CJK+空格/单路径/空表),另 `size_of::<DROPFILES>()==20` 对拍钉手铺头
- DROPFILES offset/wide 字段正确?✅ pFiles=20(自置)、fWide=1、pt/fNC 零、u16 偶对齐(20 偶)、空表双 NUL 规范形
- block_on+看门狗泵 10 分钟解锁?✅ timeout 在 execute_pull 内包 wait,超时 cancel 作业后返回 Err
- 失败路径恒 notify+空 HDROP+回 0、泵线程不 panic?✅ 五臂(槽空/条目缺席/Fail/执行 Err/超时/panic)全空表收口,catch_unwind 兜执行面
- 幂等重贴无半拉假阳性?✅ cache_hit **全量判定**(缺一/目录/stat 失败即不命中照走重拉);done 后再全量复核
- note_copy origin_device 钉坐标系?✅(本机/远端两臂 origin=device;last=本机见裁定 6);空结果 ERR_BUSINESS?✅(本机臂剔空;远端臂恒成条但 paths 非空由 need_str_array 保证)
- 全部绿?✅(见 TDD 证据;全量见下)

## 非 Windows 门检查

- **全平台编译**:render.rs 零平台引用(DROPFILES 手铺;windows_sys 引用仅在 `#[cfg(windows)]` 测试内),clipboard 纯逻辑面全平台编译约束成立;`cargo check --target x86_64-unknown-linux-gnu` 见文末记录(Linux CI 腿权威归 CI)
- 依赖图零增(零新 crate,render.rs 只用既有 std/tokio/mtdss_core 面)

## Concerns

1. **lib.rs doc(hidden) 缝**是清单外文件(裁定 0/「文件清单偏差」节)——先例唯一通道,如评审要缩清单只能把 e2e 改成 lib 内联(违背 brief 钉死的 tests/clipboard_render_e2e.rs 路径)。
2. 泵线程同步渲染期间(最坏 10 分钟)消息不泵、他进程 OpenClipboard 会被剪贴板忙挡——控制器 pinned 同步设计的固有代价,正常路径秒级;远端大文件粘贴期间用户可从任务卡看进度(spec §4)。
3. 远端条目 total_size=0(合成 meta 无 stat 面):UI 汇总行显示 0 B,拉取字节面由下载引擎核对——本波接受面,后续如需可在 note_copy 加轻量 stat。
4. 双文件同名 basename 下载会撞 rel(引擎「duplicate rel path across inputs」拒)→ 渲染失败 toast——与任意多路径传输同既有约束,非本链特有。
5. 既有 clippy lint(store/merge/capture)与 android cc 门(T9 已录)未触碰。

## 验证命令记录

```
cargo test -p mtdss-daemon --lib clipboard::render      # 红 6F(todo!) → 绿 6P
cargo test -p mtdss-daemon --lib                        # 418/418
cargo test -p mtdss-daemon --test clipboard_render_e2e  # 1/1(13s)
cargo test -p mtdss-daemon --test clipboard_api_e2e --test clipboard_serve_e2e --test clipboard_sync_e2e  # 10/1/3 ✅
cargo clippy -p mtdss-daemon --all-targets -- -D warnings  # 本任务文件零新告警
cargo test -p mtdss-daemon --no-fail-fast               # 见下
```

## 全量记录

`cargo test -p mtdss-daemon --no-fail-fast`(全 29 target):**27/29 绿**,2 个失败 target 均为**预存测试的并行负载环境性偶红**,与本 diff 零机械关联(改动面不含 preview/golden 登录路径任何一行),隔离复跑全绿:

- `--lib` 3 例(preview::handles::idle_ttl_reclaims / preview::rendition::viewer_far_seek_concurrent / preview::thumb::video_produces_nonempty_frame)——TTL/并发编舞/视频 shell 管线的计时敏感测试在全量并行负载下超界;**隔离复跑 preview:: 全家 117/117 绿**(含此三例,默认并行度);随后**终版树全量 `--lib` 复跑 418/418 绿**
- `contract_golden_frames_match`——登录夹具的 pending 槽态在全量并行下丢失一次(request_code 成功→verify 无记录);**隔离复跑 1/1 绿**(0.88s);仓库同款偶红先例:T9 报告「首跑 1 例环境性偶红,复跑全绿」+ fb0bfb0「本机 e2e 偶红为环境性,base 同态复现」
- 其余 27 target 全绿含 clipboard 家族四件(api 10/serve 1/sync 3/**render 1**,render 在全量并行下亦 16.26s 绿)
- `cargo test -p mtdss-proto` ✅(plan 常备门)
- `cargo check --target x86_64-unknown-linux-gnu`:受阻于**既存环境限制**(aws-lc-sys build script 需 Linux 侧工具链,T9 报告已录,非本任务引入);render.rs 全平台编译靠零平台引用(DROPFILES 手铺,windows_sys 引用仅 cfg(windows) 测试内)保证,Linux CI 腿为权威检查
