# Task 1 报告:proto 剪切板消息组(只增不改号)

**Commit:** af631b1 `feat(v4p2): proto 剪切板消息组(digest/fetch/push,只增不改号 19-21)`

## 实现内容

### proto/proto/ctrl.proto(新增 9 个消息 + oneof 接线)

- `ClipboardDigest {}` — digest 握手空体请求
- `ClipboardDigestResp {count=1(uint32), fold=2(uint64), max_last_copied_ms=3(uint64)}` — 概要指纹响应
- `ClipboardFetch {}` — 全量拉取空体请求
- `ClipboardBatch {entries=1, tombstones=2}` — fetch 流式批载体
- `ClipboardPush {entries=1, tombstones=2}` — 增量单帧
- `ClipboardPushResp {applied=1(uint32)}` — push 回执
- `ClipboardEntry {id=1, is_files=2, text=3, chars=4, files=5, thumbs=6, total_size=7, origin_device=8, last_device=9, last_copied_ms=10, origin_ms=11}`
- `ClipboardFile {path=1, name=2, size=3, mtime=4}`
- `ClipboardTombstone {id=1, deleted_ms=2, deleted_by=3}`

oneof 接线(字段号按 brief 逐字):
- `CtrlRequest`: `clipboard_digest=19` / `clipboard_fetch=20` / `clipboard_push=21`
- `CtrlResponse`: `clipboard_digest_resp=19` / `clipboard_push_resp=21`(20 留空——fetch 响应复用流式帧 14/17/18)

纪律注释块(沿文件既有风格):钉 V4-2 增量「只增不改号」、编号占号缘由(当前最大 18+1)、fetch 响应复用 14/17/18(同 file_read_range T1 留号/T2 占先例)、CTRL_VERSION 不升、旧端解未知变体=缺 body INTERNAL、发起端跳过(移动端 1.5.x 零干扰)、DataChunk.data=恰一个编码后 ClipboardBatch、条目语义(元数据小同步/真件字节不走同步)。

### 类型来源

Brief 只给字段名与序,类型未逐字给出;按 plan Task 2 的 Rust 模型(`ClipEntry{id:String,is_files:bool,text:String,chars:u32,files:Vec<ClipFile>,thumbs:Vec<ThumbRef>,total_size:u64,origin_device:String,last_device:String,last_copied_ms:u64,origin_ms:u64}`、`ClipFile{path,name,size:u64,mtime:i64}`、`ClipTomb{id:String,deleted_ms:u64,deleted_by:String}`)与 plan Task 4(`fold_hash -> u64`)逐字段映射:thumbs=repeated string(blob 文件名)、mtime=int64(同既有 FileReadRangeRequest.mtime)、fold=uint64、count/applied=uint32(沿 DirChildren.count/DeleteResponse.deleted 先例)。

## TDD 证据

### RED(Step 1-2)

先在 `proto/tests/proto_roundtrip.rs` 加 `clipboard_roundtrip`(digest 握手往返 + push 文字条目/文件条目/墓碑逐字段相等 + push 回执),后跑:

```
cargo test -p mtdss-proto --test proto_roundtrip
```

输出(节选,符合 Expected「类型未定义」编译失败):

```
error[E0599]: no variant ... named `ClipboardDigestResp` found for enum `mtdss_proto::ctrl::ctrl_response::Body`
error[E0599]: no variant ... named `ClipboardPush` found for enum `mtdss_proto::ctrl::ctrl_request::Body`
error[E0599]: no variant ... named `ClipboardPushResp` found for enum `mtdss_proto::ctrl::ctrl_response::Body`
error: could not compile `mtdss-proto` (test "proto_roundtrip") due to 17 previous errors
```

### GREEN(Step 3-4)

ctrl.proto 加消息组后,全量:

```
cargo test -p mtdss-proto
...
running 10 tests
test clipboard_roundtrip ... ok
... (其余 9 个既有测试全绿)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured
```

无 warning(touch 重编译后 grep warning/error 仅零命中)。输出纯净。

## 变更文件

- `proto/proto/ctrl.proto`(+58 行:9 消息 + 注释块 + 两 oneof 接线)
- `proto/tests/proto_roundtrip.rs`(+145 行:`clipboard_roundtrip` 测试)

## 自查

- 逐消息/逐字段对照 brief:9 个消息名与字段序全对上,字段号按 brief 序 1 起;oneof 两侧 19/20/21 与 19/21 全接线。
- 注释块覆盖 brief 要求的全部纪律面(只增不改号/编号占号/流式帧复用/旧端 INTERNAL/CTRL_VERSION 不升)。
- 测试断言字段逐位相等(文字条目 11 字段、文件条目含双文件其一 mtime=0 缺省形、墓碑 3 字段、digest 3 字段、applied),含 CtrlRequest/CtrlResponse 包裹(钉住 oneof 编号映射)。
- 提交只含 proto 两文件;worktree 里既有的无关改动 `ui/previewer/src/pdf-worker-vendor.mjs` 未入提交。

## 关注点

1. 字段 proto 类型为 brief 未逐字给出部分,系按 plan Task 2/Task 4 Rust 模型映射(见上),若 plan 评审另有裁定需同步改。
2. 测试用 64 字符重复字符模拟 sha256 hex id(纯形状钉面,不依赖 Task 2 哈希实现)。

## 评审修复轮 1(2026-12-04)

### Critical:thumbs 改 repeated bytes(真实 JPEG 字节跨线)

- ctrl.proto:`repeated string thumbs = 6` → `repeated bytes thumbs = 6`,字段注释改「真实 JPEG 字节(≤4 张,≤64KB/张;文字条目恒空)」。
- 注释块重写 thumbs 语义行:线上=真实 JPEG 字节;本地 blob 引用(ThumbRef.file)是各设备本地存储事,绝不跨线,接收端落自家 {home}/clipboard-thumbs/ 后本地引用。
- 测试:`thumbs: vec![b"\xff\xd8fake-jpeg-0".to_vec(), b"\xff\xd8fake-jpeg-1".to_vec()]`,逐张断言相等。

### Minors(同轮全改)

1. 文字条目字节算术:30 → 23(7 中文×3 + 2 空格),注释同步改。
2. 文件条目补断言 origin_device/last_device/last_copied_ms(「逐字段」对条目 2 也成立)。
3. 新增 clipboard_fetch(变体 20)空体往返 + ClipboardBatch 本体(1 条目+1 墓碑)往返保真——钉住 20 接线与批载体形状。
4. 测试文档注释改口:编号映射由 proto 源钉死,本往返钉消息形状。

### 测试

`cargo test -p mtdss-proto`(worktree 根):

```
running 10 tests
test clipboard_roundtrip ... ok
... (其余 9 既有测试全绿)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured
```

无 warning。
