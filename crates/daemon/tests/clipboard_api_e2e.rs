//! 剪切板 IPC 面行为测试(V4-2 T7 七臂 + T8 评审裁定的 get 臂,daemon_basic
//! 同款:进程内单 daemon + IpcClient,离线稳态——各臂纯本地面,不涉
//! ctrl/信令):
//! - list:空仓双页、降序、current 每 last_device 最新投影、filter/q
//!   (不区分大小写子串)、offset/limit 分页(total=过滤后计数)、参数
//!   校验 -32602;text 预览帽(4 KiB 字节面字符边界切 + text_truncated);
//! - get:全文臂(text 完整无帽;文件条目与 list 同形;未知 id 业务错);
//! - thumb:b64 往返、越界/缺 blob/未知 id 的业务错误;
//! - confirm:置顶语义——同文不重复、last_device/last_copied_ms 翻新、
//!   event.clipboard_changed 广播、未知 id 业务错误;
//! - delete:墓碑落库(条目消失)+ 幂等(条目不在场同样 ok);
//! - import:pending 形态(真读取 Task 9 clipwin 接线);
//! - capture_get/set:默认 OFF(spec §1#12)、set 翻面、跨重启持久。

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
    assert_eq!(f["files"], json!([{ "name": "照片.PNG", "size": 3 }]));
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
async fn confirm_pins_and_broadcasts() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let mut ev = c.events();
    // 注入时标回退 1s:置顶 bump 到确认时刻的现实 now,恒严格更新(fold
    // 必变更)——同毫秒竞态(测试负载下注入与确认同拍)不构成测试输入。
    let ts = now_ms().saturating_sub(1000);
    let id = inject_text(&daemon, "置顶我", ts, "dev-旧机");

    let r = call(&c, "clipboard.confirm", json!({ "id": id })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));

    // 置顶语义:不重复、last_device 翻本机(未登录 fallback 空串)、
    // last_copied_ms 推进到现实时标
    let snap = daemon.clipboard_entries_snapshot();
    let entry = snap.iter().find(|e| e["id"] == json!(id)).expect("置顶后条目仍在场");
    assert_eq!(daemon.clipboard_entry_ids().len(), 1, "同文不重复");
    assert_eq!(entry["lastDevice"], "", "未登录 fallback 空设备串");
    let bumped = entry["lastCopiedMs"].as_u64().expect("毫秒时标");
    assert!(bumped > ts, "置顶翻到现实时标(严格晚于注入值): {bumped} > {ts}");

    // 广播:event.clipboard_changed ids=[id]
    let frame = wait_event(&mut ev, "event.clipboard_changed").await;
    assert_eq!(frame.params, json!({ "ids": [id] }), "确认帧 ids: {frame:?}");

    // 幂等重确认(紧贴同拍,store 折叠可能无变更):事件仍发——确认动作
    // 每次都发生(系统剪切板被写),UI 刷新面必须在(api.rs confirm 注)
    let r = call(&c, "clipboard.confirm", json!({ "id": id })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));
    let frame2 = wait_event(&mut ev, "event.clipboard_changed").await;
    assert_eq!(frame2.params, json!({ "ids": [id] }), "重确认帧照发: {frame2:?}");

    // 未知 id:业务错误
    let e = call(&c, "clipboard.confirm", json!({ "id": "无此条目" })).await.unwrap_err();
    assert_eq!(e.code, 1);
    // 参数缺 -32602
    let e = call(&c, "clipboard.confirm", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);
    daemon.shutdown().await.unwrap();
}

#[tokio::test]
async fn confirm_files_entry_ok() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let id = inject_file(&daemon, "资料.zip", now_ms(), "dev-a", b"jpeg");
    let r = call(&c, "clipboard.confirm", json!({ "id": id })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }), "文件条目确认 = 挂延迟渲染壳(Task 9 消费)");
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

#[tokio::test]
async fn import_returns_pending_shape() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();
    let r = call(&c, "clipboard.import", json!({})).await.unwrap();
    assert_eq!(
        r,
        json!({ "entry_id": Value::Null, "pending": true }),
        "本波 pending 形态(真读取 Task 9 接线)"
    );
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

#[tokio::test]
async fn capture_switch_defaults_off_and_persists_across_restart() {
    let home = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c = IpcClient::connect(home.path()).await.unwrap();

    let r = call(&c, "clipboard.capture_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": false }), "默认 OFF(spec §1#12)");

    let r = call(&c, "clipboard.capture_set", json!({ "enabled": true })).await.unwrap();
    assert_eq!(r, json!({ "ok": true }));
    let r = call(&c, "clipboard.capture_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": true }));

    // 落盘:settings.json 含 snake_case 键(Settings 无 rename_all)
    let body = std::fs::read_to_string(home.path().join("settings.json")).unwrap();
    assert!(body.contains("\"clipboard_capture\": true"), "落盘断言: {body}");

    // 参数校验 -32602
    let e = call(&c, "clipboard.capture_set", json!({})).await.unwrap_err();
    assert_eq!(e.code, -32602);
    let e = call(&c, "clipboard.capture_set", json!({ "enabled": "开" })).await.unwrap_err();
    assert_eq!(e.code, -32602);

    // 跨重启持久:客户端句柄先弃(Windows 命名管道名随打开的客户句柄
    // 存续——不弃则 daemon2 同名重绑超时,contract_golden 收摊节同款纪律),
    // 再收摊重开同 home,get true
    drop(c);
    daemon.shutdown().await.unwrap();
    let daemon2 = Daemon::start(home.path(), opts(home.path())).await.unwrap();
    let c2 = IpcClient::connect(home.path()).await.unwrap();
    let r = call(&c2, "clipboard.capture_get", json!({})).await.unwrap();
    assert_eq!(r, json!({ "enabled": true }), "重启后开关持久");
    daemon2.shutdown().await.unwrap();
}
