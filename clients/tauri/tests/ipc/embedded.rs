//! `start_embedded` 带起周期复查循环：嵌入进程启动后，快照跨过一个 `idle_timeout` 本机调用仍放行。

use crate::support::{Probe, guard, keychain, remote_probed, until, whoami};
use kxed::App;
use kxed_tauri::{DesktopOptions, SnapshotPlugin, start_embedded};
use serde_json::json;
use std::time::{Duration, Instant};
use tauri::Manager;
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

/// 循环每 `IDLE / 2` 复查一次，三次复查跨过 1.5 个 `IDLE`。
const IDLE: Duration = Duration::from_secs(1);

/// 嵌入进程读环境变量里的 `rpc.remote`，与示例应用同一条路径；这个用例是 `ipc` 里唯一写这两个变量的，其余用例的 `PluginHarness` 不读进程环境。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(unsafe_code)]
async fn start_embedded_keeps_the_snapshot_fresh_past_an_idle_timeout() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    // SAFETY: 本用例是 ipc 测试中唯一写这两个变量的用例，其余用例不读进程环境。
    unsafe {
        std::env::set_var("KXED__RPC__REMOTE", &address);
        std::env::set_var("KXED__RPC__LOCAL", "test.local.");
    }
    let mut context = mock_context::<MockRuntime, _>(noop_assets());
    context.config_mut().identifier = format!("dev.kxed.test.embedded{}", std::process::id());
    let app = mock_builder().build(context).unwrap();
    let handle = app.handle().clone();
    let dir = handle.path().app_local_data_dir().unwrap();
    let keychain = keychain();
    keychain.save("ann").unwrap();
    let snapshot = SnapshotPlugin::new()
        .trust_guard(guard())
        .idle_timeout(IDLE);
    let kxed = App::new().plugin(snapshot);

    let started = Instant::now();
    let desktop = start_embedded(kxed, &handle, keychain, DesktopOptions::new())
        .await
        .unwrap();
    let restored = probe.currents();
    assert!(restored >= 1, "restore fetched the snapshot");
    until(async || {
        assert_eq!(
            whoami(&desktop).await,
            Ok(json!("ann")),
            "the snapshot never lapses while the embedded loop runs"
        );
        probe.currents() >= restored + 3
    })
    .await;
    assert!(
        started.elapsed() > IDLE,
        "the loop ran past one idle timeout"
    );

    drop(desktop);
    drop(handle);
    drop(app);
    // SAFETY: 嵌入式实例已 drop，仅清理本用例独占的两个环境变量。
    unsafe {
        std::env::remove_var("KXED__RPC__REMOTE");
        std::env::remove_var("KXED__RPC__LOCAL");
    }
    until(async || std::fs::remove_dir_all(&dir).is_ok()).await;
    far.shutdown().await.unwrap();
}
