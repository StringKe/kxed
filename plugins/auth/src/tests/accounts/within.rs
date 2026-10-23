//! 事务开在账户表以外的库上时 `delete_user_within` 与 `delete_current_within` 都 500 `account_transaction_database_mismatch`，两个库里的账户都不动：
//! 同一服务器上的另一个库（没有账户表、按同样迁移建了账户表且有同 id 的账户），以及 PostgreSQL 另一个集群上同名、同表 OID 的库。

use super::confirm::signed_in;
use super::{account_id, accounts, harness, refused, unique};
use crate::{users, SeaOrmAccounts};
use kxed_core::testing::RunningPluginHarness;
use kxed_core::Identity;
use sea_orm::{
    ConnectionTrait, Database, DatabaseConnection, DbBackend, EntityTrait, Set, TransactionTrait,
};

/// 两个删除入口都在 `elsewhere` 的事务里被拒，账户表里的账户还在。
async fn refused_elsewhere(
    running: &RunningPluginHarness,
    elsewhere: &DatabaseConnection,
    own: &Identity,
) {
    let accounts = accounts(running);
    let id = account_id(own.subject());
    let transaction = elsewhere.begin().await.unwrap();
    let by_id = refused(accounts.delete_user_within(&transaction, id).await);
    let current = refused(accounts.delete_current_within(&transaction, own).await);
    transaction.rollback().await.unwrap();
    for refusal in [by_id, current] {
        assert_eq!(
            refusal,
            (500, "account_transaction_database_mismatch".to_owned())
        );
    }
    let kept = accounts.find_by_id(id).await.unwrap();
    assert!(kept.is_some(), "the account table keeps the account");
}

async fn mirrored_account(elsewhere: &DatabaseConnection, id: i64) -> bool {
    let found = users::Entity::find_by_id(id).one(elsewhere).await.unwrap();
    found.is_some()
}

/// 把 URL 的库名换成同一服务器上的另一个库，凭据、主机与查询参数不变。
fn sibling_url(url: &str, name: &str) -> String {
    let (base, query) = url
        .split_once('?')
        .map_or((url, ""), |(base, query)| (base, query));
    let (server, _) = base.rsplit_once('/').expect("the URL names a database");
    match query {
        "" => format!("{server}/{name}"),
        query => format!("{server}/{name}?{query}"),
    }
}

/// 同一服务器上的另一个库：先是没有账户表，再按同样迁移建表并写入同 id 的账户，两次都拒绝。
pub(super) async fn another_database_of_the_same_server(url: &str) {
    let mut running = Box::pin(harness(url).boot()).await.unwrap();
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let own = signed_in(&running, &unique("mona")).await;
    let name = format!("kxed_auth_within_{}", unique("db").replace('-', "_"));
    let create = format!("CREATE DATABASE {name}");
    database.execute_unprepared(&create).await.unwrap();
    let elsewhere = Database::connect(sibling_url(url, &name)).await.unwrap();
    refused_elsewhere(&running, &elsewhere, &own).await;

    SeaOrmAccounts::migrate(&elsewhere).await.unwrap();
    let id = account_id(own.subject());
    let row = users::ActiveModel {
        id: Set(id),
        username: Set(unique("mirror")),
        password_hash: Set("unused".to_owned()),
        security_stamp: Set("unused".to_owned()),
        disabled: Set(false),
        totp_secret: Set(None),
        totp_last_step: Set(0),
    };
    users::Entity::insert(row).exec(&elsewhere).await.unwrap();
    refused_elsewhere(&running, &elsewhere, &own).await;
    assert!(
        mirrored_account(&elsewhere, id).await,
        "nothing is deleted in the other database"
    );

    elsewhere.close().await.unwrap();
    let force = match database.get_database_backend() {
        DbBackend::Postgres => " WITH (FORCE)",
        _ => "",
    };
    let drop = format!("DROP DATABASE {name}{force}");
    database.execute_unprepared(&drop).await.unwrap();
    crate::accounts::drop_tables(&database).await.unwrap();
    running.shutdown().await.unwrap();
}

/// 库名、`system_identifier` 与表 OID，即生产比对用的 PostgreSQL 库身份的三段。
#[cfg(feature = "storage-postgres")]
async fn identity_parts(database: &DatabaseConnection) -> Vec<String> {
    let identity = kxed_core::database::table_identity(database, "kxed_users").await;
    let identity = identity
        .unwrap()
        .expect("the account table has an identity");
    identity.split('/').map(str::to_owned).collect()
}

/// `pg-clusters` 的两台刚 initdb 的集群按同样顺序启动同一组 plugin：库名、`kxed_users` 的 OID 与账户 id 都相同，只有 `system_identifier` 不同。
#[cfg(feature = "storage-postgres")]
#[tokio::test]
#[ignore = "requires KXED_TEST_PG_CLUSTER_A_URL and KXED_TEST_PG_CLUSTER_B_URL of the pg-clusters compose profile, set by the pg auth round"]
async fn postgres_a_transaction_on_another_cluster_is_refused() {
    let url = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let (home, other) = (
        url("KXED_TEST_PG_CLUSTER_A_URL"),
        url("KXED_TEST_PG_CLUSTER_B_URL"),
    );
    let mut running = Box::pin(harness(&home).boot()).await.unwrap();
    let mut mirror = Box::pin(harness(&other).boot()).await.unwrap();
    let name = unique("mona");
    let own = signed_in(&running, &name).await;
    let twin = signed_in(&mirror, &name).await;
    assert_eq!(own.subject(), twin.subject());
    let database = running.require_state::<DatabaseConnection>().unwrap();
    let elsewhere = mirror.require_state::<DatabaseConnection>().unwrap();
    let (ours, theirs) = (
        identity_parts(&database).await,
        identity_parts(&elsewhere).await,
    );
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

    refused_elsewhere(&running, &elsewhere, &own).await;
    assert!(mirrored_account(&elsewhere, account_id(twin.subject())).await);
    mirror.shutdown().await.unwrap();
    running.shutdown().await.unwrap();
}
