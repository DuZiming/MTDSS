### Task 1: proto 剪切板消息组(只增不改号)

**Files:**
- Modify: `proto/proto/ctrl.proto`(请求 oneof 加 19/20/21,响应 oneof 加 19/21)
- Test: `proto/tests/proto_roundtrip.rs`

**Interfaces:**
- Produces: `ClipboardDigest {}`、`ClipboardDigestResp {count, fold, max_last_copied_ms}`、`ClipboardFetch {}`、`ClipboardBatch {entries, tombstones}`、`ClipboardPush {entries, tombstones}`、`ClipboardPushResp {applied}`、`ClipboardEntry {id, is_files, text, chars, files, thumbs, total_size, origin_device, last_device, last_copied_ms, origin_ms}`、`ClipboardFile {path, name, size, mtime}`、`ClipboardTombstone {id, deleted_ms, deleted_by}`(字段号按此序 1 起;每 DataChunk.data = 恰一个编码后的 ClipboardBatch)

- [ ] **Step 1: 写失败测试**——proto_roundtrip.rs 加 `clipboard_roundtrip`:构造含文字条目+文件条目+墓碑的 ClipboardPush 编解码往返,断言字段逐位相等;ClipboardDigestResp 往返断言 count/fold/max_last_copied_ms
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-proto --test proto_roundtrip`,Expected: FAIL(类型未定义)
- [ ] **Step 3: ctrl.proto 加消息组**——注释块钉 V4-2 增量纪律与编号占号(19/20/21;fetch 响应=流式帧序复用 14/17/18,同 file_read_range 先例;旧端解未知变体=缺 body INTERNAL,发起端跳过)
- [ ] **Step 4: 跑测试确认通过**——`cargo test -p mtdss-proto`
- [ ] **Step 5: Commit**——`git add proto && git commit -m "feat(v4p2): proto 剪切板消息组(digest/fetch/push,只增不改号 19-21)"`

