//! 剪切板 IPC 面行为测试(V4-2 T7 七臂 + T8 评审裁定的 get 臂;R1 动作
//! 拆分,daemon_basic 同款:进程内单 daemon + IpcClient,离线稳态——各
//! 臂纯本地面,不涉 ctrl/信令):
//! - list:空仓双页、降序、current 每 last_device 最新投影、filter/q
//!   (不区分大小写子串)、offset/limit 分页(total=过滤后计数)、参数
//!   校验 -32602;text 预览帽(4 KiB 字节面字符边界切 + text_truncated);
//! - get:全文臂(text 完整无帽;文件条目与 list 同形;未知 id 业务错);
//! - thumb:b64 往返、越界/缺 blob/未知 id 的业务错误;
//! - make_newest(R1 改名自 confirm):置顶语义——同文不重复、
//!   last_device/last_copied_ms 翻新、event.clipboard_changed 广播、
//!   未知 id 业务错误;
//! - copy(R1 新增):仅写系统剪切板——零 store 变更、零事件、未知 id
//!   业务错误;
//! - delete:墓碑落库(条目消失)+ 幂等(条目不在场同样 ok);
//! - capture_get/set:默认 ON(R1 重裁定)、set 翻面、跨重启持久;
//! - sync_get/set(R1 新增):默认 OFF、set 翻面、跨重启持久;
//! - transfer_claim/transfer_start/transfer_window_ack(R3 新增,粘贴传
//!   输窗口面):claim 清单三面与业务错、start 校验序与未登录错、ack 恒
//!   ok;
//! - capture_text(v4p2m 移动端前台捕获入库面):入库 id=sha256(text)
//!   口径、current 页置顶、origin/last 同源(捕获不翻归属)、事件广播;
//!   幂等重捕同文不重复条目、事件照发;空串/缺参 -32602;超帽(1 MiB+1)
//!   业务错(桌面 capture 口径:拒收不截断),恰帽必收。
//! - capture_now(V4-3 T9):无装配层 = 业务错(词面域环境绑定,见测试注);
//! - system_files/system_set_text(V4-3 T11):headless **不 Err** 口径
//!   ——system_files 恒空表(Linux 读败折空/mac 滞留超时折空/Windows
//!   常量空),system_set_text 入队收据 {ok:true};缺参/类型错 -32602。
//! - copy 复制离线门(V4-3 终审 Important#2,linux 独有 cfg 门):远端
//!   源文件条目 headless copy = 业务错(文件不入板);文字/本机源不拦。

use base64::Engine as _;
use mtdss_daemon::{Daemon, DaemonOpts};
use mtdss_ipc::{EventFrame, IpcClient, RpcError};
use serde_json::{json, Value};
use std::time::Duration;

/// 调用超时:IpcClient::call 无内建超时,测试自带上界防悬挂。
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// 本机时钟(Unix 毫秒;注入时标用现实值,防 TTL/轮换误触——store 每次
/// upsert 都过 90 天 TTL 轮换,旧时标注入即刻退役,serve/sync e2e 同款
/// 纪律)。
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 临时 home + 显式 recv_dir 的启动选项(daemon_basic 同款;不碰真实
/// mtdss_home)。
fn opts(home: &std::path::Path) -> DaemonOpts {
    DaemonOpts {
        recv_dir: home.join("inbox"),
        tray: false,
        authorized_roots: None,
        inbox_staging: None,
        inbox_publish: false,
        photo_serve: false,
        ctrl_tuning: None,
    }
}

/// 限时调用;超时即失败(暴露悬挂)。
async fn call(client: &IpcClient, method: &str, params: Value) -> Result<Value, RpcError> {
    match tokio::time::timeout(CALL_TIMEOUT, client.call(method, params)).await {
        Ok(r) => r,
        Err(_) => panic!("call {method} 超时({CALL_TIMEOUT:?})"),
    }
}

/// 注入文字条目并返回 id(内容寻址,sha256 hex)。
fn inject_text(daemon: &Daemon, text: &str, ts: u64, dev: &str) -> String {
    daemon.clipboard_upsert_text(text, ts, dev)
}

/// 注入带缩略图的文件条目并返回 id(lib.rs 测试缝:单文件,size=3)。
fn inject_file(daemon: &Daemon, name: &str, ts: u64, dev: &str, thumb: &[u8]) -> String {
    daemon.clipboard_upsert_file_entry(name, ts, dev, thumb)
}

/// sha256(text UTF-8 字节) hex 小写(model::text_entry_id 同口径;测试
/// 独立重算,防 id 口径与实现同源漂移)。
fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// 等一帧指定方法的事件(broadcast 慢半拍,轮询等)。
async fn wait_event(
    rx: &mut tokio::sync::broadcast::Receiver<EventFrame>,
    method: &str,
) -> EventFrame {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
            Ok(Ok(ev)) if ev.method == method => return ev,
            Ok(Ok(_)) => {} // 无关帧
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
            Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                panic!("事件通道关闭({method})")
            }
            Err(_) => {}
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "等 {method} 事件超时"
        );
    }
}

