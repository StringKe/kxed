//! 本 binary 声明了 `#[resident]`：关掉 Task 执行面却保留 Resident hosting 的配置，预检与 `start` 必须给出同一条错误，
//! 构建期与 ExecStartPre 的预检才拦得住它；同时关掉 hosting 时两边都放行。

use kxed::config::ConfigLoader;
use kxed::App;

const HOSTING_ERROR: &str = "residents.hosting.enabled requires tasks.execution.enabled";

fn loader(hosting: bool) -> ConfigLoader {
    crate::support::ephemeral()
        .with_override("tasks.execution.enabled", false)
        .unwrap()
        .with_override("residents.hosting.enabled", hosting)
        .unwrap()
}

#[tokio::test]
async fn hosting_without_task_execution_fails_the_config_check_like_start() {
    let report = App::new().config(loader(true)).check_config();
    let listed = report
        .errors
        .iter()
        .filter(|error| error.contains(HOSTING_ERROR));
    assert_eq!(listed.count(), 1, "{report}");

    let started = App::new().config(loader(true)).start().await;
    let message = started.err().expect("start fails").to_string();
    assert!(message.contains(HOSTING_ERROR), "{message}");
}

#[tokio::test]
async fn disabling_hosting_without_task_execution_passes_both() {
    let report = App::new().config(loader(false)).check_config();
    assert!(report.is_ok(), "{report}");

    let running = App::new()
        .config(loader(false))
        .start()
        .await
        .expect("start succeeds");
    running.shutdown().await.unwrap();
}
