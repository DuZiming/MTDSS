# Task 8 Report: 捕获构建纯核心(上限/缩略图预算)

**Status: DONE**(全绿;两提交——feat `431cfe9 捕获构建核心(1MiB/64 文件/缩略图预算/截断可见)` + fix `fix(v4p2): T7 评审携带——list 文本预览帽+clipboard.get 全文臂+杂项`,工作树干净)

## 落地面(Commit 1:feat)

### capture.rs 新文件(crates/daemon/src/clipboard/capture.rs,三入口+纯核心)

- `build_text_entry(device, text, now_ms) -> Option<ClipEntry>`:帽在**字节面严格大于**(恰 1 MiB 收,1 MiB+1 丢;多字节恰帽/超帽用例齐);chars = **UTF-16 码元数**(`encode_utf16().count()`,emoji 代理对计 2——与 `chars().count()` 用例钉死区分);id = text_entry_id;total_size = UTF-8 字节长;origin/last_device 同源、last_copied_ms/origin_ms = now_ms。
- `build_files_entry(store, origin, paths, now_ms) -> Option<ClipEntry>`(薄包装):存在性过滤(metadata ok ∧ is_file;**目录剔除**——CF_HDROP 可携文件夹,本波只收文件,模块注已记;缺席/StatError 静默剔)→ **先排序规范化后截帽**(id 稳定面,store 边界同口径)→ 剔空 None → `truncated_total = Some(post-filter 真实总数)` 仅当总数 >64(恰 64 → None;64 真实+1 缺席 → None,口径=post-filter)→ 前 ≤4 张图片类文件(扩展名词表 jpg/jpeg/png/gif/webp/bmp/heic/tiff)生缩略图。
- `build_files_entry_with_thumbs(store, origin, files_meta, thumbs) -> ClipEntry`(**纯核心**,brief 拆分裁定):核心内排序 → files_entry_id → total_size 求和 → 缩略图逐张预算收口(见下)→ 张数帽 4 → store.put_thumb 换引用;truncated_total 恒 None/时刻面 0(归调用方补——核心签名无 now/总数入参)。**拆分原因(已入模块注)**:本机缩略图后端是平台缝(Windows=Shell COM,非 Windows=image 解码),COM 面不做单测断言(实机冒烟波覆盖,preview/thumb*.rs 同口径);核心的预算与 id 语义必须可直驱。
- `remote_thumbs(state, device, paths) -> Vec<Vec<u8>>`(async):镜像 preview 的 ThumbRequest 发起缝(`CtrlPool::preview_thumb`),前 4 路径逐张,错误/空字节跳过(少 4 张合法);mtime/size 恒 0=「不可得」proto 口径(源端不做声明 size 核对,0 值=稳定键);纯传输零 store 写;预算不在此(核心收口,单点)。width=THUMB_WIDTH。
- **缩略图预算 by construction**(模块注钉死):帽内字节**原样过**(零重编码,字节保真);超帽解码 → 预缩到 256 宽内 → 质量步降重编码(q=85 起、每轮 −10、地板 40;q=40 仍超 → 0.75× 降采样从 85 重启;尺寸地板 16px,再不可压=弃张 None)。逐轮「产出一检查一」,输出超帽字节不可能离开该函数。
- 平台臂:Windows `local_thumb_jpeg` = `preview::thumb_win::shell_thumbnail(path, 256)`(preview 同源 COM 后端,覆盖图片/视频/PDF/HEIC)→ 字节面预算;非 Windows = image 解码 → 预缩 → 像素面预算。**依赖注**:Windows 侧 `image`(仅 jpeg 特性)为 V4-2 新增主依赖(Cargo.toml 有注)——预算重编需要进程内 JPEG 解码,零 C 依赖;V4-1「Windows 依赖图零增」注的范畴是缩略图生成(Shell COM 未动)。缩略图刻意不走 thumb-tmp LRU 缓存(捕获人手速、重生成廉价,模块注已记)。

### mod.rs 接线
- 增 `pub(crate) mod capture;`(`#[allow(dead_code)]` 挂 T9 clipwin/T10 远端复制接线,到任务即摘);T3 挂的 model/store 模块级豁免**摘除**(消费面已齐:常量与 id 哈希由 capture 接,put_thumb 由 capture 接);store 的 `writes` 字段(仅测试消费)窄豁免 `#[cfg_attr(not(test), allow(dead_code))]`。

### TDD 证据
- RED:11 个 capture 测试全数 FAILED(stub `todo!("T8 RED")`,brief Step 1①-④ 全覆盖:`cargo test -p mtdss-daemon --lib clipboard::capture` → 11 failed)。
- GREEN:同命令 11 passed。①恰 1 MiB 收/多字节恰帽收/1 MiB+1 丢/UTF-16 码元;②65→64+Some(65)/恰 64 None/64+1 缺席 None/目录剔除/全剔空 None/空表 None;③预算重编路径(512×512 高熵噪声 q100 必超帽夹具 → 输出 ≤64KiB 且可解码且宽 ≤256)、帽内小图字节保真、4 张帽(5 张输入收 4)、扩展名词表矩阵;④同集乱序输入同 id/异集异 id(包装层真实文件)+核心乱序 meta 同 id。

