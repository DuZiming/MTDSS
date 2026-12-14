### Task 7: settings 开关 + IPC 方法面 + 契约 golden

**Files:**
- Modify: `crates/daemon/src/settings.rs`(Settings 加 `clipboard_capture: bool`,Default=false,serde default 前向兼容)、`crates/daemon/src/api.rs`(dispatch 表加 7 臂)、`crates/daemon/src/state.rs`(set_clipboard_capture 通知 clipwin 重挂/摘监听的通道缝,本任务先落通道类型)
- Test: `crates/daemon/tests/contract_golden.rs`(加 clipboard 契约)、settings 单测

**Interfaces:**
- Produces(api.rs 各 fn,JSON 契约钉死):
  - `clipboard.list {tab:"current"|"history", filter:"all"|"text"|"files", q:string, offset, limit}` → `{entries:[{id,kind:"text"|"files",text?,chars,files:[{name,size}],total_size,origin_device,last_device,last_copied_ms,thumbs_n,truncated_total?}], total}`(tab=current=每 last_device 最新一条投影;truncated_total=截断可见面,未截断缺省)
  - `clipboard.thumb {id, index}` → `{jpeg_b64}`
  - `clipboard.confirm {id}` → `{ok:true}`(文字=写系统剪切板+置顶;文件=挂延迟渲染壳+置顶;置顶=upsert max-wins+broadcast)
  - `clipboard.delete {id}` → `{ok:true}`(墓碑+广播+清 clip-cache)
  - `clipboard.import {}` → `{entry_id|null}`(读现行系统剪切板手动入条;本任务 daemon 侧为「测试注入缝」形态,真读取 Task 9 clipwin 接线)
  - `clipboard.capture_get` → `{enabled}`;`clipboard.capture_set {enabled}` → `{ok}`(写 settings;变更沿通道通知 clipwin)
  - 事件 `event.clipboard_changed {ids:[…]}`(store 任何变更后广播)

- [ ] **Step 1: 写失败测试**——contract_golden.rs 钉 clipboard.list 空态与插条后两形态的 JSON 快照;settings 加载老 settings.json 不破+缺省 false;capture_set 落盘断言
- [ ] **Step 2: 跑测试确认失败**——`cargo test -p mtdss-daemon --test contract_golden`,Expected: FAIL
- [ ] **Step 3: 实现七臂+settings 字段+事件广播**
- [ ] **Step 4: 跑测试确认通过**——`cargo test -p mtdss-daemon`,Expected: PASS 全绿
- [ ] **Step 5: Commit**——`git commit -m "feat(v4p2): clipboard IPC 七臂+capture 开关(settings 默认 OFF)+契约 golden"`

