//! 事务开在另一个库上时 `delete_user_within` 返回 `WrongDatabase`，两个库里的账户都不动。

use super::fixture;
use crate::account::AccountError;
use sea_orm::{ConnectOptions, Database, TransactionTrait};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn database_file(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let file = format!("kxed-fly-{name}-{}-{nanos}.sqlite", std::process::id());
    std::env::temp_dir().join(file)
}

fn url(file: &Path) -> String {
    format!("sqlite://{}?mode=rwc", file.display())
}

/// 另一个库里有同名的账户表与同 id 的账户：不比对库就会删掉那一行，而账户表所在库里的账户原样保留。
/// 比对时从账户表的池里另取一个连接，sea-orm 给 SQLite 的缺省池只有一个连接，这里按 `database.max_connections` 的用法放宽。
#[tokio::test]
async fn sqlite_a_transaction_on_another_database_deletes_nothing() {
    let (home, other) = (database_file("accounts"), database_file("elsewhere"));
    let mut options = ConnectOptions::new(url(&home));
    options.max_connections(2);
    let db = Database::connect(options).await.unwrap();
    let elsewhere = Database::connect(url(&other)).await.unwrap();
    let mirror = fixture(&elsewhere).await;
    let fixture = fixture(&db).await;
    assert_eq!(mirror.bob, fixture.bob);

    let txn = elsewhere.begin().await.unwrap();
    assert_eq!(
        fixture.accounts.delete_user_within(&txn, fixture.bob).await,
        Err(AccountError::WrongDatabase)
    );
    txn.commit().await.unwrap();
    assert_eq!(
        fixture.accounts.find_user("bob").await.unwrap(),
        Some(fixture.bob)
    );
    assert_eq!(
        mirror.accounts.find_user("bob").await.unwrap(),
        Some(mirror.bob)
    );

    let txn = db.begin().await.unwrap();
    fixture
        .accounts
        .delete_user_within(&txn, fixture.bob)
        .await
        .unwrap();
    txn.commit().await.unwrap();
    assert_eq!(fixture.accounts.find_user("bob").await.unwrap(), None);

    db.close().await.unwrap();
    elsewhere.close().await.unwrap();
    std::fs::remove_file(home).unwrap();
    std::fs::remove_file(other).unwrap();
}
