//! 事务开在另一个库上时 `delete_user_within` 返回 `WrongDatabase`，两个库里的账户都不动：SQLite 的另一个文件、同一服务器上的另一个库，以及 PostgreSQL 另一个集群上同名、同表 OID 的库。

use super::{drop_tables, fixture, Fixture};
use crate::fly::account::AccountError;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, TransactionTrait};
use std::time::{SystemTime, UNIX_EPOCH};

fn unique(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{label}_{}_{nanos}", std::process::id())
}

/// 在 `elsewhere` 的事务里删 `fixture.bob` 被拒，账户表里的 bob 还在；`mirror` 是另一个库里同 id 的 bob。
async fn refused_elsewhere(
    fixture: &Fixture,
    elsewhere: &DatabaseConnection,
    mirror: Option<&Fixture>,
) {
    let txn = elsewhere.begin().await.unwrap();
    let refused = fixture.accounts.delete_user_within(&txn, fixture.bob).await;
    txn.commit().await.unwrap();
    assert_eq!(refused, Err(AccountError::WrongDatabase));
    let kept = fixture.accounts.find_user_id("bob").await.unwrap();
    assert_eq!(kept, Some(fixture.bob));
    if let Some(mirror) = mirror {
        let txn = elsewhere.begin().await.unwrap();
        let refused_mirror_id = fixture.accounts.delete_user_within(&txn, mirror.bob).await;
        txn.commit().await.unwrap();
        assert_eq!(refused_mirror_id, Err(AccountError::WrongDatabase));
        let untouched = mirror.accounts.find_user_id("bob").await.unwrap();
        assert_eq!(
            untouched,
            Some(mirror.bob),
            "nothing is deleted in the other database"
        );
    }
}

/// 另一个库里有同名的账户表与同 id 的账户：不比对库就会删掉那一行，而账户表所在库里的账户原样保留。
/// sea-orm 给 SQLite 的缺省池只有一个连接，事务占着它时比对仍要完成，不能再从池里取连接。
#[cfg(feature = "fly-sqlite")]
#[tokio::test]
async fn sqlite_a_transaction_on_another_database_deletes_nothing() {
    let file = |name: &str| std::env::temp_dir().join(format!("kxed-fly-{}.sqlite", unique(name)));
    let (home, other) = (file("accounts"), file("elsewhere"));
    let url = |path: &std::path::Path| format!("sqlite://{}?mode=rwc", path.display());
    let db = Database::connect(url(&home)).await.unwrap();
    let elsewhere = Database::connect(url(&other)).await.unwrap();
    let mirror = fixture(&elsewhere).await;
    let fixture = fixture(&db).await;
    refused_elsewhere(&fixture, &elsewhere, Some(&mirror)).await;

    let txn = db.begin().await.unwrap();
    fixture
        .accounts
        .delete_user_within(&txn, fixture.bob)
        .await
        .unwrap();
    txn.commit().await.unwrap();
    assert_eq!(fixture.accounts.find_user_id("bob").await.unwrap(), None);

    db.close().await.unwrap();
    elsewhere.close().await.unwrap();
    std::fs::remove_file(home).unwrap();
    std::fs::remove_file(other).unwrap();
}

/// 同一服务器上的另一个库：先是没有账户表，再按同样迁移建表并建同 id 的账户，两次都拒绝。
pub(in crate::fly::seaorm::tests) async fn another_database_of_the_same_server(
    db: &DatabaseConnection,
    url: &str,
) {
    let fixture = fixture(db).await;
    let name = unique("kxed_fly_within");
    db.execute_unprepared(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let (server, _) = url.rsplit_once('/').expect("the URL names a database");
    let elsewhere = Database::connect(format!("{server}/{name}")).await.unwrap();
    refused_elsewhere(&fixture, &elsewhere, None).await;
    let mirror = super::fixture(&elsewhere).await;
    refused_elsewhere(&fixture, &elsewhere, Some(&mirror)).await;

    elsewhere.close().await.unwrap();
    let force = match db.get_database_backend() {
        DbBackend::Postgres => " WITH (FORCE)",
        _ => "",
    };
    db.execute_unprepared(&format!("DROP DATABASE {name}{force}"))
        .await
        .unwrap();
    drop_tables(db).await;
}

/// 库名、`system_identifier` 与 `fly_users` 的 OID，即 PostgreSQL 上库身份的三段；Fly 不依赖 kxed-core，取不到它的 `table_identity`。
#[cfg(feature = "fly-postgres")]
async fn identity(database: &DatabaseConnection) -> (String, String, String) {
    let users_table = super::test_tables().users;
    let query = format!(
        "SELECT current_database()::text, (SELECT system_identifier FROM pg_control_system())::text, to_regclass('{users_table}')::oid::text"
    );
    let statement = sea_orm::Statement::from_string(DbBackend::Postgres, query);
    let row = database.query_one_raw(statement).await.unwrap().unwrap();
    let text = |index| row.try_get_by_index::<String>(index).unwrap();
    (text(0), text(1), text(2))
}

/// `pg-clusters` 的两台刚 initdb 的集群按同样顺序建表与账户：库名、`fly_users` 的 OID 与 bob 的 id 都相同，只有 `system_identifier` 不同。
#[cfg(feature = "fly-postgres")]
#[tokio::test]
#[ignore = "需要 pg-clusters compose profile 的 KXED_TEST_PG_CLUSTER_A_URL 与 KXED_TEST_PG_CLUSTER_B_URL，由 pg 的 fly 轮次设置"]
async fn postgres_a_transaction_on_another_cluster_deletes_nothing() {
    let url = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let db = Database::connect(url("KXED_TEST_PG_CLUSTER_A_URL"))
        .await
        .unwrap();
    let elsewhere = Database::connect(url("KXED_TEST_PG_CLUSTER_B_URL"))
        .await
        .unwrap();
    let fixture = fixture(&db).await;
    let mirror = super::fixture(&elsewhere).await;
    let (ours, theirs) = (identity(&db).await, identity(&elsewhere).await);
    assert_eq!(
        (&ours.0, &ours.2),
        (&theirs.0, &theirs.2),
        "same database name and table OID"
    );
    assert_ne!(
        ours.1, theirs.1,
        "only system_identifier tells the clusters apart"
    );
    refused_elsewhere(&fixture, &elsewhere, Some(&mirror)).await;
    drop_tables(&db).await;
    drop_tables(&elsewhere).await;
    db.close().await.unwrap();
    elsewhere.close().await.unwrap();
}
