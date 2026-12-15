//! 门内 FUSE e2e(V4-3 T7,spec §6.4):env 门 `MTDSS_FUSE_TESTS=1` 且
//! `/dev/fuse` 在场才跑(本机 WSL2 Ubuntu 22.04 实测可跑;T0 spike 同环
//! 境实证挂载/流式读/卸载/自愈机制层)。四臂:
//! - **静态臂**:真挂载(local 文件条目:平铺 + 嵌套名 + 重名)→
//!   readdir/嵌套路径读/字节级对拍(≥2MiB 块界大文件)→ 同条目幂等
//!   ensure_mounted(单挂载面);
//! - **EIO 超时臂**:origin 设备离线(远端 ctrl 源)→ read 落 EIO,
//!   30s 有界上界(注入缩时验证诚实失败);
//! - **evict 臂**:条目即刻摘除 → 路径即刻 ENOENT + 幂等;
//! - **卸载零残留**:`shutdown_unmount` → /proc/mounts 无残留 +
//!   startup_heal 幂等冒烟。
//!
//! 测试经 `Daemon::start`(tempdir home)起真 daemon——挂载根
//! `{home}/clipfuse/`,与生产装配同构;条目经 doc(hidden) 直驱缝注入。
//!
//! 用例互斥:clipfuse 簿册与 /proc/mounts 进程级共享(挂载表/全量卸载
//! 是全局面),三用例持同一把锁串行;worker_threads = 2(clipboard e2e
//! 同款预算纪律)。
#![cfg(target_os = "linux")]

use std::io::Read as _;
use std::io::Seek as _;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mtdss_daemon::{clipfuse, Daemon, DaemonOpts};

/// 用例互斥锁(挂载簿册/proc 表进程级共享面)。
static CASE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 门:env + /dev/fuse + 退路门(三者齐备才做真挂载;缺席 = 跳过留痕)。
fn gate_ready() -> bool {
    let env_on = std::env::var("MTDSS_FUSE_TESTS").ok().as_deref() == Some("1");
    let dev = Path::new("/dev/fuse").exists();
    let tool = clipfuse::file_paste_available();
    if !(env_on && dev && tool) {
        eprintln!("skip: gate env_on={env_on} dev_fuse={dev} fusermount3={tool}");
        return false;
    }
    true
}

/// EIO 臂的缩时注入(env 只影响本进程内 clipfuse 读;静态臂本地读毫秒
/// 级,远小于此界,互不干扰)。
const SHORT_TIMEOUT_MS: &str = "1500";

/// 临时 home + 显式 recv_dir 的启动选项(不碰真实 mtdss home;
/// clipboard_serve_e2e 同款)。
fn opts(home: &Path) -> DaemonOpts {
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

/// 本机时钟(Unix 毫秒)。
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// /proc/mounts 中 clipfuse 挂载行清单(残留断言面)。
fn clipfuse_mounts() -> Vec<String> {
    std::fs::read_to_string("/proc/mounts")
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains("clipfuse"))
        .map(str::to_owned)
        .collect()
}

/// 本测试 home 域内的 clipfuse 挂载行(断言按 tempdir 收窄——中途失败
/// 的用例会把挂载泄进内核(spike F3 同型残留),跨用例/跨轮互不见面)。
fn clipfuse_mounts_under(home: &Path) -> Vec<String> {
    let prefix = format!("{}/clipfuse", home.to_string_lossy().trim_end_matches('/'));
    let prefix_deep = format!("{prefix}/");
    clipfuse_mounts()
        .into_iter()
        .filter(|l| {
            l.split(' ')
                .nth(1)
                .is_some_and(|mp| mp == prefix.as_str() || mp.starts_with(prefix_deep.as_str()))
        })
        .collect()
}

