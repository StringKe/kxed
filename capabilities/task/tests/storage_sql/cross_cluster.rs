//! PostgreSQL 另一个集群上同名、同表 OID 的库：`.within` 只能靠 `system_identifier` 认出它，按别的库拒绝。

use super::outbox::{assert_wrong_database, outbox, submit_within};
use super::server_clock::container::{Engine, FakeClockDatabase};
use super::support::{connect, DatabaseFixture};
use kxed_core::audit::ActorIdKind;
use kxed_task::storage::SqlTaskStore;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};

/// 库名、`system_identifier` 与 `kxed_task_records` 的 OID，即 PostgreSQL 上库身份的三段。
async fn identity(database: &DatabaseConnection) -> (String, String, String) {
    let query = "SELECT current_database()::text, (SELECT system_identifier FROM pg_control_system())::text, to_regclass('kxed_task_records')::oid::text";
    let statement = Statement::from_string(DbBackend::Postgres, query);
    let row = database.query_one_raw(statement).await.unwrap().unwrap();
    let text = |index| row.try_get_by_index::<String>(index).unwrap();
    (text(0), text(1), text(2))
}

/// 两台刚 initdb 的集群（`compose.tools.yaml` 的 `postgres-faketime` 镜像，不改时间偏移）在同名库里按同样顺序建 Task 表，
/// 表 OID 相同；另一个集群上的事务不论那边有没有 Task 表都按别的库拒绝。
#[tokio::test]
#[ignore = "requires KXED_TEST_PG_FAKETIME_IMAGE naming the image built by `docker compose --profile tools build postgres-faketime`"]
async fn postgres_a_transaction_on_another_cluster_is_a_settled_wrong_database_error() {
    let (home, other) = (
        FakeClockDatabase::start(Engine::Postgres).await,
        FakeClockDatabase::start(Engine::Postgres).await,
    );
    let fixture = DatabaseFixture::at(home.url.clone(), tempfile::tempdir().unwrap()).await;
    let business = connect(&other.url).await;
    let host = outbox(&fixture).await;
    let missing = submit_within(&host, &business).await;
    SqlTaskStore::migrate(&business, ActorIdKind::BigInt)
        .await
        .unwrap();
    let (ours, theirs) = (identity(&fixture.database).await, identity(&business).await);
    let migrated = submit_within(&host, &business).await;
    host.service.shutdown().await.unwrap();
    business.close().await.unwrap();
    assert_eq!(
        (&ours.0, &ours.2),
        (&theirs.0, &theirs.2),
        "same database name and table OID"
    );
    assert_ne!(
        ours.1, theirs.1,
        "only system_identifier tells the clusters apart"
    );
    assert_wrong_database(missing);
    assert_wrong_database(migrated);
}
