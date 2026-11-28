//! 同一条主线在真实的 PostgreSQL、MySQL 或 TiDB 上：迁移往返、各方言的插入冲突与条件更新、两个服务进程收敛。
//! `KXED_TEST_SETTINGS_DATABASE_URL` 指向可丢弃的测试库，开头会回滚并重建设置表。

use crate::support::{audited, command_process, serving, until_async, Billing};
use kxed_plugins::seaorm::audit;
use kxed_plugins::seaorm::sea_orm::DatabaseConnection;
use kxed_plugins::seaorm::SeaOrmMigrations;
use kxed_plugins::settings::AppCtxSettings;

fn url() -> String {
    std::env::var("KXED_TEST_SETTINGS_DATABASE_URL").expect(
        "set KXED_TEST_SETTINGS_DATABASE_URL to a disposable PostgreSQL, MySQL or TiDB database",
    )
}

/// 回滚全部迁移再执行一次：证明 `down` 可用，并让每次运行从空表开始。
async fn reset(url: &str) {
    let mut running = command_process(url).await;
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    let all = migrations.status().await.unwrap().len();
    assert_eq!(migrations.reset().await.unwrap().len(), all);
    assert_eq!(migrations.up(None).await.unwrap().len(), all);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs KXED_TEST_SETTINGS_DATABASE_URL pointing at a disposable shared database"]
async fn shared_database_contract() {
    let url = url();
    reset(&url).await;
    let mut one = serving(&url).boot().await.unwrap();
    let mut two = serving(&url).boot().await.unwrap();
    let (first, second) = (one.app().clone(), two.app().clone());
    let days = |trial_days| Billing {
        trial_days,
        ..Billing::default()
    };

    // 首次保存撞主键是冲突，条件更新的影响行数为 0 也是冲突，存储保持赢下的值。
    let (twenty, twenty_one) = (days(20), days(21));
    let (a, b) = tokio::join!(
        first.save_settings(&twenty, 0),
        second.save_settings(&twenty_one, 0)
    );
    assert_eq!(
        [a.is_ok(), b.is_ok()].iter().filter(|won| **won).count(),
        1,
        "{a:?} {b:?}"
    );
    let lost = a.err().or(b.err()).unwrap();
    assert_eq!(lost.code(), Some("settings_version_conflict"));
    let (_, version) = first.settings::<Billing>().await.unwrap();
    assert_eq!(version, 1);
    assert_eq!(first.save_settings(&days(60), 1).await.unwrap(), 2);
    let stale = second.save_settings(&days(90), 1).await.unwrap_err();
    assert_eq!(stale.code(), Some("settings_version_conflict"));

    until_async("the second process to reload the settings", async || {
        second.settings::<Billing>().await.unwrap() == (days(60), 2)
    })
    .await;
    assert_eq!(first.settings::<Billing>().await.unwrap(), (days(60), 2));
    one.shutdown().await.unwrap();
    two.shutdown().await.unwrap();

    // 审计记录与保存同一事务：各方言上冲突的保存不留记录，成功的保存留一条。
    let mut audited = audited(&url).boot().await.unwrap();
    let app = audited.app().clone();
    assert!(app.save_settings(&days(1), 1).await.is_err());
    assert_eq!(app.save_settings(&days(70), 2).await.unwrap(), 3);
    let connection = audited.require_state::<DatabaseConnection>().unwrap();
    let records = audit::records(&*connection, "kxed_settings").await.unwrap();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].changes["version"], 3);
    audited.shutdown().await.unwrap();
}