/// 注入后 list(显式 tab/filter/q/offset/limit 全参)。
async fn clip_list(
    client: &IpcClient,
    tab: &str,
    filter: &str,
    q: &str,
    offset: u64,
    limit: u64,
) -> Value {
    call(
        client,
        "clipboard.list",
        json!({ "tab": tab, "filter": filter, "q": q, "offset": offset, "limit": limit }),
    )
    .await
    .expect("clipboard.list 应成功")
}

#[tokio::test]
async fn list_empty_both_tabs_and_defaults() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    // 显式参数:双页皆空
    let r = clip_list(&c, "history", "all", "", 0, 60).await;
    assert_eq!(r, json!({ "entries": [], "total": 0 }));
    let r = clip_list(&c, "current", "all", "", 0, 60).await;
    assert_eq!(r, json!({ "entries": [], "total": 0 }));
    // 缺省参数(空对象):tab 默认 history、limit 默认 60、offset 默认 0
    let r = call(&c, "clipboard.list", json!({})).await.unwrap();
    assert_eq!(r, json!({ "entries": [], "total": 0 }));
    daemon.shutdown().await.unwrap();
}

#[tokio::test]
async fn list_history_order_filter_q_and_pagination() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let base = now_ms();
    let id_a = inject_text(&daemon, "hello world", base, "dev-a");
    let id_b = inject_text(&daemon, "契约文本", base + 10, "dev-b");
    let id_f = inject_file(&daemon, "照片.PNG", base + 20, "dev-a", b"jpeg");

    // 降序:file(ts+20) → text-b(+10) → text-a
    let r = clip_list(&c, "history", "all", "", 0, 60).await;
    assert_eq!(r["total"], 3);
    let ids: Vec<&str> = r["entries"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec![id_f.as_str(), id_b.as_str(), id_a.as_str()]);
    // 文件条目形状:kind/files/total_size/thumbs_n;文字键缺席;键名 snake_case
    let f = &r["entries"][0];
    assert_eq!(f["kind"], "files");
    // R4n 图标统一面:files 增携 path(R4m)+is_dir(R4n,尾分隔符推得)
    assert_eq!(
        f["files"],
        json!([{ "name": "照片.PNG", "size": 3, "path": "C:\\sync-e2e\\照片.PNG", "is_dir": false }])
    );
    assert_eq!(f["total_size"], 3);
    assert_eq!(f["thumbs_n"], 1);
    assert!(f.get("text").is_none(), "文件条目不带 text 键: {f}");
    assert!(f.get("truncated_total").is_none(), "未截断缺省");
    // 文字条目形状:text/chars 在场,files 恒空数组
    let t = &r["entries"][2];
    assert_eq!(t["kind"], "text");
    assert_eq!(t["text"], "hello world");
    assert_eq!(t["chars"], 11);
    assert_eq!(t["files"], json!([]));

    // filter 双臂
    let r = clip_list(&c, "history", "text", "", 0, 60).await;
    assert_eq!(r["total"], 2);
    let r = clip_list(&c, "history", "files", "", 0, 60).await;
    assert_eq!(r["total"], 1);
    assert_eq!(r["entries"][0]["id"], id_f);

    // q 子串不区分大小写:大写命中小写文本;文件名同理
    let r = clip_list(&c, "history", "all", "HELLO", 0, 60).await;
    assert_eq!(r["total"], 1);
    assert_eq!(r["entries"][0]["id"], id_a);
    let r = clip_list(&c, "history", "all", "照片.png", 0, 60).await;
    assert_eq!(r["total"], 1, "q 对文件名不区分大小写: {r}");
    assert_eq!(r["entries"][0]["id"], id_f);
    let r = clip_list(&c, "history", "all", "不存在子串", 0, 60).await;
    assert_eq!(r, json!({ "entries": [], "total": 0 }));
    // q 作用于过滤后的集合(filter=text + q)
    let r = clip_list(&c, "history", "text", "契约", 0, 60).await;
    assert_eq!(r["total"], 1);
    assert_eq!(r["entries"][0]["id"], id_b);

    // 分页:窗口切序,total 不减;offset 越界 = 空窗
    let r = clip_list(&c, "history", "all", "", 1, 1).await;
    assert_eq!(r["total"], 3);
    assert_eq!(r["entries"][0]["id"], id_b, "窗口取降序第 2 条");
    let r = clip_list(&c, "history", "all", "", 0, 2).await;
    assert_eq!(r["total"], 3);
    assert_eq!(r["entries"].as_array().unwrap().len(), 2);
    let r = clip_list(&c, "history", "all", "", 3, 60).await;
    assert_eq!(r, json!({ "entries": [], "total": 3 }), "offset 越界 = 空窗");

    // current 投影:每 last_device 最新一条(dev-a 最新 = file;dev-b = text-b)
    let r = clip_list(&c, "current", "all", "", 0, 60).await;
    assert_eq!(r["total"], 2, "两设备两卡: {r}");
    let ids: Vec<&str> = r["entries"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec![id_f.as_str(), id_b.as_str()]);
    // 同设备两复制:仅最新入卡(dev-a 注入更新的第二条文字)
    let id_a2 = inject_text(&daemon, "hello again", base + 30, "dev-a");
    let r = clip_list(&c, "current", "all", "", 0, 60).await;
    assert_eq!(r["total"], 2, "仍两设备两卡");
    assert_eq!(r["entries"][0]["id"], id_a2, "dev-a 卡片翻到最新");
    assert_eq!(r["entries"][1]["id"], id_b);

    // 参数校验:非法 tab/filter/-32602;负 offset/limit 与类型错 -32602
    for bad in [
        json!({ "tab": "其他" }),
        json!({ "tab": 1 }),
        json!({ "filter": "未知" }),
        json!({ "q": 3 }),
        json!({ "offset": -1 }),
        json!({ "limit": "很多" }),
    ] {
        let e = call(&c, "clipboard.list", bad.clone()).await.unwrap_err();
        assert_eq!(e.code, -32602, "参数错应 -32602: {bad} → {e:?}");
    }
    daemon.shutdown().await.unwrap();
}