/// 开场清扫:全量强卸既有 clipfuse 挂载(往轮失败泄漏面;本测试族在
/// WSL/testvm 上独占该挂载面,与生产 startup_heal 同语义 -u -z)并轮询
/// 至清空(WSL 卸载后挂载表异步清空,spike 实测 ~1s)。
fn cleanup_all_clipfuse_mounts() {
    for line in clipfuse_mounts() {
        let Some(mp) = line.split(' ').nth(1) else { continue };
        let mp = mp.replace("\\040", " ");
        let _ = std::process::Command::new("fusermount3")
            .args(["-u", "-z"])
            .arg(&mp)
            .output();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if clipfuse_mounts().is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    panic!("开场清扫失败:既有 clipfuse 挂载 5s 未清空: {:?}", clipfuse_mounts());
}

/// 等待本 home 域挂载清空(卸载 → mtab 异步清空面;≤5s)。
fn wait_scoped_clear(home: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if clipfuse_mounts_under(home).is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    panic!(
        "挂载 5s 未清空: {:?}",
        clipfuse_mounts_under(home)
    );
}

/// 静态臂 + 卸载零残留(合并一具:静态臂收尾即卸载断言,少起一 daemon)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mount_read_then_unmount_zero_residue() {
    let _case = CASE_LOCK.lock().await;
    if !gate_ready() {
        return;
    }
    cleanup_all_clipfuse_mounts();
    let dir = tempfile::tempdir().expect("临时 home");
    let daemon = Daemon::start(dir.path(), opts(dir.path()))
        .await
        .expect("daemon 启动");
    // 大文件恰跨 2MiB 块界(块机制多块拼段面)+ 小文件字节级对拍
    let big: Vec<u8> = (0..(2 * 1024 * 1024 + 8192u32)).map(|i| (i % 251) as u8).collect();
    let small = b"clipfuse-static-arm-bytes\n".to_vec();
    let big_path = dir.path().join("big.bin");
    let small_path = dir.path().join("small.txt");
    std::fs::write(&big_path, &big).expect("写大源件");
    std::fs::write(&small_path, &small).expect("写小源件");

    // 平铺 + 嵌套名 + 重名:树映射经内核真面目(第 4 行与第 2 行同名
    // 异源 → 消歧 small-2.txt)
    let files: Vec<(&str, &str, u64, i64)> = vec![
        (big_path.to_str().expect("utf8"), "big.bin", big.len() as u64, 1700000000000),
        (small_path.to_str().expect("utf8"), "small.txt", small.len() as u64, 1700000000000),
        (small_path.to_str().expect("utf8"), "nested/deep/small.txt", small.len() as u64, 1700000000001),
        (small_path.to_str().expect("utf8"), "small.txt", small.len() as u64, 1700000000002),
    ];
    let paths = daemon
        .clipfuse_ensure_mounted("local", now_ms(), &files)
        .expect("local 条目应挂载(退路门已过,源在场)");
    assert_eq!(paths.len(), 4, "路径表按条目序全量返回");

    let mountpoint = paths[0].parent().expect("挂载点为各文件父目录").to_path_buf();
    assert_eq!(
        mountpoint.parent().expect("clipfuse 根"),
        dir.path().join("clipfuse"),
        "挂载点 = {{home}}/clipfuse/<短码>: {}",
        mountpoint.display()
    );
    assert_eq!(
        mountpoint.file_name().and_then(|n| n.to_str()).map(str::len),
        Some(12),
        "挂载目录名 = 条目 id 短码(12 字符)"
    );
    // 恰一枚挂载;同条目幂等 ensure_mounted 不加挂载(按本 home 域收窄)
    let m0 = clipfuse_mounts_under(dir.path());
    assert_eq!(m0.len(), 1, "恰一枚 clipfuse 挂载: {m0:?}");
    let paths2 = daemon.clipfuse_ensure_mounted("local", now_ms(), &files).expect("幂等再取");
    assert_eq!(paths2, paths, "幂等返回同路径表");
    assert_eq!(clipfuse_mounts_under(dir.path()).len(), 1, "幂等不新增挂载");

    // readdir:平铺名 + 嵌套目录名 + 消歧名在列
    let mut names: Vec<String> = std::fs::read_dir(&mountpoint)
        .expect("readdir 根")
        .map(|e| e.expect("条目").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec!["big.bin", "nested", "small-2.txt", "small.txt"],
        "根面(重名消歧 small-2.txt;字节序 '-'<'.' 在前): {names:?}"
    );
    let nested: Vec<String> = std::fs::read_dir(mountpoint.join("nested").join("deep"))
        .expect("readdir 嵌套")
        .map(|e| e.expect("条目").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(nested, vec!["small.txt"], "嵌套目录面");

    // 元数据:size 取条目快照
    let md = std::fs::metadata(&paths[0]).expect("getattr 大件");
    assert_eq!(md.len(), big.len() as u64, "size = 条目快照");

    // 字节级读对拍:小件整读 + 大件整读(跨块界多块拼段)
    let mut got = Vec::new();
    std::fs::File::open(&paths[1]).expect("open 小件").read_to_end(&mut got).expect("读小件");
    assert_eq!(got, small, "小件字节级一致");
    let mut f = std::fs::File::open(&paths[0]).expect("open 大件");
    let mut big_got = Vec::with_capacity(big.len());
    f.read_to_end(&mut big_got).expect("整读大件(块拼段)");
    assert_eq!(big_got, big, "大件跨块界字节级一致");
    // 定点读(seek 落第二块起点)
    let mut window = vec![0u8; 4096];
    f.seek(std::io::SeekFrom::Start(2 * 1024 * 1024)).expect("seek 块界");
    f.read_exact(&mut window).expect("定点读 4KiB");
    assert_eq!(window, big[2 * 1024 * 1024..2 * 1024 * 1024 + 4096], "块界后窗口字节精确");

    // 卸载零残留(WSL mtab 异步清空 → 轮询)
    clipfuse::shutdown_unmount();
    wait_scoped_clear(dir.path());
    assert!(
        clipfuse_mounts_under(dir.path()).is_empty(),
        "卸载后 /proc/mounts 零残留"
    );
    let enoent = std::fs::metadata(&paths[1]).expect_err("文件应不可见(挂载已卸)");
    assert_eq!(enoent.raw_os_error(), Some(2), "路径即刻 ENOENT,实得 {enoent}");
    // 自愈幂等冒烟:净表上 heal 为无害 no-op
    clipfuse::startup_heal(dir.path());
    assert!(clipfuse_mounts_under(dir.path()).is_empty(), "heal 后仍零残留");

    daemon.shutdown().await.expect("daemon 收口");
}

/// EIO 超时臂:origin 设备离线(未登录 daemon → 远端 ctrl 源必败)→
/// read EIO;注入缩时,断言有界(<30s 生产界 + 余量)与 errno = EIO。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fuse_eio_read_is_bounded_and_maps_to_eio() {
    let _case = CASE_LOCK.lock().await;
    if !gate_ready() {
        return;
    }
    cleanup_all_clipfuse_mounts();
    std::env::set_var("MTDSS_TEST_FUSE_READ_TIMEOUT_MS", SHORT_TIMEOUT_MS);
    let dir = tempfile::tempdir().expect("临时 home");
    let daemon = Daemon::start(dir.path(), opts(dir.path()))
        .await
        .expect("daemon 启动");
    // 设备名非 local 且未登录(self_id = None)→ 远端源装配(廉价,不触网)
    let files: Vec<(&str, &str, u64, i64)> =
        vec![("/remote/dir/gone.txt", "gone.txt", 4096, 1700000000000)];
    let paths = daemon
        .clipfuse_ensure_mounted("dev-offline", now_ms(), &files)
        .expect("远端条目挂载应成(源装配廉价;读时才触网)");
    let target = &paths[0];

    let t0 = Instant::now();
    let r = std::fs::File::open(target).and_then(|mut f| {
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).map(|_| buf)
    });
    let elapsed = t0.elapsed();
    match r {
        Err(e) => {
            assert_eq!(e.raw_os_error(), Some(5), "内核 read 应映 EIO(5),实得 {e}");
            assert!(
                elapsed < Duration::from_secs(30),
                "读失败必须有界(spec §6.4 30s 上界),实耗 {elapsed:?}"
            );
            println!("EIO 臂: {elapsed:?} 内诚实失败(注入超时 {SHORT_TIMEOUT_MS}ms)");
        }
        Ok(buf) => panic!("离线源读不应成功: {} 字节", buf.len()),
    }

    clipfuse::shutdown_unmount();
    wait_scoped_clear(dir.path());
    assert!(clipfuse_mounts_under(dir.path()).is_empty(), "收口零残留");
    daemon.shutdown().await.expect("daemon 收口");
    std::env::remove_var("MTDSS_TEST_FUSE_READ_TIMEOUT_MS");
}

