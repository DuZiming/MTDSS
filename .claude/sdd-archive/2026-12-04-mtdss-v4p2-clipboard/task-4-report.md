# Task 4 Report: 合并规则与 digest(merge.rs 纯函数)

**Status: DONE** — Commit `ee47bf0` `feat(v4p2): 并集合并规则(max-wins/墓碑/轮换/digest 折叠哈希)`(branch v4p2,基线 a602088)。

## 交付面

- `crates/daemon/src/clipboard/merge.rs` 整体重写:桩全部替换,无「临时桩」残留。
  - `fold_entry`:max-wins 钉死——incoming `last_copied_ms` **严格大于**才接 `last_copied_ms`+`last_device`;平局/更早不动;origin 字段(`origin_device`/`origin_ms`)永不可变;返回变更与否。
  - `tomb_wins`:`e.last_copied_ms > tomb.deleted_ms` → 条目胜(false);相等/更早墓碑胜(true)。
  - `rotate`:三闸保留原签名 `(entries, now_ms, budget_bytes)`;90 天 TTL(边界:恰满退役、差一毫秒保留)/1000 条帽/保险丝;一律按 `(last_copied_ms, id)` 最老退役。
  - `fold_hash`(新增):条目 `(id, last_copied_ms)` + 墓碑 `(id, deleted_ms)` 逐条 FNV-1a(域标签 0x01/0x02 分离 + id 长前缀 + 时刻 LE),wrapping 加法折叠——交换算子,顺序不敏感;`#[allow(dead_code)]` 窄豁免(待 Task 5 serve 的 ClipboardDigest 臂接线即摘)。
- `crates/daemon/src/clipboard/store.rs`:三处评审携带修复 + 两条新测试(见下)。
- `crates/daemon/src/clipboard/mod.rs`:桩注释摘除(模块注 + merge 声明处)。

## TDD 证据

1. **RED(行为)**:先写 ①②③+保险丝缺口测试跑桩——`fuse_exact_accounting_closes_control_char_gap` FAIL(「转义密集镜像必须按精算退役,不得超线存活」;估算 1.0002MB 读线下、实际 6MB 超线被放行),①②③ PASS(桩语义本就一致,升级为钉死回归)。
2. **RED(编译)**:补 fold_hash 测试 → `error[E0425]: cannot find function fold_hash`(store 的 flush 测试同理,`wait_flush_ack` 不存在)。
3. **GREEN**:实现后 `cargo test -p mtdss-daemon --lib clipboard` → **23/23 PASS**(merge 5 + store 12 + model 8);全量 `cargo test -p mtdss-daemon --lib` → **385 passed / 0 failed**。

## 测试面(brief ①-⑤ + 携带项)

- merge.rs 内:`fold_entry_max_wins_pinned`(双源同 id、origin 不可变含「对端视角 origin 不同也不写入」、平局异 last_device 不翻新、更早不翻新)、`tomb_wins_boundary_pinned`(999/1000/1001 三点)、`rotate_gates_ttl_count_budget`(TTL 边界/1001→1000 条数闸/3×1MiB 超 2MB 预算闸)、`fold_hash_order_insensitive_change_sensitive`(倒序+循环移位同哈希;任一 last_copied_ms/deleted_ms/id 变化敏感;集合差敏感;域分离同值不互消;确定性)、`fuse_exact_accounting_closes_control_char_gap`(缺口收口测试 + 同字节普通文本不误伤)。
- store.rs 内:`upsert_dual_source_folds_to_single_entry`(⑤ 执行注:双源经 store.upsert 折叠单条、last_device=较新者、迟到旧源回灌不翻新)、`flush_ack_bounded_no_hang`(滞留 50ms 短界判超时且确实等待过;应答端死亡即时放行)。

## 三条评审携带修复

1. **保险丝控制字符缺口**:双段核算——算术估算低于 `budget/8` 水位走廉价路径;进入水位即逐条 `serde_json::to_vec` 精算再退役。水位分母 8 的依据:转义最坏扩张 = 控制字符 `\u00XX` 1B→6B,`6 × (1/8) = 3/4 < 1`,估算低于水位时实际必不超线——比任务书示例「20%」更严,真正封死缺口(20% 水位下 50% 估算的转义镜像仍可 3× 超线溜过)。测试证实 1MiB 控制字符(估算 1.0002MB < 2MB)被精算(≈6MB)退役,同字节普通文本不误伤。退役循环改 saturating 算术(serde 失败记 u64::MAX 时宁全退不 panic,方向安全)。
2. **WriteMsg doc 措辞**:改为如实描述——通道无界发送恒不阻塞;upsert/delete 持 inner 锁下经 schedule_write_locked 投递、flush 锁外投递;写线程侧零锁,锁内发送只是入队,无锁序环。
3. **flush ack 加固**:`wait_flush_ack(rx, bound)` 限时等待,`FLUSH_ACK_BOUND = 30s`;超时 warn 放行(flush 尽力而为屏障,死写线程不挂死 shutdown);`Disconnected`(写线程已退=无可写)即时放行。

## 自查清单

- 桩全替换、无「临时桩」标记(grep 全模块无残留)✓;fold_hash 顺序不敏感由倒序+移位双测证明 ✓
- fold_entry 平局/更早钉死 ✓;origin 不可变钉死(含异 origin incoming)✓
- 预算近水位精确核算测试在 ✓;TTL 恰满/差一毫秒边界钉死 ✓
- 全绿 385/0;clippy 无新增警告 ✓

## 顾虑/备注

- 本地 clippy 报 9 条警告**全部为存量**(store.rs 模块注 doc-list 格式 ×8 + `canonicalize_files` ptr_arg ×1;均在本次未触动的行,本地 clippy 版本较 CI 新)。未顺手修——超出本任务范围,留给控制器决断。
- `fold_hash` 在 Task 5 接线前是 dead_code,已按房规窄豁免注。
- 保险丝精确核算只覆盖条目面(墓碑仍由 64B 包络吸收,30 天 TTL 有界)——沿用桩的既有建模,非本次缺口范围。
