# SDD ledger — plan: docs/superpowers/plans/2026-12-04-mtdss-v4p2-clipboard.md

Worktree: .claude/worktrees/v4p2-clipboard(分支 v4p2,基 main@11a08df)
Spec: docs/superpowers/specs/2026-12-04-mtdss-v4p2-clipboard-design.md(已入库 cd760ad)

## 基线(2026-12-04)

- Rust:`cargo test -p mtdss-proto -p mtdss-daemon` 全 ok;首轮 contract_golden_frames_match 红=已知 login flake 族(记忆挂号),单测重跑绿,非脏基线
- UI:首轮 2 文件红=`@mtdss/previewer` 子包未构建(新工作区环境事);`npm run build:previewer` 后 67 文件/766 测全绿
- 环境注:冷构建 ~13 分钟(target 热);UI 测试前必须 build:previewer

## 预检扫描表

| 对 | 共享面 | 结论 |
|---|---|---|
| T2↔T3 | model 类型/常量 → store 消费 | 一致;循环引用协议在计划执行注(store 桩→T4 真实现) |
| T3↔T4 | store 调 merge::rotate/fold | 一致;T4 含 store 集成回归测 |
| T5↔T6 | 都改 ctrl.rs/mux.rs(T5=分派缝;T6=fetch_stream+warm_insert 钩) | 不同区域,串行任务,无重叠 |
| T7↔T10 | 都改 api.rs dispatch(T7 七臂;T10 加 note_copy) | 串行追加,无冲突 |
| T9↔T10 | clipwin.rs(T9 建含 SetDeferred 挂点;T10 加 WM_RENDERFORMAT 臂+render.rs) | 一致 |
| T2↔T8 | model.rs/proto 字段 12(truncated_total) | T8 Step 3 已注明随改 roundtrip |
| T7↔T11 | clipboard.list 契约 ↔ WireEntry 字段 | **冲突已修**(见 Ruling 1) |
| T11↔T14 | ClipboardWindow.tsx/clipboardui.ts 渐进修改 | 串行,无冲突 |
| 约束↔任务 | proto 编号/默认 OFF/cfg 门/数值 | 逐条核对一致 |

自洽行:各任务测试↔代码↔文件三面对齐;无空断言/重复块类 rubric 冲突。

Ruling 1: T7 clipboard.list 契约补 `truncated_total?` 字段 — spec §2「截断可见」要求 UI 能显「已收录 64/共 N」,原契约漏字段则 T12 entrySubtitle 无源 — 已修计划文本(随基线后 docs 提交入库)。

## 任务台账