#[tokio::test]
async fn thumb_roundtrip_and_errors() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let id = inject_file(&daemon, "封面.jpg", now_ms(), "dev-a", b"jpeg-bytes-01");
    let r = call(&c, "clipboard.thumb", json!({ "id": id, "index": 0 })).await.unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(r["jpeg_b64"].as_str().unwrap())
        .unwrap();
    assert_eq!(bytes, b"jpeg-bytes-01", "jpeg_b64 解码 = 注入字节");

    // 越界(单张条目 index=1)
    let e = call(&c, "clipboard.thumb", json!({ "id": id, "index": 1 })).await.unwrap_err();
    assert_eq!(e.code, 1);
    // 未知 id
    let e = call(&c, "clipboard.thumb", json!({ "id": "无此条目", "index": 0 })).await.unwrap_err();
    assert_eq!(e.code, 1);
    // 参数缺/类型错 -32602
    let e = call(&c, "clipboard.thumb", json!({ "id": id })).await.unwrap_err();
    assert_eq!(e.code, -32602);
    let e = call(&c, "clipboard.thumb", json!({ "id": id, "index": "0" })).await.unwrap_err();
    assert_eq!(e.code, -32602);
    daemon.shutdown().await.unwrap();
}

#[tokio::test]
async fn thumb_missing_blob_is_business_error() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    // 注入后撤 blob(制造「引用在场、blob 缺席」——store 注既定口径:
    // 悬空引用取图 None,UI 回退类型图标)
    let id = inject_file(&daemon, "封面.jpg", now_ms(), "dev-a", b"jpeg-bytes-01");
    let snap = daemon.clipboard_entries_snapshot();
    let blob = snap
        .iter()
        .find(|e| e["id"] == json!(id))
        .expect("注入条目在场")["thumbs"][0]["file"]
        .as_str()
        .expect("blob 文件名")
        .to_owned();
    std::fs::remove_file(home.path().join("clipboard-thumbs").join(blob))
        .expect("撤 blob 文件");
    let e = call(&c, "clipboard.thumb", json!({ "id": id, "index": 0 })).await.unwrap_err();
    assert_eq!(e.code, 1);
    assert_eq!(e.message, "缩略图缺席", "文案钉死(UI 回退判据)");
    daemon.shutdown().await.unwrap();
}

#[tokio::test]
async fn make_newest_pins_and_broadcasts() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let mut ev = c.events();
    // 注入时标回退 1s:置顶 bump 到确认时刻的现实 now,恒严格更新(fold
    // 必变更)——同毫秒竞态(测试负载下注入与置顶同拍)不构成测试输入。
    let ts = now_ms().saturating_sub(1000);
    let id = inject_text(&daemon, "置顶我", ts, "dev-旧机");

    let r = call(&c, "clipboard.make_newest", json!({ "id": id })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));

    // 置顶语义(R4s 钦定修订):不重复、last_device **不翻**(归属=来源
    // 记录,置顶只换序)、last_copied_ms 推进到现实时标
    let snap = daemon.clipboard_entries_snapshot();
    let entry = snap.iter().find(|e| e["id"] == json!(id)).expect("置顶后条目仍在场");
    assert_eq!(daemon.clipboard_entry_ids().len(), 1, "同文不重复");
    assert_eq!(entry["lastDevice"], "dev-旧机", "置顶不翻归属(R4s)");
    let bumped = entry["lastCopiedMs"].as_u64().expect("毫秒时标");
    assert!(bumped > ts, "置顶翻到现实时标(严格晚于注入值): {bumped} > {ts}");

    // 广播:event.clipboard_changed ids=[id]
    let frame = wait_event(&mut ev, "event.clipboard_changed").await;
    assert_eq!(frame.params, json!({ "ids": [id] }), "置顶帧 ids: {frame:?}");

    // 幂等重置顶(紧贴同拍,store 折叠可能无变更):事件仍发——置顶动作
    // 每次都发生,UI 刷新面必须在(api.rs make_newest 注)
    let r = call(&c, "clipboard.make_newest", json!({ "id": id })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));
    let frame2 = wait_event(&mut ev, "event.clipboard_changed").await;
    assert_eq!(frame2.params, json!({ "ids": [id] }), "重置顶帧照发: {frame2:?}");

    // 未知 id:业务错误
    let e = call(&c, "clipboard.make_newest", json!({ "id": "无此条目" })).await.unwrap_err();
    assert_eq!(e.code, 1);
    // 参数缺 -32602
    let e = call(&c, "clipboard.make_newest", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);
    daemon.shutdown().await.unwrap();
}

