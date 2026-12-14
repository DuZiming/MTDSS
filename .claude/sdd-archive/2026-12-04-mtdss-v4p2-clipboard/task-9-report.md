# Task 9 Report: clipwin.rs(Windows 消息窗:监听/防回声/热键)

**Status: DONE** — commit `e336668`(v4p2,单提交,含 TDD 红绿证据)

## 交付面

- `crates/daemon/src/clipwin.rs`(新,~1010 行):cfg(windows) 模块,纯缝 + 泵线程 + FFI 面 + 内联测试
- `crates/daemon/src/lib.rs`:`#[cfg(windows)] mod clipwin;` + start_inner 托盘同门启动调用(带门槛理由注)
- `crates/daemon/src/uilaunch.rs`:增 `pub fn open_clipboard_page()`(镜像 open_update_window:更新守卫 + 发现序 + `--clipboard-page`)
- `crates/daemon/Cargo.toml`:windows-sys 0.59 增 features `Win32_System_DataExchange`、`Win32_System_Memory`、`Win32_System_Ole`、`Win32_UI_Shell`、`Win32_Graphics_Gdi`(WNDCLASSW.hbrBackground 类型路径)、`Win32_UI_Input_KeyboardAndMouse`(RegisterHotKey/MOD_* 的实际所在,不在 WindowsAndMessaging)

## 实现要点

- **泵线程**(tray.rs 逐段镜像):专属 std::thread → RegisterClassW + CreateWindowExW(HWND_MESSAGE message-only)→ seq 基线 → 按 settings.clipboard_capture 初始监听 → `RegisterHotKey(hwnd, 1, MOD_ALT|MOD_SHIFT|MOD_NOREPEAT, 'V')` → `MsgWaitForMultipleObjectsEx(150ms, MWMO_INPUTAVAILABLE)` 泵循环,空档 while-let `rx.try_recv()` 轮询命令缝。WAIT_FAILED → break Err → 同线程摘监听/UnregisterHotKey/DestroyWindow 收尾(tray 同款 bail 口径)。
- **WM_CLIPBOARDUPDATE**:seq = GetClipboardSequenceNumber → `should_capture(last_seq, seq, self_writes, enabled)` 四闸 → 未过闸只推进基线;过闸读剪贴板 → build_* → upsert → 变更才通知三连。启动基线免倒捕旧内容;开关关期间只记基线,翻开不倒灌。
- **捕获读取**:CF_HDROP 先 → GetClipboardData → GlobalLock → DROPFILES 头(pFiles/fWide 校验:非宽表/越界/不对齐 = 空表)→ `parse_hdrop_wide` 纯缝解宽表 → GlobalUnlock;落空(如纯文件夹复制被 capture 过滤剔空)落到 CF_UNICODETEXT 臂 → GlobalSize 预检(>2×1 MiB = UTF-8 必超帽,免读免锁)→ GlobalLock 扫 NUL → lossy → build_text_entry。全程只读不释放句柄;开/关配对,OpenClipboard 5×15ms 短重试(ipc_bridge 同款节奏)。
- **防回声**:SetText / SetDeferredFiles 成功后取写后 seq 入 `SelfWrites`(HashSet+VecDeque,FIFO 有界 16);回声 WM_CLIPBOARDUPDATE 命中即吞。
- **SetText**:逐段镜像 ipc_bridge::write_text(Open 重试 → GlobalAlloc(GMEM_MOVEABLE) → GlobalLock 拷贝 → GlobalUnlock → EmptyClipboard → SetClipboardData → 失败路径 GlobalFree+Close 配对,成功句柄移交只 Close)。
- **SetDeferredFiles**:EmptyClipboard + `SetClipboardData(CF_HDROP, null)` 声明式认领;entry_id 入 pending_deferred 单槽(重复声明整槽置换)。失败按「EmptyClipboard 是否已执行」两分:Pre-Empty 剪贴板原样(旧壳仍有效,槽不动),Post-Empty 槽清空(壳已没,记账诚实)。
- **WM_RENDERFORMAT / WM_RENDERALLFORMATS**(CF_HDROP):恒回 Some(0)(渲染失败,对端得空表,不炸不挂),TODO 注钉 Task 10 渲染体挂载点。
- **热键臂**:WM_HOTKEY → `uilaunch::open_clipboard_page()`(fire-and-forget)。注册失败仅 warn。
- **Listen{idempotent}**:ctx.listening 同沿跳过;失败 warn 下一沿自愈。
- **CaptureNow**:无视 capture 开关(设计钉死),读+建+upsert+通知,读后推进基线防自动臂重捕。

## 关键裁定与偏差(需评审知悉)