/// evict 臂:真条目即刻摘除 → 路径即刻 ENOENT、挂载表清空;未知条目
/// 幂等 false(T8+/store 墓碑/轮出接线的生产原语)。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn evict_removes_mount_and_paths_immediately() {
    let _case = CASE_LOCK.lock().await;
    if !gate_ready() {
        return;
    }
    cleanup_all_clipfuse_mounts();
    let dir = tempfile::tempdir().expect("临时 home");
    let daemon = Daemon::start(dir.path(), opts(dir.path()))
        .await
        .expect("daemon 启动");
    let small = b"evict-arm\n".to_vec();
    let p = dir.path().join("ev.txt");
    std::fs::write(&p, &small).expect("写源件");
    let files: Vec<(&str, &str, u64, i64)> =
        vec![(p.to_str().expect("utf8"), "ev.txt", small.len() as u64, 1700000000000)];
    let paths = daemon
        .clipfuse_ensure_mounted("local", now_ms(), &files)
        .expect("挂载应成");
    assert!(paths[0].exists(), "挂载后路径可见");
    assert_eq!(clipfuse_mounts_under(dir.path()).len(), 1, "恰一枚挂载");

    assert!(!clipfuse::evict("nonexistent-entry-id"), "未知条目 evict = false(幂等)");
    assert!(
        daemon.clipfuse_evict("local", now_ms(), &files),
        "真条目 evict = true(簿册内有此挂载)"
    );
    assert!(!paths[0].exists(), "摘除后路径即刻 ENOENT");
    wait_scoped_clear(dir.path());
    assert!(clipfuse_mounts_under(dir.path()).is_empty(), "摘除后零残留");
    assert!(!daemon.clipfuse_evict("local", now_ms(), &files), "再 evict 幂等 false");

    daemon.shutdown().await.expect("daemon 收口");
}