#[tokio::test]
async fn make_newest_files_entry_ok() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let id = inject_file(&daemon, "资料.zip", now_ms(), "dev-a", b"jpeg");
    let r = call(&c, "clipboard.make_newest", json!({ "id": id })).await.unwrap();
    assert_eq!(
        r,
        json!({ "ok": true }),
        "文件条目设为最新 = 置顶面(R1 拆分:不写系统剪切板;写入面 = copy 臂 + autosync)"
    );
    daemon.shutdown().await.unwrap();
}

/// copy(R1 新增):仅写系统剪切板——响应 ok、零 store 变更(条目数/
/// 时标/设备不动)、零事件(引擎与 UI 都无变更信号可看);未知 id 业务
/// 错、参数缺 -32602。(真写面 = clipwin 命令缝,测试态无窗,命令缓冲
/// 不动作;写行为由 clipwin 冒烟清单消费。)
#[tokio::test]
async fn copy_writes_without_store_change() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let mut ev = c.events();
    let ts = now_ms().saturating_sub(1000);
    let id = inject_text(&daemon, "复制我", ts, "dev-a");
    let before = daemon.clipboard_entries_snapshot();

    let r = call(&c, "clipboard.copy", json!({ "id": id })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));

    // 零 store 变更:快照逐字节同形(id/时标/设备全不动)
    let after = daemon.clipboard_entries_snapshot();
    assert_eq!(before, after, "copy 不动 store");
    // 零事件:无 clipboard_changed(短窗静默判定)
    let quiet = tokio::time::timeout(Duration::from_millis(300), ev.recv()).await;
    assert!(quiet.is_err(), "copy 不得发事件: {quiet:?}");

    // 未知 id:业务错误(文案与 make_newest/get 同式)
    let e = call(&c, "clipboard.copy", json!({ "id": "无此条目" })).await.unwrap_err();
    assert_eq!(e.code, 1);
    assert_eq!(e.message, "条目不存在: 无此条目");
    // 参数缺 -32602
    let e = call(&c, "clipboard.copy", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);
    daemon.shutdown().await.unwrap();
}

#[tokio::test]
async fn delete_tombstones_and_is_idempotent() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let mut ev = c.events();
    let id = inject_text(&daemon, "删我", now_ms(), "dev-a");

    let r = call(&c, "clipboard.delete", json!({ "id": id })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));
    assert!(!daemon.clipboard_entry_ids().contains(&id), "条目摘除");
    assert!(daemon.clipboard_tombstone_ids().contains(&id), "墓碑落库");
    let frame = wait_event(&mut ev, "event.clipboard_changed").await;
    assert_eq!(frame.params, json!({ "ids": [id] }), "删除帧 ids: {frame:?}");

    // 幂等:重复删、删未知 id 都 ok(条目不在场照样录墓碑/静默)
    let r = call(&c, "clipboard.delete", json!({ "id": id })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));
    let r = call(&c, "clipboard.delete", json!({ "id": "从未存在" })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));
    // 参数缺 -32602
    let e = call(&c, "clipboard.delete", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);
    daemon.shutdown().await.unwrap();
}

