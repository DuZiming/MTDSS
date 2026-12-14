//! 系统通知(接收完成提醒,M3c Task 5):notify-rust 的一发即忘封装。
//!
//! `notify_one` 是同步签名、异步语义:通知在专属线程里发出,调用方
//! (常驻接收循环)不因平台通知后端(WinRT toast / DBus)的阻塞或缺失
//! 受阻,也不在 reactor 线程上做阻塞系统调用。headless/无桌面会话/无
//! 总线(bus)环境下 notify-rust 失败仅 warn——通知是锦上添花,绝不
//! 反噬接收主链路。
//!
//! **单例 worker(V4-1b T7,建票票池新增①)**:通知经进程级一条
//! 'mtdss-notify' 线程串行发出(mpsc 队列;线程 COM 初始化恰一次)——
//! V4-1 T3 前形为「每通知一线程」。**假说证伪记录(2026-11-30)**:单
//! 线程化并未消除崩溃——全量 ctrl_e2e toast 真跑(env 门本地摘除复现
//! T3 条件)仍 0xc0000005 崩(多测通过后跑程中段);「多 notify 线程
//! 并发拓扑」假说不成立,根因在 windows-core 0.62 的 WinRT toast 链
//! 本体(升级/深查留根因余员票)。单例 worker 仍落地:结构更简(一线程
//! 串行)、WinRT 面暴露面最小化,生产语义不变(一发即忘;队列极浅)。
//!
//! **测试构建门**(cfg(test) 空体,先例 = lib 的 sweep_legacy_
//! autostart_registry 测试构建门):测试进程本就不该弹系统 toast(桌面
//! 副作用不进测试进程);集成测试(tests/*.rs)链接的 lib 是**生产构建**,
//! cfg 门罩不到——env 门由测试基建(`spawn_test_server_with`)在起任何
//! daemon 前预置(`MTDSS_TEST_DISABLE_NOTIFY=1`),其后 spawn 的 mtdssd
//! 子进程随环境继承同罩(V4-1 T3 实测教训)。worker 机制本体(通道/
//! 线程)在测试构建照常编译——`deliver_note` 测试臂 = 记录不弹
//! ([`tests::notify_worker_serializes_and_delivers`] 直驱通道钉面)。

use std::sync::OnceLock;

/// 通知队列载荷((title, body);进程级单通道)。
type NoteMsg = (String, String);

/// 通道单例(首用即建线程;OnceLock 单向)。
static NOTIFY_TX: OnceLock<std::sync::mpsc::Sender<NoteMsg>> = OnceLock::new();

/// 进程级通知通道(首用建 'mtdss-notify' 单例线程;通道对端死亡 =
/// 后续 send Err 由调用方 warn 降级,通知可丢面)。
fn notify_channel() -> &'static std::sync::mpsc::Sender<NoteMsg> {
    NOTIFY_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<NoteMsg>();
        let spawned = std::thread::Builder::new()
            .name("mtdss-notify".into())
            .spawn(move || {
                while let Ok((title, body)) = rx.recv() {
                    // 终审#8:单枚 toast panic 不得打死 worker(旧每通知一线程
                    // 形的逐枚隔离在此恢复;catch_unwind 后通道继续消费,
                    // 进程级通知面不因一枚异常终身失效)
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        deliver_note(&title, &body);
                    }));
                }
            });
        if let Err(e) = spawned {
            tracing::warn!(%e, "通知线程创建失败,通道成孤儿(通知可丢面)");
        }
        tx
    })
}

