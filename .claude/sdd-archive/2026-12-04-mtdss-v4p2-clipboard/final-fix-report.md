# V4-2 终审两修报告(final fix wave)

日期:2026-12-05 · 分支 v4p2 · 基线 9e4140f

## 修一(finding 1):fold 弃片孤儿 blob 清扫全路径

### 1a. digest 一致臂也清扫(`crates/daemon/src/clipboard/sync.rs`)

- 原 `reconcile` 只在 fetch 全量臂末尾调 `sweep_orphan_thumbs()`;digest 相等
  早返臂跳过 → fold 弃片的孤儿在无差异纯稳态(重连不触发全量)永远滞留。
- 修:一致早返臂在 `Done` 前同样清扫(`swept_thumbs` 并入既有 info 收尾行);
  fetch 臂原清扫位不变。OldPeerMarked/Failed 臂不扫(未到应用面,无新弃片)。
- 幂等廉价(盘上差集面),每程对账一次,由 5s 冷却 + 单飞闸频。

### 1b. 同内容重捕复用既有缩略图(`crates/daemon/src/clipboard/capture.rs`)

- 原 `build_files_entry` 包装每次重捕都重新生成缩略图并 `put_thumb` 落新
  blob;store 同 id 折叠(`fold_entry` 只翻 last_*)弃掉新 refs → 每次同内容
  重复制孤儿一批 blob,随重复次数线性增长(spec §1#9 去重是核心流)。
- 修:截帽规范化表上先铸 id(`files_entry_id`,与核心同口径——核心对已排序
  表再排序不变),`store.get(id)` 命中且既有条目带 thumbs → 整表复用既有
  引用,生成与落 blob 全跳过,只翻时刻面(last_copied/origin = now,
  last_device = 本机);无 thumbs 的既有条目照常走生成臂(此前生成失败的
  合法重试面)。纯核心 `build_files_entry_with_thumbs` 签名与测试未动。

## 修二(finding 2):推送失败脏集回队(`crates/daemon/src/clipboard/sync.rs`)

- 原 `broadcast_mutation` 排干脏集后逐对端 spawn 推送;`PushFail::Other`
  (连通但超时/被拒)只 debug 留痕 → 排干的 id 丢失,长命池内对端只能等下
  一连接事件的对账兜底,可无限期滞后。
- 修:失败处置抽出为 `on_push_failed`(spawn 收尾调用):OldPeer 臂语义不变
  (记跳过集、不回队);Other 臂把排干 id 回填脏集,待任一新 store 变更的
  下程广播重试。重发幂等(upsert max-wins),脏集按 id 记账不增长,重试由
  事件驱动无风暴。

## 测试(全部先红后绿)

| 测试 | 面 | 红 |
|---|---|---|
| `capture::tests::files_recopy_same_id_reuses_thumbs_no_new_blobs`(新) | 同 id 重捕 refs 原样复用、盘上 blob 数稳定、时刻面翻新;夹具经纯核心入库绕开平台 COM 缝 | 红(refs 空 vs 复用) |
| `sync::tests::push_fail_other_requeues_dirty_old_peer_marks_skip`(新) | Other 回队脏集不记跳过集;OldPeer 记跳过集不动脏集 | 红(fn 未定义) |
| `clipboard_sync_e2e::sync_reconcile_increment_tomb_and_idempotent` ④b(扩) | 等 digest 稳态手造 stranger.jpg 孤儿 → 强制对账走一致臂 → 孤儿扫除、活引用件保留(计数 −1) | 红(15s 不清扫) |

夹具教训入库:核心直驱条目时刻面恒 0,入库前必须补现实时标,否则 90 天 TTL
轮换立即退役并清 blob(store 单测同款纪律,capture 测试注已写明)。

## 验证

- `cargo test -p mtdss-daemon --lib clipboard`:54 passed,全绿。
- 剪切板 e2e 四套:api 10 / render 1 / serve 1 / sync 3,全绿(逐套单跑)。
- 全量 `cargo test -p mtdss-daemon --no-fail-fast`:lib 420 绿 + 各 e2e 套
  全绿,唯 daemon_e2e 的 `reinitiated_upload_progress_seeds_from_landed`
  全量并行跑红(33 passed 1 failed)。
  **归因=在册机载 flake,非本波回归**,三重证据:①该用例自带注注释钉
  档「reinitiate ConnectAccept 超时」环境家族(V2-P4b 起在册,4710287
  实录「全量并行跑超时、单跑 71s 绿=机载 flake」;27ef544 为其加整例重
  试);②本波只触剪切板三文件,该用例全程无剪切板活动,机制上不可达
  (reconcile 一致臂清扫 = 不存在目录的一次枚举即返;回队只在剪切板推
  失败时触发);③隔离复跑:清掉前日残留 mtdssd 进程后单跑 **71.98s
  绿**,与在册健康基线「单跑 71s 绿」吻合(首次隔离红 507s 时该残留进
  程尚在场)。
- `cargo clippy -p mtdss-daemon --all-targets`:0 警告(修一版新 doc 的
  `doc_nested_refdefs` lint 已随手改写)。

## 提交

- **e35df55** `fix(v4p2): 终审两修——fold 弃片清扫全路径+推送失败脏集回队`
  (单提交,基线 9e4140f 之上;报告文件在 .superpowers/ gitignore 内不入
  提交)
- 触碰:capture.rs / sync.rs / clipboard_sync_e2e.rs 三文件,+208/−14。

## 残留与关注点(未越权扩修)

1. **note_copy 远端臂同形泄漏未修**(api.rs 远端源分支):同远端同集合重复
   note_copy 经 `remote_thumbs` 拉新字节走纯核心落新 blob,fold 同样弃新
   refs。终审指令钉死「local duplicate re-copy / wrapper」,未越权扩修;
   修法同构(store.get 预检复用),建议下一票收口。
2. Other 回队的重试触发面 = 任一新 store 变更的广播(非定时器):对端持续
   故障且本端零变更时,收敛仍靠下一连接事件对账兜底(与既有口径一致)。
3. digest 一致臂清扫在空 store 场景(`clipboard-thumbs/` 目录未建)零开销
   早返,无新增 IO 压力面。