/// get 臂(T8 评审裁定)+ list 预览帽联动:短文 list=get 同文;长文
/// (>4 KiB)list 页 text 截到 4096 字节(字符边界)+ text_truncated
/// 标记,get 臂回完整全文无标记键;未知 id 业务错误。
#[tokio::test]
async fn get_returns_full_text_and_list_previews_cap() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();

    // 短文:list 与 get 同文(无标记键)
    let id_short = inject_text(&daemon, "契约短文", now_ms(), "dev-a");
    let r = clip_list(&c, "history", "text", "", 0, 60).await;
    let card = r["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == json!(id_short))
        .unwrap();
    assert_eq!(card["text"], json!("契约短文"));
    assert!(card.get("text_truncated").is_none());

    // 长文(13 + 5000 = 5013 字节 > 帽 4096;13 字节前缀 + x 序,切点落边界)
    let big = format!("{}{}", "契约长文:", "x".repeat(5000));
    let id_big = inject_text(&daemon, &big, now_ms(), "dev-a");
    let r = clip_list(&c, "history", "text", "", 0, 60).await;
    let card = r["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == json!(id_big))
        .unwrap()
        .clone();
    assert_eq!(
        card["text"].as_str().map(str::len),
        Some(4096),
        "list 页 text 恰前 4096 字节: {}",
        card["text"].as_str().unwrap().len()
    );
    assert_eq!(card["text"], json!(format!("{}{}", "契约长文:", "x".repeat(4083))));
    assert_eq!(card["text_truncated"], json!(true));

    // get:全文 5013 字节,无截断键
    let full = call(&c, "clipboard.get", json!({ "id": id_big })).await.unwrap();
    assert_eq!(full["text"], json!(big), "get 回完整全文");
    assert_eq!(full["text"].as_str().map(str::len), Some(5013));
    assert!(full.get("text_truncated").is_none(), "get 无预览截断键");

    // 文件条目 get:与 list 同形(无 text 键)
    let id_file = inject_file(&daemon, "样本.png", now_ms(), "dev-a", b"jpeg");
    let full = call(&c, "clipboard.get", json!({ "id": id_file })).await.unwrap();
    assert_eq!(full["kind"], "files");
    assert!(full.get("text").is_none());
    assert_eq!(full["files"][0]["name"], json!("样本.png"));

    // 未知 id 业务错误
    let e = call(&c, "clipboard.get", json!({ "id": "不存在" })).await.unwrap_err();
    assert_eq!(e.code, 1);
    assert_eq!(e.message, "条目不存在: 不存在");

    daemon.shutdown().await.unwrap();
}

/// capture 开关(R1 重裁定默认 ON):默认开 → set 关翻面 → 落盘 →
/// 跨重启持久(重启回读 false)。
#[tokio::test]
async fn capture_switch_defaults_on_and_persists_across_restart() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();

    let r = call(&c, "clipboard.capture_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": true }), "默认 ON(R1 重裁定)");

    let r = call(&c, "clipboard.capture_set", json!({ "enabled": false })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));
    let r = call(&c, "clipboard.capture_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": false }));

    // 落盘:settings.json 含 snake_case 键(Settings 无 rename_all)
    let body = std::fs::read_to_string(home.path().join("settings.json")).unwrap();
    assert!(body.contains("\"clipboard_capture\": false"), "落盘断言: {body}");

    // 参数校验 -32602
    let e = call(&c, "clipboard.capture_set", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);
    let e = call(&c, "clipboard.capture_set", json!({ "enabled": "开" })).await.unwrap_err();
    assert_eq!(e.code, -32602);

    // 跨重启持久:客户端句柄先弃(Windows 命名管道名随打开的客户句柄
    // 存续——不弃则 daemon2 同名重绑超时,contract_golden 收摊节同款纪律),
    // 再收摊重开同 home,get false
    drop(c);
    daemon.shutdown().await.unwrap();
    let daemon2 = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c2 = IpcClient::connect(home.path()).await.unwrap();
    let r = call(&c2, "clipboard.capture_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": false }), "重启后开关持久");
    daemon2.shutdown().await.unwrap();
}

/// sync 开关(R1 新增,默认 OFF):默认关 → set 开翻面 → 落盘 → 跨重启
/// 持久;参数校验 -32602。
#[tokio::test]
async fn sync_switch_defaults_off_and_persists_across_restart() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();

    let r = call(&c, "clipboard.sync_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": false }), "默认 OFF(R1)");

    let r = call(&c, "clipboard.sync_set", json!({ "enabled": true })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));
    let r = call(&c, "clipboard.sync_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": true }));

    let body = std::fs::read_to_string(home.path().join("settings.json")).unwrap();
    assert!(
        body.contains("\"clipboard_sync_to_system\": true"),
        "落盘断言: {body}"
    );

    let e = call(&c, "clipboard.sync_set", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);
    let e = call(&c, "clipboard.sync_set", json!({ "enabled": "开" })).await.unwrap_err();
    assert_eq!(e.code, -32602);

    drop(c);
    daemon.shutdown().await.unwrap();
    let daemon2 = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c2 = IpcClient::connect(home.path()).await.unwrap();
    let r = call(&c2, "clipboard.sync_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": true }), "重启后开关持久");
    daemon2.shutdown().await.unwrap();
}

/// 粘贴传输窗口 RPC 面(R3 新增,离线稳态单 daemon):
/// - claim:文件条目 → files[{name,size}]/total_size/origin 三面(origin
///   name 回退 id:离线无设备目录快照);文字条目/未知 id 业务错;参数
///   校验 -32602;
/// - transfer_start:未登录 + 合法绝对目录 → 业务错「未登录」(校验序
///   = dir 非法先于登录);非法目录 → 业务错「dir 非法」;文字条目 →
///   业务错;未知 id → 业务错;参数校验 -32602;
/// - transfer_window_ack:恒 `{ok:true}`(槽空 = 无观察面空转)。
// 平台无关绝对路径常量(transfer_start 校验面只看绝对形态,不触盘)。
const ABS_DEST: &str = if cfg!(windows) { "C:\\dest" } else { "/tmp/mtdss-v4p2-dest" };

