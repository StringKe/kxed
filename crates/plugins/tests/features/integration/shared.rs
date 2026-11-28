//! 同一条主线在真实的 PostgreSQL、MySQL 或 TiDB 上：迁移往返、各方言的 upsert、按字节比较的 scope、两个服务进程收敛。
//! `KXED_TEST_FEATURES_DATABASE_URL` 指向可丢弃的测试库，开头会回滚并重建覆盖表。

use crate::support::{audited, command_process, serving, until_async};
use kxed_plugins::features::AppCtxFeatures;
use kxed_plugins::seaorm::sea_orm::DatabaseConnection;
use kxed_plugins::seaorm::SeaOrmMigrations;

fn url() -> String {
    std::env::var("KXED_TEST_FEATURES_DATABASE_URL").expect(
        "set KXED_TEST_FEATURES_DATABASE_URL to a disposable PostgreSQL, MySQL or TiDB database",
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
#[ignore = "needs KXED_TEST_FEATURES_DATABASE_URL pointing at a disposable shared database"]
async fn shared_database_contract() {
    let url = url();
    reset(&url).await;
    let mut one = serving(&url).boot().await.unwrap();
    let mut two = serving(&url).boot().await.unwrap();
    let (first, second) = (one.app().features().unwrap(), two.app().features().unwrap());

    // 同一行先插入再改写：本方言的 upsert 与按字节比较的主键。
    first.enable("dark", Some("user:Alice")).await.unwrap();
    first.disable("dark", Some("user:Alice")).await.unwrap();
    first.enable("dark", Some("user:alice")).await.unwrap();
    first.enable("dark", None).await.unwrap();
    assert!(!first.is_active("dark", "user:Alice").await.unwrap());
    assert!(first.is_active("dark", "user:alice").await.unwrap());
    assert!(first.is_active("dark", "user:bob").await.unwrap());

    until_async("the second process to reload the overrides", async || {
        second.is_active("dark", "user:bob").await.unwrap()
            && !second.is_active("dark", "user:Alice").await.unwrap()
    })
    .await;
    for n in 0..50 {
        let scope = format!("user:{n}");
        let agreed = first.is_active("beta", &scope).await.unwrap();
        assert_eq!(
            second.is_active("beta", &scope).await.unwrap(),
            agreed,
            "{scope}"
        );
    }
    drop((first, second));
    one.shutdown().await.unwrap();
    two.shutdown().await.unwrap();

    // 审计记录与覆盖的写入、删除同一事务提交。
    reset(&url).await;
    let mut recording = audited(&url).boot().await.unwrap();
    let features = recording.app().features().unwrap();
    features.enable("dark", Some("user:alice")).await.unwrap();
    assert!(features.reset("dark", Some("user:alice")).await.unwrap());
    let connection = recording.require_state::<DatabaseConnection>().unwrap();
    let actions: Vec<_> = crate::audit::trail(&connection)
        .await
        .into_iter()
        .map(|(action, _)| action)
        .collect();
    assert_eq!(actions, ["enable", "reset"]);
    drop(features);
    recording.shutdown().await.unwrap();
    reset(&url).await;
    crate::capacity::concurrent_capacity_contract(&url).await;
}
