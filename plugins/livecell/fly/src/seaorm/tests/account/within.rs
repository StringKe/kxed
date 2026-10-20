//! 事务开在另一个库上时 `delete_user_within` 返回 `WrongDatabase`，两个库里的账户都不动。

use super::fixture;
use crate::account::AccountError;
use sea_orm::{Database, TransactionTrait};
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
/// sea-orm 给 SQLite 的缺省池只有一个连接，事务占着它时比对仍要完成，不能再从池里取连接。
#[tokio::test]
async fn sqlite_a_transaction_on_another_database_deletes_nothing() {
    let (home, other) = (database_file("accounts"), database_file("elsewhere"));
    let db = Database::connect(url(&home)).await.unwrap();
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
        fixture.accounts.find_user_id("bob").await.unwrap(),
        Some(fixture.bob)
    );
    assert_eq!(
        mirror.accounts.find_user_id("bob").await.unwrap(),
        Some(mirror.bob)
    );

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
