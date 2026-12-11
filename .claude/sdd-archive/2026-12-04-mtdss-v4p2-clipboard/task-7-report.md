# Task 7 Report: settings 开关 + IPC 方法面 + 契约 golden

**Status: DONE**(全绿;单提交 `c1c6a29 feat(v4p2): clipboard IPC 七臂+capture 开关(settings 默认 OFF)+契约 golden`,38 files +1353/−12,工作树干净)

## 落地面

### 七臂(api.rs,dispatch 表新增;契约钉死于 contract golden)
- `clipboard.list {tab?,filter?,q?,offset?,limit?}` → `{entries:[…],total}`:history=全量降序过 filter+q 再分页(total=过滤后计数);current=每 last_device 最新一条投影(entries() 降序首见即最新,平局 id 升序取小者),**filter/q 不作用**(投影语义:q 过滤会把设备整卡摘掉而该设备旧条目可能命中,误导——代码注释已document);offset 越界=空窗 total 不减;limit 缺省 60 帽 200(超出钳帽不报错);非法 tab/filter/负数/类型错 -32602。条目 JSON:id/kind("text"|"files")/chars/files[{name,size}]/total_size/origin_device/last_device/last_copied_ms/thumbs_n 恒在;text 仅文字条目(文件条目整键缺省);truncated_total 仅截断时(整键缺省,同 dir_entry children optional 语义);键序 serde_json Value 字母序(与 golden 同一实现序列化)。
- `clipboard.thumb {id,index}` → `{jpeg_b64}`(STANDARD b64);越界/未知 id=业务错;blob 缺席=业务错文案 `缩略图缺席`(UI 回退判据,golden 钉死)。
- `clipboard.confirm {id}` → `{ok:true}`:置顶=翻 last_device(本机;未登录 fallback 空串)+推 last_copied_ms=now 入 store(max-wins 折叠,同文同 id 不重复)→ 变更才走 `clip_notify_changed` 三连(note_dirty→broadcast_mutation→emit_changed);粘贴=沿 ClipCmd 缝(文字 SetText/文件 SetDeferredFiles),同毫秒幂等重确认不发事件但**粘贴动作照发**。
- `clipboard.delete {id}` → `{ok:true}`:墓碑{deleted_ms:now, deleted_by:本机}→store.delete(摘条目+清 blob/clip-cache;条目不在场也录墓碑,幂等恒 ok);变更才广播。
- `clipboard.import {}` → `{entry_id:null,pending:true}`:CaptureNow 入缝即返,真读取 Task 9 接线(契约诚实形态,golden 钉死)。
- `clipboard.capture_get {}` → `{enabled}`;`clipboard.capture_set {enabled}` → `{ok:true}`:settings.clipboard_capture 持久化(先落盘后翻内存),成功后沿缝发 Listen{on}(持久化失败即不发,开关与监听不劈叉)。
- 事件:`event.clipboard_changed {ids:[…]}` 发射点单源化到 `clipboard::cmd::emit_changed`(serve push 臂 T5 内联改为共用此出口,api 臂同帧形)。

### model.rs + proto(controller 裁定的 truncated_total,Task 8 前置补齐)
- `ClipEntry.truncated_total: Option<u32>`(serde 容器 default 已覆盖;注释钉语义:>64 截断时真实总数,恒 ≥65,None=未截断)。
- ctrl.proto ClipboardEntry 增 `uint32 truncated_total = 12`(prost 无标量 presence,0=未截断,同 mtime「不可得=0」仓库口径,文件头工具链纪律注明的 proto3 optional 回避面);to_proto unwrap_or(0)/from_proto 0→None。
- 往返测试双扩展:daemon model.rs `proto_conversions_roundtrip`(Some(7) 过线往返+未截断 0↔None);proto/tests/proto_roundtrip.rs clipboard_push 文件条目 truncated_total=65 断言 + 文字条目缺省 0 断言(Task 8 的 65 文件样本形状)。

### ClipCmd 通道缝(clipboard/cmd.rs 新文件)
- `ClipCmd { SetText(String), SetDeferredFiles{entry_id}, CaptureNow, Listen{on} }` + `CLIP_CMD_CAP=32`。
- DaemonState 构造期开通道:Sender 常驻字段;Receiver 收单槽 `Mutex<Option<_>>`,`clip_cmd_take()` **恰一次**领走(单槽 take,二次即 None;Task 9 clipwin::start 消费契约注释在字段与方法注)——`#[allow(dead_code)]` 窄豁免至 Task 9。
- `clip_cmd_send`:best-effort `try_send`,满/窗亡 debug 留痕不报错;无窗在场时命令照常缓冲(接线瞬间不丢)。载荷字段 Task 9 接线前无读取点,枚举级窄豁免(注注明「发送面本任务即接线,消费即摘」)。