/// 通知投递(单例线程内串行;生产 = notify-rust 一发即忘,失败仅 warn;
/// 测试 = 记录臂,不触平台通知后端)。R4g 用户钦定改进:
/// - `app_name("Synshu")` — 通知卡以 Synshu 为来源(非 Rust 默认)
/// - 自动从 exe 同目录探测 .ico(安装布局 brand/exported 命名),
///   在场即 `.icon()`(Windows toast app logo;缺席仅跳过不拦)
#[cfg(not(test))]
fn deliver_note(title: &str, body: &str) {
    let mut n = notify_rust::Notification::new();
    // app_id(AUMID)是 notify-rust 的 Windows 专属方法(Linux 无此面,
    // R4g 引入时未过 Linux 编译——本行平台门控;Linux 归属由桌面通知
    // summary 自带,无 PowerShell 回退面)
    #[cfg(windows)]
    {
        n.app_id(TOAST_AUMID);
    }
    n.summary(title).body(body);
    if let Some(icon) = find_app_icon() {
        n.icon(icon.to_string_lossy().as_ref());
    }
    if let Err(e) = n.show() {
        tracing::warn!(%e, "系统通知发送失败(headless/无总线为预期路径)");
    }
}

/// toast 归属 AUMID(R4g app_id 直通 CreateToastNotifierWithId;R4i 起
/// 启动时幂等注册到 HKCU,卡片 DisplayName/IconUri 由此解析)。
#[cfg_attr(any(test, not(windows)), allow(dead_code))] // 测试臂/非 Windows 无消费面;Windows 生产 lib.rs 启动臂消费
pub(crate) const TOAST_AUMID: &str = "com.mtdss.ui";

/// AUMID 注册(R4i,通知卡归属面):app_id 只是把 AUMID 递给 toast
/// 平台;**未注册**的 AUMID 无 DisplayName/IconUri,卡片归属回退
/// (现场实测显示 Windows PowerShell)。daemon 启动时幂等写
/// `HKCU\Software\Classes\AppUserModelId\com.mtdss.ui`(DisplayName
/// = Synshu;IconUri = exe 同目录 .ico 探测命中即带,URI 形态、空格
/// 百分号编码)——Win32 未打包应用拥有 toast 归属的标准路径。失败仅
/// warn(通知可发,归属面降级),绝不反噬启动。
#[cfg(all(windows, not(test)))]
pub(crate) fn ensure_aumid_registered() {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegSetValueExW, HKEY_CURRENT_USER, REG_SZ,
    };
    fn set_sz(hkey: windows_sys::Win32::System::Registry::HKEY, name: &str, val: &str) -> bool {
        let wn: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let wv: Vec<u16> = val.encode_utf16().chain(std::iter::once(0)).collect();
        let hr = unsafe {
            RegSetValueExW(
                hkey,
                wn.as_ptr(),
                0,
                REG_SZ,
                wv.as_ptr().cast::<u8>(),
                (wv.len() * 2) as u32,
            )
        };
        if hr != ERROR_SUCCESS {
            tracing::warn!(name, code = hr, "AUMID 注册值写入失败(通知归属降级)");
            return false;
        }
        true
    }
    let subkey = format!("Software\\Classes\\AppUserModelId\\{TOAST_AUMID}");
    let wsub: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = std::ptr::null_mut();
    let hr = unsafe { RegCreateKeyW(HKEY_CURRENT_USER, wsub.as_ptr(), &mut hkey) };
    if hr != ERROR_SUCCESS {
        tracing::warn!(code = hr, "AUMID 注册键创建失败(通知归属降级)");
        return;
    }
    let mut ok = set_sz(hkey, "DisplayName", "Synshu");
    if let Some(icon) = find_app_icon() {
        let uri = format!(
            "file:///{}",
            icon.to_string_lossy().replace('\\', "/").replace(' ', "%20")
        );
        ok &= set_sz(hkey, "IconUri", &uri);
    }
    unsafe { RegCloseKey(hkey) };
    if ok {
        tracing::info!(aumid = TOAST_AUMID, "toast AUMID 已注册(DisplayName=Synshu)");
    }
}

/// 非 Windows / 测试构建空体(通知归属面仅生产 Windows)。
#[cfg(any(not(windows), test))]
#[allow(dead_code)] // 消费面 = lib.rs 启动臂(cfg(not(test)));测试构建空体无读取点
pub(crate) fn ensure_aumid_registered() {}

