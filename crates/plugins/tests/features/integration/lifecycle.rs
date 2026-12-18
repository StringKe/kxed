//! 依赖声明、就绪、回滚（start 失败与被取消）、两轮 drain 与 shutdown：依赖方在 start 与两轮 drain 里都能判定开关；重读任务属于本 plugin，停机时终止重读循环。

#[path = "../../common/settings_lifecycle.rs"]
mod settings_lifecycle;

use crate::support::{serving, sqlite, until_async};
use kxed_core::plugin::{AppState, PluginResult};
use kxed_plugins::settings::Features;

async fn read_state(state: AppState) -> PluginResult<String> {
    let active = state
        .require::<Features>()?
        .is_active("launched", "user:1")
        .await
        .map_err(|error| error.to_string())?;
    Ok(active.to_string())
}

const EXIT_PATH: [&str; 3] = ["start:true", "begin_drain:true", "drain:true"];

#[tokio::test]
async fn features_require_the_seaorm_plugin() {
    settings_lifecycle::assert_requires_seaorm().await;
}

#[tokio::test]
async fn a_missing_table_fails_the_serving_start_and_names_the_migration() {
    settings_lifecycle::assert_missing_table().await;
}

#[tokio::test]
async fn flags_stay_readable_through_both_drain_rounds_and_shutdown_stops_the_refresh() {
    let db = sqlite();
    let stopped = settings_lifecycle::shutdown_with_snapshot(&db.url, EXIT_PATH, |running| {
        running.require_state::<Features>().unwrap()
    })
    .await;

    // 写入前已在运行的另一个服务进程经定时重读感知全局关闭；已停机进程停止重读，快照固定在停机时刻。
    let mut other = serving(&db.url).boot().await.unwrap();
    let mut witness = serving(&db.url).boot().await.unwrap();
    let live = other.require_state::<Features>().unwrap();
    let watching = witness.require_state::<Features>().unwrap();
    assert!(watching.is_active("launched", "user:1").await.unwrap());
    live.disable("launched", None).await.unwrap();
    until_async("a running process to reload the override", async || {
        !watching.is_active("launched", "user:1").await.unwrap()
    })
    .await;
    assert!(stopped.is_active("launched", "user:1").await.unwrap());
    drop((live, watching));
    other.shutdown().await.unwrap();
    witness.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let db = sqlite();
    settings_lifecycle::assert_start_rollback(
        &db.url,
        EXIT_PATH,
        "rollback runs the shared exit path while flags stay readable",
    )
    .await;
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let db = sqlite();
    settings_lifecycle::assert_cancelled_boot(&db.url, EXIT_PATH).await;
}