#[tokio::test]
async fn transfer_window_arms_claim_start_ack() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();

    // 注入:一条文件条目(单文件,size=3)+ 一条文字条目(现实时标防
    // TTL 误触,api e2e 纪律)。
    let file_id = inject_file(&daemon, "传输样本.txt", now_ms(), "dev-远", b"t");
    let text_id = inject_text(&daemon, "契约文字", now_ms(), "dev-远");

    // claim:文件条目清单面
    let r = call(&c, "clipboard.transfer_claim", json!({ "entry_id": file_id }))
        .await
        .unwrap();
    assert_eq!(
        r["files"],
        json!([{ "name": "传输样本.txt", "size": 3, "path": "C:\\sync-e2e\\传输样本.txt", "is_dir": false }]),
        "清单=文件名+大小+路径(R4m/R4n 图标面): {r}"
    );
    assert_eq!(r["total_size"], json!(3));
    assert_eq!(r["origin_device"], json!("dev-远"));
    assert_eq!(
        r["origin_name"], json!("dev-远"),
        "设备目录快照缺席 → origin_name 回退 id"
    );
    assert_eq!(
        r["thumbs_n"],
        json!(1),
        "注入面带缩略图(inject_file 恒携一张): {r}"
    );

    // claim:文字条目 / 未知 id → 业务错;参数校验 -32602
    let e = call(&c, "clipboard.transfer_claim", json!({ "entry_id": text_id }))
        .await
        .unwrap_err();
    assert_eq!(e.code, 1);
    assert!(e.message.contains("不是文件类型"), "文案: {}", e.message);
    let e = call(&c, "clipboard.transfer_claim", json!({ "entry_id": "不存在的 id" }))
        .await
        .unwrap_err();
    assert_eq!(e.code, 1);
    assert_eq!(e.message, "条目不存在: 不存在的 id");
    let e = call(&c, "clipboard.transfer_claim", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);

    // transfer_start:非法目录(校验序先行)→ dir 非法业务错
    let e = call(
        &c,
        "clipboard.transfer_start",
        json!({ "entry_id": file_id, "target_dir": "relative/path" }),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, 1);
    assert!(e.message.contains("dir 非法"), "文案: {}", e.message);
    // 文字条目(合法目录)→ 业务错
    let e = call(
        &c,
        "clipboard.transfer_start",
        json!({ "entry_id": text_id, "target_dir": ABS_DEST }),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, 1);
    assert!(e.message.contains("不是文件类型"), "文案: {}", e.message);
    // 未知 id → 业务错
    let e = call(
        &c,
        "clipboard.transfer_start",
        json!({ "entry_id": "不存在的 id", "target_dir": ABS_DEST }),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, 1);
    // 合法目录 + 文件条目 + 未登录 → 业务错「未登录」(离线稳态)
    let e = call(
        &c,
        "clipboard.transfer_start",
        json!({ "entry_id": file_id, "target_dir": ABS_DEST }),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, 1);
    assert!(e.message.contains("未登录"), "文案: {}", e.message);
    // 参数校验 -32602(entry_id/target_dir 缺失)
    let e = call(&c, "clipboard.transfer_start", json!({ "entry_id": file_id }))
        .await
        .unwrap_err();
    assert_eq!(e.code, -32602);

    // ack:恒 ok(槽空空转)
    let r = call(&c, "clipboard.transfer_window_ack", json!({ "entry_id": file_id }))
        .await
        .unwrap();
    assert_eq!(r, json!({ "ok": true }));

    daemon.shutdown().await.unwrap();
}

