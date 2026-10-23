//! PostgreSQL 另一个集群上同名、同表 OID 的库：`.within` 只能靠 `system_identifier` 认出它，按别的库拒绝。

use super::outbox::{assert_wrong_database, outbox, submit_within};
use super::support::{connect, DatabaseFixture};
use kxed_core::audit::ActorIdKind;
use kxed_task::storage::SqlTaskStore;
use sea_orm::DatabaseConnection;

/// 库名、`system_identifier` 与 `kxed_task_records` 的 OID，即生产比对用的 PostgreSQL 库身份的三段。
async fn identity_parts(database: &DatabaseConnection) -> Vec<String> {
    let identity = kxed_core::database::table_identity(database, "kxed_task_records").await;
    let identity = identity.unwrap().expect("the Task table has an identity");
    identity.split('/').map(str::to_owned).collect()
}

fn cluster_url(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

/// `pg-clusters` 的两台刚 initdb 的集群在同名库里按同样顺序建 Task 表，表 OID 相同；
/// 另一个集群上的事务不论那边有没有 Task 表都按别的库拒绝。
#[tokio::test]
#[ignore = "requires KXED_TEST_PG_CLUSTER_A_URL and KXED_TEST_PG_CLUSTER_B_URL of the pg-clusters compose profile, set by the pg task-sql round"]
async fn postgres_a_transaction_on_another_cluster_is_a_settled_wrong_database_error() {
    let home = cluster_url("KXED_TEST_PG_CLUSTER_A_URL");
    let fixture = DatabaseFixture::at(home, tempfile::tempdir().unwrap()).await;
    let business = connect(&cluster_url("KXED_TEST_PG_CLUSTER_B_URL")).await;
    let host = outbox(&fixture).await;
    let missing = submit_within(&host, &business).await;
    SqlTaskStore::migrate(&business, ActorIdKind::BigInt)
        .await
        .unwrap();
    let ours = identity_parts(&fixture.database).await;
    let theirs = identity_parts(&business).await;
    let migrated = submit_within(&host, &business).await;
    host.service.shutdown().await.unwrap();
    business.close().await.unwrap();
    assert_eq!(ours.len(), 3, "{ours:?}");
    assert_eq!(
        (&ours[0], &ours[2]),
        (&theirs[0], &theirs[2]),
        "same database name and table OID"
    );
    assert_ne!(
        ours[1], theirs[1],
        "only system_identifier tells the clusters apart"
    );
    assert_wrong_database(missing);
    assert_wrong_database(migrated);
}