(逐任务追加)
Task 1: review ❌ — Critical: thumbs 线上类型 repeated string(blob 文件名跨线)须改 repeated bytes(真实 JPEG 字节;spec §2/约束钉死,Task 2 即将消费该契约)
Task 1: minor (deferred): total_size=30 注释字节算术错; 文件条目断言漏 origin/last_device/last_copied_ms; fetch=20/Batch 未 roundtrip; 测试 doc 过度声明(随 Critical 修复一并手修)
Task 1: fix round 1/5 (1 addressed+4 minor addressed, 0 open; commits af631b1..fb27a08)
Task 1: minor (deferred): proto_roundtrip.rs:432 batch total_size 15 应为 13(chars-vs-bytes 再滑)——折入 Task 8 该文件随改
Task 1: complete (commits 928ca35..fb27a08, review clean after 1 fix round)
Task 2: Ruling: brief 的 From<ClipEntry>/From<proto> 面歧义 — 定为 to_proto(&ClipEntry, thumb_jpegs: &[Vec<u8>])/from_proto(proto, thumb_refs: Vec<ThumbRef>) 纯函数(blob 读写归 Task 3 store 供给,model 零 IO)— 若评审另有裁定再调
Task 2: Ruling(process): Task 1 红门只跑 -p mtdss-proto,漏 daemon 编译面(ctrl.rs 穷尽 match 被 Task 1 新变体打破)——Task 2 实现者补占位臂修编译;后续 proto 类任务验证面须含消费 crate check
Task 2: minor (deferred): files_entry_id 顺序敏感,调用方须先按稳定序(如 path 序)排序再哈希——携带进 Task 3/Task 8 派发; #![expect] 替 #![allow] 口味项; to_proto 签名行长化妆项
Task 2: complete (commits d1e5d63..a42677a, review clean)
Task 3: minor (deferred→T4): WriteMsg doc 措辞(锁外投递→实为持锁投递)+ flush ack recv_timeout 加固 + 保险丝控制字符缺口(serde \u00XX 六字节形)——三项折入 Task 4 派发
Task 3: minor (deferred→终审): 启动期孤儿 blob 清扫缺位(崩溃窗口);.bad 同毫秒碰撞(承 taskstore 先例);513 行超指引(brief 注释面,接受)
Task 3: complete (commits a42677a..a602088, review clean)
Task 4: minor (deferred→终审): 存量 clippy 9 条(clipboard 模块 doc-list ×8 + canonicalize_files ptr_arg,本地工具链较新未触动行;CI 口径是否同报待终审核)
Task 4: minor (deferred→终审): 水位边界专属回归缺位/报告测试数笔误/熔断断言偏松
Task 4: Ruling: Task 3 漏落 store.digest()(计划接口面在册)——非返工环,折入 Task 5 派发一并补(count/fold_hash/max_ms)
Task 4: complete (commits a602088..ee47bf0, review clean)
Task 5: review Needs fixes — Important: 单条目批可越 BATCH_CAP(256KiB),泵按 STREAM_CHUNK_CAP 拆 DataChunk 致不可解码;摄入门(评审案)与 spec 1MiB 上限冲突
Task 5: Ruling: fetch 流契约改长度前缀帧序(拼接=[u32 LE len][Batch] 序列,Task 6 发起端重组);批目标 2MiB/超限独批;否决摄入 256KiB 门(本地/同步历史分叉违反 §4.1)——修复环 1 落地
Task 5: minor (deferred→T6): 中继拓扑剪切板 e2e 缺位(V4-1 前科测试的对应物);孤儿 blob 角扩面(重推 upsert=false 即漏——修复环 1 顺手收「刚写即删」半边)
Task 5: fix round 1/5 (Important ADDRESSED per Ruling 长度前缀帧序; commits 81cc02c..30c18bf 含控制器 docs 7ebd125)
Task 5: minor (deferred→T6): BATCH_WINDOW 注释漂移(窗实际 ~10MiB);remove_thumb 无专属单测;生产发起端重组面+非 assert 错误处理=Task 6 必做;中继拓扑剪切板 e2e 归 T6
Task 5: complete (commits ee47bf0..30c18bf, review clean after 1 fix round)
Task 6: minor (deferred): preview 拨号中继臂无钩点不对称(一行事/注释,终审triage);push 失败不回队(长连对端停更至重连——T7-T10 接线时重估);中继 e2e 冷却吞触发微窗;故障缝拦全 ctrl 体(测试面,生产恒 false)
Task 6: complete (commits 30c18bf..6152429, review clean)
Task 7: Ruling(ratify): current 页忽略 filter/q=设备卡片投影语义,评审认可+golden 已钉,维持;列表全文载荷裁定=list 文本预览帽 4KiB+新增 clipboard.get {id} 全文臂(展开行拉取)——折入 Task 8
Task 7: minor (deferred→T8): thumb 索引 as usize 改 try_from;set_clipboard_capture doc 先盘后翻措辞;proto_roundtrip batch total_size 15→13(T1 遗);报告 golden 计数不准;settings doc 多余括号
Task 7: complete (commits 6152429..c1c6a29, review clean)
Task 8: minor (deferred→T10): remote_thumbs 无 is_image_ext 过滤(调用侧约定/补过滤);顺序拉 4 张可并发(人体速事件,缓);4 字节 emoji 边界测试与模块注措辞(终审)
Task 8: complete (commits c1c6a29..7e42321 两提交+docs, review clean)
Task 9: review Needs fixes — Critical: 写路径 OpenClipboard(NULL) 破坏延迟渲染(owner NULL 致 SetClipboardData(CF_HDROP,null) 不可达 WM_RENDERFORMAT)
Task 9: Ruling: 退出旗豁免(线程寿命=进程寿命,无 setter 即死代码;优雅关停需求出现再加 handle);start 挂 tray 门维持(--no-tray=无交互面口径,生产默认 tray=true 不受影响);uilaunch 更新守卫=正确语义保留;ipc_bridge 同款 NULL-owner 疑点=真机探针排入冒烟前检查单
Task 9: minor (deferred): start 无运行时臂返回 true 语义挤占;窗口创建失败共用文案;catch_unwind 默认 hook 噪音;now_ms 重复小工具;seq 回绕忽略
Task 9: fix round 1/5 (Critical ADDRESSED: 写=hwnd/读=NULL 不变量+冒烟真机验证点两条入册; commits e336668..32a40a1)
Task 9: minor (deferred): clippy 修复轮范围收窄 --lib(diff 不触测试面);所有权不变量无自动化覆盖(FFI 生命线,冒烟承接)
Task 9: complete (commits 7e42321..32a40a1, review clean after 1 fix round)
Task 10: minor (deferred→T11): note_copy 远端臂 64 帽前置缺失(受信 IPC 面,防超条)+phantom interrupted 注释;catch_unwind stderr 措辞(终审)
Task 10: complete (commits 32a40a1..801cb69, review clean)
Task 11: minor (deferred→T12): capabilities/default.json 加 clipboard 窗口 label(窗内 listen 前置)+open-clipboard 窗内自听(主窗关闭态热键可达);冷启热键连带拉主窗=镜像形态记录;invoke undefined 措辞(终审)
Task 11: complete (commits 801cb69..1f12990 两提交, review clean)
Task 12: review Needs fixes — Important×3: ①缩略图缓存无界+null 永久缓存 ②触控板动量连翻(报告误称已限速,实现按体积不限手势)③cardsPresent 依赖致空→复填后滚轮监听死
Task 12: fix round 1/5 (Important×3+Minor② 全 ADDRESSED; commits fbbb9aa..6460730)
Task 12: minor (deferred): 翻卡手感项(前向无旧顶动画/回翻微占位闪)=冒烟波;wheel/latch/cache 无单测(组件层,冒烟承接)
Task 12: complete (commits 1f12990..6460730, review clean after 1 fix round)
Task 13: review Needs fixes — Important×3: ①文件展开元行双渲染 ②全文块加载/失败时空块违背文档化预览兜底(full??entry.text)③offset 用去重后长度+位置游标 vs 并发头插=深分页楔死(修:原始页长位置游标 ref,展示层去重照旧);Minor:隐形✕可 Tab 聚焦(tabIndex=-1)
Task 13: fix round 1/5 (Important×3+Minor 全 ADDRESSED; commits 943dbd6..4c82ad5)
Task 13: minor (deferred): 头插进已消费前缀不可续取=offset-only 固有(T14 refreshKey 为设计解);ghost 重浏览后 footer X<Y 化妆边(自愈)
Task 13: complete (commits 6460730..4c82ad5, review clean after 1 fix round)
Task 14: Ruling: 远端删除收敛缺口(refreshKey 已铺未驱)——随 T15 落地驱动(窗口 focus+30s 空闲);事件缺席混合方案否决(评审证不健全:新添恒在首页,缺席无信号,daemon 不发删除事件)
Task 14: minor (deferred): coalescer effect [t] 依赖语言切换丢 tick(自愈);CurrentPage merge 无 seq 闸不对称(注)
Task 14: complete (commits 4c82ad5..2851df2, review clean)
Task 15: minor (deferred→T16): smoke §F1「后台」措辞(最小化=恢复时收敛,防实机误判✗);refocus 双触发幂等(终审可选);refreshKey/mergeTick 页级交错=终审一眼项
Task 15: complete (commits 2851df2..8be9f2e 两提交, review clean)
Task 16: complete (commits 8be9f2e..9e4140f 两提交; 全 workspace 1049/0 一次过, UI 821, clippy 本波 6 新增全修+存量 9 清, cross-gate PASS, 零 flake)
Task 16: minor (deferred): 全仓 fmt 漂移=本地 rustfmt 1.99 风格差(未来一次性决策,本波零新增)
Final review (opus, 六遍读): Ready to merge=Yes, 0 Critical — Important×2(fold 弃片孤儿/推送失败丢脏集)入合并前单波修复;延 Minor 全分诊(ACCEPT 为主,T12 组件逻辑抽测+fmt 工具链钉版=FORWARD);九验收线逻辑半自动+物理半归冒烟(设计分工)
Final fix wave: complete (commits 9e4140f..e35df55, re-review clean; 工作区归档 .claude/sdd-archive/2026-12-04-mtdss-v4p2-clipboard 留盘不入库,沿仓例)