### settings.rs
- `clipboard_capture: bool`,`#[serde(default)]`,Default=false(spec §1#12 默认 OFF、升级与新装一致、无首启提示);「损坏即硬错误」load 口径未动。既有全字面 roundtrip 测试补新字段(clipboard_capture:false)。

### 测试(TDD:三目标先 RED——settings 缺字段编译红 / golden 缺锚红 / e2e method-not-found 红——后实现转 GREEN)
- **contract_golden.rs**:fixture 预置 clipboard.json(2 文字条目两设备+1 文件条目带 truncated_total=7 样本+1 悬挂缩略图引用)+ 固定字节 blob;时标刻意取 >90 天 TTL 的历史值(读路径不轮换逐字节稳定;confirm 的写路径恒定把其余超龄条目退役——行为不随运行日期漂移,golden 永久可复现,文件头注释钉明)。id 在测试内按 model 算法复算(sha256 长前缀同款)。**17 张新 golden**:clipboard.list(空态,pristine daemon 直驱——独立 home/套接字的临时 daemon,免 filter 混入)/list.history/list.current/list.q/list.page/thumb/thumb.missing/confirm/delete/import/capture_get/capture_set/capture_get.enabled + event.clipboard_changed(confirm 真捕获,ids=置顶条目)。REGEN 幂等验证过(两次生成无 git diff;普通模式逐字节绿)。
- **settings 单测**(settings.rs 内,house 先例):老 settings.json/文件缺失双路径默认 false;save→load 回环+关回可逆+既有字段不受影响。
- **api.rs 单测**(内嵌 mod tests):clipboard_entry_json 双形状(键面/可选键缺省)、current 投影(每设备最新/平局)、filter 矩阵(filter 双臂/q 大小写/路径不参与/取交)、list 参数解析矩阵(缺省/钳帽/-32602 七种非法)。
- **clipboard_api_e2e.rs**(新,daemon_basic 离线单 daemon 家族,9 测试):list 双页/降序/形状/过滤/q/分页/投影/参数校验;thumb b64 往返+越界+未知 id+缺 blob 文案;confirm 置顶(不重复/lastDevice 翻空串 fallback/lastCopiedMs 翻现值/event.clipboard_changed ids 断言/未知 id);confirm 文件条目;delete 墓碑落库+幂等+未知 id;import pending 形态;capture 默认 OFF/set 翻面/落盘断言(snake_case 键)/-32602/**跨重启持久**(同 home 收摊重开)。lib.rs 增 doc(hidden) `clipboard_entries_snapshot`(ClipEntry pub(crate) 不跨 crate,Value 投影断言面)。
- e2e 两条纪律修正(自查捕获):注入时标必须现实值(store 每次 upsert 过 90 天 TTL 轮换,旧时标即刻退役——serve/sync e2e 同款纪律注释);跨重启前必须先弃客户端句柄(Windows 命名管道名随打开的客户句柄存续,不弃则同名重绑超时——contract_golden 收摊节同款纪律)。

## 测试结果
- `cargo test -p mtdss-daemon --test contract_golden` ✅(1/1,逐字节比对;REGEN 幂等——两次生成无 git diff,普通模式复跑绿)
- `cargo test -p mtdss-daemon --test clipboard_api_e2e` ✅(9/9;连跑 5 轮全绿抗竞态)
- `cargo test -p mtdss-daemon --lib` ✅(396/396,含 settings 3 新测、api 4 新测、model 往返扩展)
- `cargo test -p mtdss-proto` ✅(10/10,含 proto_roundtrip truncated_total 扩展)
- `cargo test -p mtdss-ipc` ✅(16/16,回归)
- 全量 `cargo test -p mtdss-daemon --no-fail-fast`:**两轮全绿(exit 0)**——第一轮 27 target 全绿(唯一红=clipboard_api_e2e 的 confirm 同毫秒竞态,见决策 5,修后连跑 5 轮绿);修复后第二轮复跑 exit 0 全绿(lib 396 / clipboard_api_e2e 9 / contract_golden 1 及其余全部 target 零失败)
- clippy -p mtdss-daemon --all-targets:本任务新增代码零警告(存量 store.rs/merge.rs 的 doc/cloned 警告系新版本本地 clippy 的既有面,与 base 提交同在,不属本任务)

## 决策记录(计划/评审需知)
1. **current 页忽略 filter/q**(任务书给的开放选项二选一):投影语义,代码注释+golden 注明;如 UI 要滤可后补(总闸在 parse 层)。
2. **未登录 confirm/delete 的设备归属**:last_device/deleted_by = `self_device_id().unwrap_or_default()`(空串=本机未登录形态;与 Task 8 capture 将来的 device 参数同缺口,Task 9 clipwin 接线时统一)。未登录七臂全部可用(剪切板=本地便利数据,list/delete 无会话门;与 daemon_basic「未登录本地面可用」先例一致)。
3. **golden 时标取 >90 天历史值**:读路径恒定、写路径退役行为恒定(只会更老),跨机跨年逐字节可复现;confirm 后的列表形态(含现实 now 时间戳)不可入锚,置顶/删除语义面由 api e2e 承接。
4. **truncated_total 线上 0=未截断**:仓库既有「prost 无标量 presence」口径(ctrl.proto 文件头注明 proto3 optional 需 protoc≥3.15 被回避);capture 恒 ≥65,0 无歧义。
5. **confirm 的事件/增量推无条件发**(全量 suite 一轮捕到同毫秒重确认竞态后改定):注入 ts 与确认 now 同拍时 store 折叠无变更——原「无变更不发」会让 UI 刷新面丢失,而确认动作(写系统剪切板)每次都发生;故 confirm 臂 clip_notify_changed 不再以 upsert 返回值为闸(对端 push 同载荷幂等折叠,冗余无害)。**delete 臂保持条件发**(幂等重删无动作,无变更不发,serve push 臂同口径)。回归断言入 e2e confirm_pins(紧贴同拍重确认,第二帧照发)。

## 挂尾/交接
- Task 8(capture.rs):truncated_total 字段与 proto 号 12 已就位,build_files_entry 直接置值即可;capture 面接线后摘 model/cmd 的窄豁免注。
- Task 9(clipwin):`state.clip_cmd_take()` 恰一次领 Receiver;ClipCmd 四变体语义注释齐(cmd.rs);import/capture_set/confirm 的命令面已全部入缝。
- 本地全量 suite 曾现 preview::rendition/thumb 两测试并行负载偶红(base 提交同机同态既有面,单跑恒绿,与本任务无关)。

## 工作树
`C:\Users\Administrator\Desktop\MTDSS\.claude\worktrees\v4p2-clipboard`(branch v4p2,单提交)
