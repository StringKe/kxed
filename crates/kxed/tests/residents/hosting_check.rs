//! 本 binary 声明了 `#[resident]`：关掉 Task 执行面却保留 Resident hosting 的配置，预检与 `start` 必须给出同一条错误，
//! 构建期与 ExecStartPre 的预检才拦得住它；同时关掉 hosting 时两边都放行。

use kxed::{App, ConfigLoader, RuntimeConfig};

const HOSTING_ERROR: &str = "residents.hosting.enabled requires tasks.execution.enabled";

fn runtime(hosting: bool) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing();
    for path in [
        "server.http.bind",
        "fabric.cluster.bind",
        "fabric.gossip.bind",
    ] {
        loader = loader.with_override(path, "127.0.0.1:0").unwrap();
    }
    let loader = loader
        .with_override("tasks.execution.enabled", false)
        .unwrap()
        .with_override("residents.hosting.enabled", hosting)
        .unwrap();
    RuntimeConfig::from_repository(loader.load().unwrap()).unwrap()
}

#[tokio::test]
async fn hosting_without_task_execution_fails_the_config_check_like_start() {
    let report = App::new().runtime_config(runtime(true)).check_config();
    let listed = report
        .errors
        .iter()
        .filter(|error| error.contains(HOSTING_ERROR));
    assert_eq!(listed.count(), 1, "{report}");

    let started = App::new().runtime_config(runtime(true)).start().await;
    let message = started.err().expect("start fails").to_string();
    assert!(message.contains(HOSTING_ERROR), "{message}");
}

#[tokio::test]
async fn disabling_hosting_without_task_execution_passes_both() {
    let report = App::new().runtime_config(runtime(false)).check_config();
    assert!(report.is_ok(), "{report}");

    let running = App::new()
        .runtime_config(runtime(false))
        .start()
        .await
        .expect("start succeeds");
    running.shutdown().await.unwrap();
}