## 落地面(Commit 2:fix——T7 评审携带四项)

1. **控制器裁定(list 预览帽 + get 全文臂)**:
   - list 页 text 预览帽 **4096 字节、字符边界切**(`clip_text_preview`:超帽收缩切点到 `is_char_boundary`,不劈 UTF-8 多字节),截断附 `text_truncated:true`(未截断整键缺省,同 truncated_total optional 语义);文件条目整键不受影响。新投影 `clipboard_entry_list_json`(list 臂消费)包全文投影 `clipboard_entry_json`(get 臂形态,text 完整无帽,注释已钉两形态分工)。
   - 新臂 `clipboard.get {id}` → 条目全文 JSON(files 条目与 list 同形,files 全列 ≤64;未知 id 业务错「条目不存在: {id}」);dispatch 表 + api.rs 模块文档已更新(UI 展开行 Task 11+ 经 get 取全文)。
   - contract_golden:**新长文 fixture**(5013 字节「契约长文:」+5000 x;ts=CLIP_TS_A−1000 → current 页零漂移;q 词「契约文本」不命中 → q golden 零漂移),**3 张新 golden**(clipboard.get 全文 5013 字节无标记键 / clipboard.get.files 形状 / clipboard.get.missing 业务错)+ history/page 两张重生成(history total 3→4,长文卡钉 4096 字节预览+标记;page total 2→3,窗口条目不变);**REGEN 幂等验证过**(普通模式复跑逐字节绿)。get golden 时点在 confirm 之前(写路径轮换退役超龄条目,fixture 注已记)。
   - clipboard_api_e2e 增 `get_returns_full_text_and_list_previews_cap`(长文 list 4096 字节+标记 → get 5013 全文无标记;文件条目 get 无 text 键;未知 id 业务错;短文 list=get 同文)。
   - api.rs 单测增 `clipboard_list_text_preview_cap`(短文/恰帽 4096 不截/超帽 4097 截/多字节切点 4095=1365 整字/get 全文不截/文件条目不受影响)。
2. `clipboard.thumb` 下标:`index as usize` → `usize::try_from(index).map_err(-32602)`(32 位目标巨下标=参数错不截断;注释已记)。
3. proto_roundtrip ClipboardBatch 样本 `total_size: 15 → 13`(「契约 全量」=4 中文×3+1 空格;chars-vs-bytes 滑手订正)。
4. settings.rs Default 手写注的**多余右括号**摘除(括号配平 4/4 复核);state.rs `set_clipboard_capture` 注改为**先翻内存后落盘**(与代码及 set_update_install 同款写序一致;落盘失败内存已翻读面即时生效,开关可重入无危害半程态——选文档修,代码不动)。

## 测试结果

- `cargo test -p mtdss-daemon --lib clipboard` ✅ 45/45(capture 11 新+model/store/merge/api 既有)
- `cargo test -p mtdss-daemon --lib` ✅ 408/408
- `cargo test -p mtdss-daemon --no-fail-fast`(全套一次):27/28 目标全绿,唯一红 = daemon_e2e::reinitiated_upload_progress_seeds_from_landed(见下「已知既存现象」)——**隔离复跑 ✅**(324s,通过)
- `cargo test -p mtdss-proto` ✅ 10/10
- `cargo test -p mtdss-daemon --test contract_golden` ✅(REGEN 后普通模式逐字节绿;REGEN 幂等)
- `cargo test -p mtdss-daemon --test clipboard_api_e2e` ✅ 10/10

## 评审关注点预答(self-review)

- 帽全部边界精确:1 MiB 恰收;64 恰不截;4096 恰不截;缩略图预算为「逐轮产出即检查」的构造保证,非事后裁剪。
- files id 对输入序稳定(排序先于哈希,核心+store 双兜);truncated_total=post-filter 口径(缺席/目录不计入值,也不触发截断)。
- 预览切在字符边界(收缩法),get 全文无帽;golden 三新张+两重生成,REGEN 幂等。
- 缩略图 ≤4 张且每张 ≤64KiB 为构造保证;wrapper 的 COM 路径未做单测(冒烟波覆盖,既定裁定)。
- **已知既存现象(非本任务引入,已核实)**:全套并行负载下 daemon_e2e 的 `reinitiated_upload_progress_seeds_from_landed` 超时红(240s 事件等待界;本机打洞路径慢——隔离复跑 324s 通过,套件并行负载放大时延越界)。该测试走 jobs/flow 真实传输链,**两个提交均未触碰**(git diff 核对:jobs.rs/flow.rs/session.rs/ctrl.rs 零改动);同 run 中 lib 全绿(408/408)。CI 若复现属环境时延面,非回归。
- 过程小插曲:全套第一次后台跑被 `head` 管道 SIGPIPE 提前杀,遗留孤儿测试进程占住 exe(LNK1104);清进程后干净重跑,与本任务代码无关。

## 遗留与挂线

- capture 三入口消费挂线:T9 clipwin(读现行剪切板 → build_*)/T10(remote_thumbs + core 直驱)——接线后摘 capture 的 dead_code 豁免。
- Windows `image` 主依赖新增(jpeg 特性)已 Cargo.toml 注记缘由;若评审裁定改走「超帽即弃张」可摘(测试③须随之改非 Windows-only)。