/// capture_text(v4p2m 移动端前台捕获入库面,Kotlin 前台捕获经此入引擎
/// 库):入库装配镜像桌面 capture(build_text_entry,id=sha256(text)、
/// chars=UTF-16 码元、total_size=UTF-8 字节)→ current 页置顶、origin/
/// last 同源(捕获不翻归属——R4s make-newest 同裁定,离线 self 缺席回
/// 退空串)→ event.clipboard_changed 广播;幂等:同文重捕同 id 折叠不
/// 重复条目、事件照发(make_newest 同口径:捕获动作每次都发生,UI 刷
/// 新面必须到);空串/缺参 -32602;超帽(1 MiB+1)业务错——桌面 capture
/// 口径是**拒收不截断**(build_text_entry 超帽 None,capture.rs 注),
/// 恰帽必收(边界口径镜像 capture.rs 单测)。
#[tokio::test]
async fn capture_text_ingests_and_broadcasts() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let mut ev = c.events();
    // 无关旧条(时标回退 1s:捕获用现实 now,恒严格更新——api e2e 纪律)
    let _old = inject_text(&daemon, "旧条与捕获无关", now_ms().saturating_sub(1000), "dev-旧机");

    // 捕获入库:{ok:true};id = sha256(text) hex(内容寻址口径)
    let text = "移动端捕获";
    let r = call(&c, "clipboard.capture_text", json!({ "text": text }))
        .await
        .unwrap();
    assert_eq!(r, json!({ "ok": true }));
    let id = sha256_hex(text);

    // current 页顶部 = 该条(kind=text;置顶 = 时标降序首)
    let r = clip_list(&c, "current", "all", "", 0, 60).await;
    assert_eq!(r["total"], 2, "旧条 + 捕获条: {r}");
    assert_eq!(r["entries"][0]["id"], json!(id), "捕获条置顶: {r}");
    assert_eq!(r["entries"][0]["kind"], "text");
    assert_eq!(r["entries"][0]["text"], json!(text));
    // origin/last 同源:捕获不翻归属(条目级断言走 snapshot 原始面)
    let snap = daemon.clipboard_entries_snapshot();
    let entry = snap.iter().find(|e| e["id"] == json!(id)).expect("捕获条在场");
    assert_eq!(
        entry["originDevice"], entry["lastDevice"],
        "捕获不翻归属(origin = last = 捕获设备): {entry}"
    );

    // 事件广播:event.clipboard_changed ids=[id]
    let frame = wait_event(&mut ev, "event.clipboard_changed").await;
    assert_eq!(frame.params, json!({ "ids": [id] }), "捕获帧 ids: {frame:?}");

    // 幂等:同文重捕 → 条目数不变(同 id 折叠)、事件照发
    let n = daemon.clipboard_entry_ids().len();
    let r = call(&c, "clipboard.capture_text", json!({ "text": text }))
        .await
        .unwrap();
    assert_eq!(r, json!({ "ok": true }));
    assert_eq!(daemon.clipboard_entry_ids().len(), n, "同文重捕不重复条目");
    let frame2 = wait_event(&mut ev, "event.clipboard_changed").await;
    assert_eq!(frame2.params, json!({ "ids": [id] }), "重捕帧照发: {frame2:?}");

    // 空串与缺参 -32602
    let e = call(&c, "clipboard.capture_text", json!({ "text": "" }))
        .await
        .unwrap_err();
    assert_eq!(e.code, -32602, "空串应参数错: {e:?}");
    let e = call(&c, "clipboard.capture_text", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);

    // 超帽 1 MiB+1:业务错(帽口径;桌面 capture 拒收不截断)
    let e = call(&c, "clipboard.capture_text", json!({ "text": "a".repeat(1024 * 1024 + 1) }))
        .await
        .unwrap_err();
    assert_eq!(e.code, 1, "超帽应业务错: {e:?}");
    assert!(e.message.contains("捕获帽"), "帽文案: {}", e.message);

    // 恰帽必收(1 MiB 整);total_size = UTF-8 字节,ASCII 下 chars = 字节
    let exact = "b".repeat(1024 * 1024);
    let r = call(&c, "clipboard.capture_text", json!({ "text": exact }))
        .await
        .unwrap();
    assert_eq!(r, json!({ "ok": true }));
    let r = clip_list(&c, "history", "text", "", 0, 60).await;
    let card = r["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == json!(sha256_hex(&exact)))
        .expect("恰帽条目在场");
    assert_eq!(card["total_size"], json!(1024 * 1024), "total_size = UTF-8 字节: {card}");
    assert_eq!(card["chars"], json!(1024 * 1024), "ASCII: UTF-16 码元 = 字节: {card}");

    daemon.shutdown().await.unwrap();
}

/// capture_now(V4-3 T9 手动导入):测试 daemon(tray:false)无装配层
/// ——读面按未装配口径尝试(未装配 = wl 直读):无 compositor 的测试
/// 环境(WSL 裸 shell/CI 两平台)必业务错。词面按平台:Linux = 活动层
/// wl 读不中的「Wayland 剪切板读取失败」域(环境绑定词面,断言域词),
/// 非 Linux = 固定「手动导入不可用」面。真 compositor 的成功面(含
/// capture_get mode 字段)归实机轮(testvm PENDING-USER);装配面单测
/// = clipwayland 决策表。
///
/// **活 compositor 主机守卫**(评审 Important#1):WAYLAND_DISPLAY 在场
/// = 可能真读真机剪切板且系统板非空时 capture_now **真导入**(unwrap_err
/// 必错假设翻车)——与「测试零机器副作用」纪律相抵,env 门跳过(与
/// clipwayland 内联单测 wl_read_without_compositor 的同款守卫对齐);
/// 无 WAYLAND_DISPLAY(WSL 裸 shell/CI)无此面,照常钉业务错。非 Linux
/// 恒固定业务错面(零环境依赖),照常跑。
#[tokio::test]
async fn capture_now_without_assembled_layer_is_business_error() {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        eprintln!("skip: WAYLAND_DISPLAY 在场(活 compositor),capture_now 会触真板读取/导入");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();

    // mode 键整缺省(未装配 = 契约空面;capture_get 形状不变)
    let r = call(&c, "clipboard.capture_get", json!({})).await.unwrap();
    assert!(
        r.get("mode").is_none(),
        "未装配 daemon 的 capture_get 不得带 mode 键: {r}"
    );

    let e = call(&c, "clipboard.capture_now", json!({})).await.unwrap_err();
    assert_eq!(e.code, 1, "读不中应业务错: {e:?}");
    // Linux 词面域随环境三态(本测试不控 compositor 环境):无 wayland
    // socket =「Wayland 剪切板读取失败」;WSLg 等真 compositor + 空板 =
    // 「无可导入」;调用面包装词 =「手动导入失败」。
    #[cfg(target_os = "linux")]
    assert!(
        e.message.contains("Wayland 剪切板读取失败")
            || e.message.contains("无可导入")
            || e.message.contains("手动导入失败"),
        "Linux 词面域(读不中/空板): {}",
        e.message
    );
    #[cfg(not(target_os = "linux"))]
    assert!(
        e.message.contains("手动导入不可用"),
        "非 Linux 固定词面: {}",
        e.message
    );

    daemon.shutdown().await.unwrap();
}