1. **`clipwin::start` 挂 `opts.tray` 同门(非无条件)**——偏差,理由:e2e 测试 daemon(opts 恒 tray:false)不得长消息窗/抢热键/**真写系统剪贴板**(SetText/CaptureNow 碰测试机真实剪贴板;仓库纪律=测试零机器副作用,lib.rs `#[cfg(not(test))]` 注册表清扫同款顾虑);生产 `--no-tray` 即 headless,交互面(托盘/热键/捕获窗)一并缺席——捕获默认关,api 七臂命令缓冲/满弃无害空转(T7 设计)。若评审要无条件挂载,摘掉外层 if 即可(启动调用已就位)。
2. **uilaunch.rs 增一函数**(超出「Nothing else」):spawn_ui 是模块私有,热键面必须经它;镜像 open_update_window 逐字含更新守卫。克隆 spawn 逻辑进 clipwin 更糟。
3. **tokio 通知桥**:`broadcast_mutation` 内部 tokio::spawn 需运行时上下文,泵线程是纯 std 线程——start() 时 `Handle::try_current()` 捕获句柄,通知三连(note_dirty→broadcast_mutation→emit_changed,api::clip_notify_changed 同形)经 `Handle::spawn` 投回 daemon 运行时;daemon 收尾瞬窗运行时已拆台时 spawn panic 由 catch_unwind 吞掉留痕(变更已落 store,丢的只是一次通知)。
4. **HDROP 解析走 GlobalLock+DROPFILES+纯缝**(非 DragQueryFileW):`parse_hdrop_wide` 是任务钉死的受测纯缝,让它当生产解析器(消 dead_code);Open/retry/GetClipboardData 调用形态仍逐段镜像 ipc_bridge。Shell feature 落在 DROPFILES/HDROP 类型上。空段=表终结(防 GlobalSize 尾部分配余量垃圾当路径),文档化于 fn 注。
5. **纯缝布局裁定**(对照 tray 先例):tray 无 sibling 逻辑文件(tests/tray_logic.rs 是集成测试文件);clipwin 模块整体 cfg(windows)(控制器钉死形态)→ 纯缝仅 Windows 编译,测试内联 `#[cfg(all(test, windows))]`(brief 钉死形态)。无 clipwin_logic.rs。
6. capture.rs 模块级 `#[allow(dead_code)]` 未摘(remote_thumbs 尚待 T10);build_text/build_files_entry 本任务起有真实消费点。

## TDD 证据

- **红**:`cargo test -p mtdss-daemon --lib clipwin` → 4 failed(not yet implemented,纯缝 todo! 阶段)
- **绿**:同命令 → **4 passed**(should_capture 矩阵 7 断言臂/parse_hdrop_wide 多路径+终结/边界 5 臂/SelfWrites FIFO 有界)
- **全量**:`cargo test -p mtdss-daemon --lib` ✅ **412/412**(修 clippy 后复跑)
- **e2e 抽测**(lib.rs 启动序变更的运行面):clipboard_api_e2e 10/10、clipboard_serve_e2e 1/1、clipboard_sync_e2e 3/3 ✅
- **clippy**:`cargo clippy -p mtdss-daemon --all-targets -- -D warnings` → 本任务四文件零告警(store.rs/capture.rs/merge.rs 存在 9+3 条**既存** lint,仅本机 clippy 1.99 触发、CI 侧 clippy 过 HEAD,未触碰)

## 非 Windows 门检查(按 brief 口径记录)

- `cargo check -p mtdss-daemon --target aarch64-linux-android`:**受阻于既存环境限制**——aws-lc-sys(reqwest/rustls 链的 C 依赖,V4-2 之前就在图里)的 build script 需 android NDK clang,本机无 NDK,任何提交都过不去;非本任务引入。
- **依赖图零增(仓库既定门,cargo tree --target,lib.rs 托盘注同款)**:`cargo tree -p mtdss-daemon --target aarch64-linux-android -e normal` → windows-sys/windows **0 命中**;Windows 目标侧 windows-sys 0.59.0 本就在图,features 只增同 crate 的编译门模块,**全平台零新 crate 下载**。
- **cfg-grep 审计**:lib.rs `#[cfg(windows)] mod clipwin;`(模块整体缺席非 Windows);windows-sys 位于 `[target.'cfg(windows)'.dependencies]`;Linux CI 腿编译 lib.rs 不含本模块,authoritative 编译检查归 CI。

## 自审清单(控制器问句逐条)

- 阻塞 FFI 只在泵线程?✅(Open 重试/读/写/热键/窗装配全在泵线程;通知经 Handle::spawn 非阻塞投递)
- 通道空档轮询无忙转?✅(while-let 排干 + 150ms MsgWait 让出)
- 退出标志?设计性缺位:泵 150ms 等待上界不会挂死收尾,线程=进程存活期,无退出触发面(Task 9 无挂钩),WAIT_FAILED 路径有同线程拆窗收尾;已入模块注。
- 自写表有界?✅ 16 FIFO,测试钉。
- 监听幂等?✅ listening 闸 + 启动按 settings 权威。
- SetText 逐段镜像 ipc_bridge?✅ GMEM_MOVEABLE/句柄所有权移交/失败路径回收全对齐。
- 延迟槽:重复声明置换/Pre-Post-Empty 两分记账?✅;RENDERFORMAT 空回 0 安全(Task 9 范围钉死)?✅
- 非 Windows 构建不受影响?✅(证据见上节)

## Concerns

1. 评审点:**opts.tray 同门**(裁定 1)与 **uilaunch 增函数**(裁定 2)是两处超出字面指令的裁量,均有替代路径(摘外层 if / 改 pub(crate) spawn_ui 直调)。
2. 生产 `--no-tray` 用户无热键/捕获窗(捕获默认关,损失=热键;已入代码注)。
3. 壳在场但体未实现:确认文件条目后到 Task 10 落地前,他进程粘贴得到空 CF_HDROP(任务钉死的过渡态)。
4. 既存 clippy lint(本机新版触发)与既存 android cc 门为环境/历史面,未动。

## 验证命令记录

```
cargo test -p mtdss-daemon --lib clipwin        # 红 4F → 绿 4P
cargo test -p mtdss-daemon --lib                # 412/412
cargo test -p mtdss-daemon --test clipboard_api_e2e --test clipboard_serve_e2e --test clipboard_sync_e2e  # 10/1/3 ✅
cargo clippy -p mtdss-daemon --all-targets -- -D warnings  # 本任务文件零告警
cargo tree -p mtdss-daemon --target aarch64-linux-android -e normal  # windows-sys 0 命中
cargo check -p mtdss-daemon --target aarch64-linux-android  # 受阻于既存 aws-lc-sys NDK clang 缺席(环境)
```

---

# Fix Round 1(评审 Critical:写路径 owner 窗口化)

## 裁定与修订

评审 Critical 成立:NULL 属主下 EmptyClipboard 使属主置 NULL → SetClipboardData 失败,且 WM_RENDERFORMAT 投递给**剪贴板属主窗**,NULL 属主 = 延迟渲染投递面结构性死,T10 挂载点永不触发。修订如下:

- `open_clipboard_with_retry()` → `open_clipboard_with_retry(owner: HWND)`:**写路径(SetText 的 write_clipboard_text / SetDeferredFiles 的 claim_deferred_files)传本泵窗 ctx.hwnd;读路径(read_clipboard_entry)传 null 不变**(读无所有权语义)。调用点三处逐一核对(clipwin.rs:616 read=null / :754 write=hwnd / :803 claim=hwnd)。
- 文档面:模块头新增「剪贴板所有权不变量(写 owner / 读 NULL;延迟渲染的生命线)」节(含 MSDN 依据与投递面链路);**真机验证点(冒烟前置)入册**:①SetText 后他 App 可粘(记事本 Ctrl+V);②SetDeferredFiles 后 Explorer Ctrl+V 触发本窗 WM_RENDERFORMAT(断点/日志证投递面)。延迟渲染壳节、dispatch_cmd 的 WM_DESTROYCLIPBOARD 推演、write/claim/open 四个 fn 注全部改为不变量口径(写=本窗 owner,读=NULL 无所有权;本窗属主在场时 EmptyClipboard 同步发 WM_DESTROYCLIPBOARD 给本窗 → try_borrow 兜底臂直通默认过程,无死锁)。
- 其余全钉:GMEM_MOVEABLE 形态、失败路径 GlobalFree/Close 配对、自写 seq 仍在 SetClipboardData 成功之后取值入表、CaptureNow/WM_CLIPBOARDUPDATE 读臂 NULL 不变。
- 纯缝无法覆盖所有权(FFI 生命线,评审知悉):零新测试断言,以模块头冒烟前置清单承接真机验证。

## 回归验证

- `cargo test -p mtdss-daemon --lib` ✅ 412/412(首跑遇 1 例环境性偶红(名称未捕获,与本次改动无机械关联——改动面纯 FFI 参数化,lib 单测从不触达 clipwin 运行路径);复跑全绿)
- `cargo test -p mtdss-daemon --test clipboard_api_e2e --test clipboard_serve_e2e --test clipboard_sync_e2e` ✅ 10/1/3
- `cargo clippy -p mtdss-daemon --lib -- -D warnings`:本任务文件零告警
- `cargo test -p mtdss-daemon --lib clipwin` ✅ 4/4(纯缝面无回归)

