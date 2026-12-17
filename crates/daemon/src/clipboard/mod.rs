//! 剪切板(V4-2 超级剪切板):条目模型、合并规则与本地存储。
//!
//! 本模块汇出九面:[`model`](T2:条目/文件/墓碑类型、id 哈希、proto 双向
//! 转换、常量)、[`merge`](T4:合并规则/轮换/digest 折叠哈希)、[`store`]
//! (T3:内存权威 + 250ms 去抖原子写 + 轮换/保险丝 + blob)、[`serve`]
//! (T5:ctrl 响应端三臂 digest/push 单帧、fetch 流式,serve 双缝链头)、
//! [`sync`](T6:发起端同步 actor——连接即对账/在线增量广播/旧端跳过)、
//! [`cmd`](T7:clipwin 命令缝与变更事件;R1 起含 copy/autosync 共用的
//! write_cmd_for 装配单点)、[`capture`](T8:捕获构建纯核心——上限/
//! 缩略图预算/远端缩略图拉取)、[`render`](R3:延迟渲染决策与本机装配
//! ——render_plan/build_hdrop_bytes/execute_local_render;远端走粘贴
//! 传输小窗,渲染面零下载)、[`autosync`](R1 重裁定:自动同步系统剪切板
//! 引擎——newest 边沿触发、来源豁免)。
//!
//! **豁免注**:T2/T3 的模块级 `#[allow(dead_code)]`(model/store)已随
//! T8 捕获面接线摘除——model 的捕获上限、id 哈希与 store 的 put_thumb
//! 自 T8 起有 crate 消费点;`capture` 的豁免亦随 T10 note_copy 臂接线
//! 摘除(remote_thumbs/核心自此有真实消费面)。

pub(crate) mod merge;
// model 消费面已齐(T5 proto 转换 + T7 api/id 缝 + T8 捕获上限与 id 哈希
// )——T3 挂的模块级豁免摘除。
pub(crate) mod model;
// store 消费面已齐(T5/T6/T7 + T8 capture 的 put_thumb)——豁免摘除。
pub(crate) mod store;
/// ctrl 响应端三臂(V4-2 T5):serve 双缝统一链头,语义见 [`serve`]。
pub(crate) mod serve;
/// 发起端同步 actor(V4-2 T6):连接即对账/在线增量/旧端跳过,语义见
/// [`sync`]。
pub(crate) mod sync;
/// 命令通道缝与变更事件(V4-2 T7):ClipCmd 类型、通道常量与
/// event.clipboard_changed 唯一发射点,语义见 [`cmd`]。
pub(crate) mod cmd;
/// 捕获构建纯核心(V4-2 T8):文字/文件条目构建、缩略图预算与远端缩略
/// 图拉取,语义见 [`capture`]。消费面已齐(T9 clipwin 的 build_*;T10
/// note_copy 臂的 remote_thumbs/build_files_entry_with_thumbs)——豁免摘除。
pub(crate) mod capture;
/// 延迟渲染决策与本机装配核心(V4-2 T10;R3 收窄):决策纯函数
/// render_plan、本机执行 execute_local_render(Local 过滤 / RemoteWindow
/// 拒绝)、CF_HDROP 字节装配 build_hdrop_bytes,语义见 [`render`]。消费
/// 面 = clipwin 泵臂(WM_RENDERFORMAT)与 lib.rs doc(hidden) 直驱缝
/// (e2e)。R3 退役面:clip-cache 下载链(看门狗/缓存快路径)——远端
/// 渲染归粘贴传输窗口,渲染面零下载零落盘。
pub(crate) mod render;
/// 粘贴目标目录探测(V4-2 R3):远端渲染唤起传输窗口前的三层探测
/// (ShellWindows 枚举 / Explorer 标题兜底 / 桌面已知文件夹),纯缝
/// 全平台可测、FFI 面仅 Windows,语义见 [`paste_target`]。消费面 =
/// clipwin 泵臂。
pub(crate) mod paste_target;
/// 自动同步系统剪切板引擎(V4-2 R1 重裁定):newest 边沿触发 + 来源豁免
/// (远端推送/make-newest 写,本地捕获/本机变更只入账),语义见
/// [`autosync`]。
pub(crate) mod autosync;
/// 跨端回声抑制(R4):远端应用 3s 窗内同 id 捕获=同步回声,跳过 upsert
/// (远端桌面工具双向文字同步的归属保护;语义见 [`echo`])。
pub(crate) mod echo;
/// FUSE 按需挂载子系统(V4-3 T7,仅 Linux;spec §6.4):剪切板文件粘贴的
/// 零下载底座——条目→挂载树映射纯核 + fuser 会话 + 有界读(30s→EIO)。
/// 消费面 = X11/mac 剪贴板层(T8)写 URIs 与 lib.rs 生命周期挂点;门内
/// e2e 经 lib.rs doc(hidden) 再导出(`pub mod` 为再导出面要求——外部仍
/// 不可达,clipboard 本身私有)。Windows 零编译面。
#[cfg(target_os = "linux")]
pub mod clipfuse;
/// X11 剪贴板系统层(V4-3 T8,仅 Linux):专属连接线程——XFixes
/// SelectionNotify 捕获(去抖 + 自写回声)+ TARGETS 偏好读取(files →
/// image → text)+ SelectionRequest 写回应答(set_selection_owner 持有
/// 直到被取代)+ XGrabKey Alt+Shift+V 热键;headless(无 DISPLAY/连接
/// 失败)降级 warn + disabled,daemon 主链不阻不断。消费面 = clipwayland
/// 装配(T9:X11 会话直起 + XwaylandBridge 桥模式整体复用;start 内含
/// 活动层记账)与门内 e2e(tests/clipx11_xvfb.rs);read_snapshot_sync
/// = capture_now 的 X11/桥读取面(T9)。
#[cfg(target_os = "linux")]
pub(crate) mod clipx11;
/// X11 域纯解析(V4-3 T8;三平台共用):gnome-copied-files copy-only
/// 门、text/uri-list 往返、TARGETS 偏好序(files → image → text,与
/// Windows 三序同构)、写回 serve 面的 target→字节装配与位图形态归一
/// (PNG↔DIB,T10 上移)。Linux clipx11/clipwayland 全量消费;macOS
/// clipmac 消费位图归一双缝(T10);内联单测跨平台跑(不 cfg 门)。
/// 非 Linux 构建挂豁免门(原子/解析面仅 Linux 生产域;豁免只罩模块,
/// mac 消费的归一双缝在 mac 侧本就不是死码)。
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) mod clip_parse;
/// 自写回声表纯模块(V4-3 T8,自 clipwin 16 深语义抽出):剪切板平台层
/// 「写系统剪切板 → 系统回声事件 → 不得再捕获」的有界记账面。Windows
/// clipwin(u32 seq 键)、Linux clipx11/clipwayland(String 条目 id 键)
/// 与 macOS clipmac(同 id 键,T10)共用;内联单测跨平台跑。
pub(crate) mod echo_local;
/// Wayland 尽力档与手动导入降级(V4-3 T9,仅 Linux):三层策略决策表
/// (纯面跨平台单测)+ DataControl 层(wl-clipboard-rs 捕获/写回)+
/// Manual 降级面与 capture_now 的活动层读取分派;消费面 = lib.rs 启动
/// 装配门(替代 T8 的 clipx11 直起)与 api.rs capture_now/capture_get
/// (mode 字段)。非 Linux 构建仅纯决策面编入(内联单测跨平台跑)。
pub(crate) mod clipwayland;
/// macOS 剪贴板系统层(V4-3 T10,仅 macOS 执行面):NSPasteboard 捕获
/// (changeCount 500ms 档+去抖+回声)/写回三臂(文字/位图 PNG 归一/
/// 文件双源:本机真 file URL 即刻、远端下载落收件箱 T0 退路)+ Carbon
/// Alt+Shift+V 热键 + mac-notification-sys toast;托盘宿主泵复用
/// (tray.rs macos_tray_body 每拍 pump_tick)。纯面(去抖/读取序/源判
/// 定/落箱收集/回声过滤)无条件编入,内联单测跨平台跑(T10 brief
/// Step 1)。
pub(crate) mod clipmac;