/// system 两桥正身(V4-3 T11):headless **不 Err** 口径钉面——
/// system_files 恒回 `{files:[]}`(测试 daemon 无装配层:Linux wl 读不中
/// Err 折空表、mac 命令滞留超时折空表、Windows 常量空臂;**空 = 粘贴
/// no-op,不放大错误**,Windows 桥语义对齐);system_set_text 回入队收
/// 据 `{ok:true}`(通道满/层缺席静默弃,无观察面——真写行为由平台泵臂
/// 冒烟面消费,测试零机器副作用纪律)。活 compositor 主机守卫(capture_
/// now 同款):WAYLAND_DISPLAY 在场 = 真板真读可能非空(行为正确、非缺
/// 陷),只钉「不 Err + files 数组」形状不钉空。缺参/类型错 -32602。
#[tokio::test]
async fn system_files_headless_empty_and_set_text_enqueues() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();

    let r = call(&c, "clipboard.system_files", json!({})).await.unwrap();
    assert!(
        r.get("files").is_some_and(Value::is_array),
        "files 键整在场且为数组: {r}"
    );
    let headless = if cfg!(target_os = "linux") {
        std::env::var_os("WAYLAND_DISPLAY").is_none()
    } else {
        true
    };
    if headless {
        assert_eq!(r["files"], json!([]), "headless 恒空表不 Err: {r}");
    }

    let r = call(&c, "clipboard.system_set_text", json!({ "text": "契约文本" }))
        .await
        .unwrap();
    assert_eq!(r, json!({ "ok": true }), "入队收据: {r}");

    // 缺参 / 类型错 -32602
    let e = call(&c, "clipboard.system_set_text", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);
    let e = call(&c, "clipboard.system_set_text", json!({ "text": 3 }))
        .await
        .unwrap_err();
    assert_eq!(e.code, -32602);

    daemon.shutdown().await.unwrap();
}

/// 复制离线门(V4-3 终审 Important#2,RPC 位 unix cfg 门,linux 独有;
/// spec §6.4「复制时源离线 = 文件不入板 + toast」):headless 稳态(无目
/// 录快照 = 源设备按离线口径,state.device_online 同一读取面)下,远端
/// 源**文件**条目 copy = 业务错(文件不入板,词面钉「源设备离线」);
/// 远端源**文字**条目与本机源文件条目(local 字面)照常 ok——门只拦
/// 「文件+远端+离线」三交。Windows/macOS 臂不设门,本测试 cfg(linux)
/// 独占(全因子矩阵由 cmd.rs 纯函数单测覆盖,两 host 各自绿)。
#[cfg(target_os = "linux")]
#[tokio::test]
async fn copy_gate_blocks_remote_files_offline_source_only() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let ts = now_ms().saturating_sub(1000);

    // 正身:远端源文件条目 + 无目录快照(离线口径)→ 业务错
    let id = inject_file(&daemon, "远端.txt", ts, "dev-b", b"jpeg");
    let e = call(&c, "clipboard.copy", json!({ "id": id }))
        .await
        .unwrap_err();
    assert_eq!(e.code, 1, "业务错非参数错: {e:?}");
    assert!(e.message.contains("源设备离线"), "词面: {}", e.message);

    // 门只看文件臂:远端源文字条目照常 ok
    let tid = inject_text(&daemon, "远端文字", ts, "dev-b");
    let r = call(&c, "clipboard.copy", json!({ "id": tid })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));

    // 门只看远端源:本机源文件条目(local 字面)照常 ok
    let lid = inject_file(&daemon, "本地.txt", ts, "local", b"jpeg");
    let r = call(&c, "clipboard.copy", json!({ "id": lid })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));

    daemon.shutdown().await.unwrap();
}
