//! 依赖声明、就绪、回滚（start 失败与被取消）、两轮 drain 与 shutdown：依赖方在 start 与两轮 drain 里都能读设置；回滚不改已保存的值，停机释放设置句柄，运行中的其他进程靠重读读到新值。

#[path = "../../common/settings_lifecycle.rs"]
mod settings_lifecycle;

use crate::support::{serving, sqlite, until_async, Billing};
use kxed_core::plugin::{AppState, PluginResult};
use kxed_core::AppCtx;
use kxed_plugins::settings::AppCtxSettings;

async fn read_state(state: AppState) -> PluginResult<String> {
    let (billing, version) = AppCtx::new(state)
        .settings::<Billing>()
        .await
        .map_err(|error| error.to_string())?;
    Ok(format!("{}@{version}", billing.trial_days))
}

const DEFAULT_PATH: [&str; 3] = ["start:14@0", "begin_drain:14@0", "drain:14@0"];
const SAVED_PATH: [&str; 3] = ["start:30@1", "begin_drain:30@1", "drain:30@1"];

/// 先在一个服务进程里保存 `trial_days = 30`，版本是 1。
async fn saved(url: &str) {
    let mut running = serving(url).boot().await.unwrap();
    let billing = Billing {
        trial_days: 30,
        ..Billing::default()
    };
    assert_eq!(running.app().save_settings(&billing, 0).await.unwrap(), 1);
    running.shutdown().await.unwrap();
}

async fn stored(url: &str) -> (Billing, i64) {
    let mut running = serving(url).boot().await.unwrap();
    let stored = running.app().settings::<Billing>().await.unwrap();
    running.shutdown().await.unwrap();
    stored
}

#[tokio::test]
async fn settings_require_the_seaorm_plugin() {
    settings_lifecycle::assert_requires_seaorm().await;
}

#[tokio::test]
async fn a_missing_table_fails_the_serving_start_and_names_the_migration() {
    settings_lifecycle::assert_missing_table().await;
}

#[tokio::test]
async fn settings_stay_readable_through_both_drain_rounds_and_shutdown_releases_them() {
    let db = sqlite();
    let stopped = settings_lifecycle::shutdown_with_snapshot(&db.url, DEFAULT_PATH, |running| {
        running.app().clone()
    })
    .await;

    // 停机释放了本 plugin 的 state；保存之前就在运行的另一个服务进程靠重读读到新值。
    assert!(stopped.settings::<Billing>().await.is_err());
    let mut writer = serving(&db.url).boot().await.unwrap();
    let mut witness = serving(&db.url).boot().await.unwrap();
    let watching = witness.app().clone();
    let billing = Billing {
        trial_days: 30,
        ..Billing::default()
    };
    writer.app().save_settings(&billing, 0).await.unwrap();
    until_async("a running process to reload the settings", async || {
        watching.settings::<Billing>().await.unwrap() == (billing.clone(), 1)
    })
    .await;
    writer.shutdown().await.unwrap();
    witness.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_without_touching_saved_values() {
    let db = sqlite();
    saved(&db.url).await;
    settings_lifecycle::assert_start_rollback(
        &db.url,
        SAVED_PATH,
        "rollback runs the shared exit path while settings stay readable",
    )
    .await;
    assert_eq!(stored(&db.url).await.1, 1);
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let db = sqlite();
    saved(&db.url).await;
    settings_lifecycle::assert_cancelled_boot(&db.url, SAVED_PATH).await;
    assert_eq!(stored(&db.url).await.1, 1);
}