// 已接线消费面(store/merge,T3 起;store 句柄接线于 T5 state):类型
// 与存储常量(DibBlob 终审修:位图 DIB blob 引用面,store/capture/serve
// 消费)。
pub(crate) use model::{
    ClipEntry, ClipFile, ClipTomb, DibBlob, ThumbRef, HISTORY_KEEP, HISTORY_TTL_MS,
    STORE_FUSE_BYTES, TOMB_TTL_MS, WRITE_DEBOUNCE_MS,
};
pub(crate) use store::ClipboardStore;

// 已接线(T6 ctrl.rs 连接钩点消费面):sync actor 的对账入口。
pub(crate) use sync::on_peer_ready;

// 已接线(T5 serve 的线上形态转换):serve.rs 为 crate 内唯一消费面。
pub(crate) use model::{from_proto, to_proto};

// 已接线(T7 api 七臂 + state 通道缝):命令类型与事件发射点(事件名
// 常量 cmd 内自消费,不外借)。
pub(crate) use cmd::{emit_changed, ClipCmd, CLIP_CMD_CAP};

// 已接线(R1 api copy 臂 + autosync 引擎):写命令装配单点。
pub(crate) use cmd::write_cmd_for;

// 已接线(T10 clipwin 泵臂 + lib.rs doc(hidden) 直驱缝):延迟渲染决策面
// (R3:CLIP_CACHE_DIRNAME 随缓存拉取链退役摘除——cache 遗留清理面归
// store 的私有常量;execute_local_render 消费面走 render 模块路径直调)。
pub(crate) use render::render_plan;
/// HDROP 装配的再导出:唯一消费面=clipwin 与 windows 门内 e2e(非 Windows
/// 再导出即 unused import——CI clippy 1.100 -D warnings 实红;随门走)。
#[cfg(windows)]
pub(crate) use render::build_hdrop_bytes;

// 已接线(T8 capture 消费的上限与 id 哈希;text_entry_id 另有 T5 lib.rs
// 注入缝)。
pub(crate) use model::{
    files_entry_id, image_entry_id, text_entry_id, FILES_PER_ENTRY_CAP, TEXT_CAPTURE_CAP, THUMB_MAX_BYTES,
    THUMB_WIDTH, THUMBS_PER_ENTRY,
};
