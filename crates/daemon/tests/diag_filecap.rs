//! 【诊断专用,勿提交】文件捕获链:tray:true daemon + Set-Clipboard -Path
//! → 期待仓里出现文件条目。生产机实测:文件上板但零文件条目(文本条目正常)。

use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn diag_file_capture() {
    let home = tempfile::tempdir().unwrap();
    let f1 = home.path().join("diag-f1.txt");
    let f2 = home.path().join("diag-f2.txt");
    std::fs::write(&f1, b"file one").unwrap();
    std::fs::write(&f2, b"file two").unwrap();
    let opts = mtdss_daemon::DaemonOpts {
        recv_dir: home.path().join("inbox"),
        tray: true,
        authorized_roots: None,
        inbox_staging: None,
        inbox_publish: false,
        photo_serve: false,
        ctrl_tuning: None,
    };
    let daemon = mtdss_daemon::Daemon::start(home.path(), opts)
        .await
        .expect("daemon 起动");
    // 捕获默认 ON(新 home 无 settings.json → 字段级缺省 true),无需显式开

    let p1 = f1.to_string_lossy().to_string();
    let p2 = f2.to_string_lossy().to_string();
    let out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("Set-Clipboard -Path '{p1}','{p2}'"),
        ])
        .output()
        .unwrap();
    println!("Set-Clipboard status={} stderr={}", out.status, String::from_utf8_lossy(&out.stderr));

    for i in 0..20 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let ids = daemon.clipboard_entry_ids();
        println!("[{}ms] entries={:?}", i * 500, ids);
        if !ids.is_empty() {
            println!("捕获到 {} 条,PASS", ids.len());
            let _ = daemon.shutdown().await;
            return;
        }
    }
    panic!("10s 内零条目(文本基线先前已证通)——文件捕获链断");
}