/// 探测应用图标(R4g):从当前 exe 出发按安装/开发两种布局找 .ico。
#[cfg(not(test))]
fn find_app_icon() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    // 安装布局:与 exe 同目录的任意 .ico
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        if entry.path().extension().map(|e| e.eq_ignore_ascii_case("ico")).unwrap_or(false) {
            return Some(entry.path());
        }
    }
    // 开发布局:向上找 brand/exported/*.ico
    for ancestor in dir.ancestors().skip(1) {
        let brand = ancestor.join("brand").join("exported");
        if let Ok(entries) = std::fs::read_dir(&brand) {
            for entry in entries.flatten() {
                if entry.path().extension().map(|e| e.eq_ignore_ascii_case("ico")).unwrap_or(false) {
                    return Some(entry.path());
                }
            }
        }
    }
    None
}

/// 测试投递臂(记录面;worker 机制单测的数据源)。
#[cfg(test)]
fn deliver_note(title: &str, body: &str) {
    TEST_DELIVERED
        .lock()
        .unwrap()
        .push((title.to_string(), body.to_string()));
}

/// 测试投递记录(worker 串行/计数断言面)。
#[cfg(test)]
static TEST_DELIVERED: std::sync::Mutex<Vec<(String, String)>> =
    std::sync::Mutex::new(Vec::new());

/// 发一条系统通知:队列投递(单例线程串行发出,调用方零阻塞零线程创建)。
#[cfg(not(test))]
pub(crate) fn notify_one(title: &str, body: &str) {
    // 测试进程门(集成测试链路):`cfg(test)` 只罩单测目标——集成测试
    // (tests/*.rs)链接的 lib 是**生产构建**,cfg 门罩不到;env 门由测试
    // 基建(`spawn_test_server`)在起任何 daemon 前预置,其后 spawn 的
    // mtdssd 子进程随环境继承同罩(V4-1 T3 实测教训,见模块注)。
    if test_notify_disabled() {
        tracing::debug!(title, "测试进程:系统通知门掉(MTDSS_TEST_DISABLE_NOTIFY)");
        return;
    }
    match notify_channel().send((title.to_string(), body.to_string())) {
        Ok(()) => {}
        Err(e) => tracing::warn!(%e, "通知队列投递失败(worker 已亡?),本条通知丢弃"),
    }
}

/// 测试构建空体(见模块注「测试构建门」):调用面照常编译,不弹系统
/// toast、不触通知队列(worker 机制由专属单测直驱)。
#[cfg(test)]
pub(crate) fn notify_one(_title: &str, _body: &str) {
    tracing::debug!("测试构建:系统通知门掉(notify-rust 全量负载崩,见模块注)");
}

/// 测试进程判定(env 一次性读定;`MTDSS_TEST_DISABLE_NOTIFY=1` = 门)。
#[cfg_attr(test, allow(dead_code))] // 消费面 = cfg(not(test)) 生产体;测试构建置空体不用
fn test_notify_disabled() -> bool {
    static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| std::env::var("MTDSS_TEST_DISABLE_NOTIFY").ok().as_deref() == Some("1"))
}

// ---------- 测试面 ----------

#[cfg(test)]
mod tests {
    use super::*;

    /// 单例 worker 机制钉面(T7):通道投递 → 单线程串行消费(deliver_note
    /// 测试臂记录);计数与顺序保真。生产 notify_one 在测试构建为空体,
    /// 测试直驱通道(与生产同缝)。
    #[test]
    fn notify_worker_serializes_and_delivers() {
        let tx = notify_channel();
        for i in 0..8 {
            tx.send((format!("t{i}"), format!("b{i}"))).expect("投递");
        }
        // 轮询等待全量投递(worker 异步消费;10s 兜底)
        let dl = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while TEST_DELIVERED.lock().unwrap().len() < 8 {
            assert!(
                std::time::Instant::now() < dl,
                "worker 10s 未消费完(悬挂面)"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let got = TEST_DELIVERED.lock().unwrap().clone();
        let titles: Vec<String> = got.iter().map(|(t, _)| t.clone()).collect();
        assert_eq!(
            titles,
            vec!["t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7"],
            "串行消费保序(FIFO)"
        );
    }
}
