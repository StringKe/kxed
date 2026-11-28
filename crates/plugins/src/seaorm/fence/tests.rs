use crate::seaorm::fence::FencedTable;
use sea_orm::sea_query::{ColumnDef, Expr, Table};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection};

const COUNTERS: FencedTable = FencedTable {
    table: "counters",
    id: "id",
    fence: "fence",
};

async fn database() -> DatabaseConnection {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Database::connect(options).await.unwrap();
    let table = Table::create()
        .table(COUNTERS.table)
        .col(
            ColumnDef::new(COUNTERS.id)
                .string_len(128)
                .not_null()
                .primary_key(),
        )
        .col(ColumnDef::new("value").big_integer().not_null())
        .col(ColumnDef::new(COUNTERS.fence).big_integer().not_null())
        .to_owned();
    db.execute(&table).await.unwrap();
    db
}

async fn claim(db: &DatabaseConnection, fence: u64) -> Option<i64> {
    let row = COUNTERS
        .claim(db, "a", fence, [("value", Expr::val(0_i64))])
        .await
        .unwrap()?;
    Some(row.try_get("", "value").unwrap())
}

async fn commit(db: &DatabaseConnection, fence: u64, value: i64) -> bool {
    COUNTERS
        .commit(db, "a", fence, [("value", Expr::val(value))])
        .await
        .unwrap()
}

#[tokio::test]
async fn the_first_claim_inserts_the_default_row() {
    let db = database().await;
    assert_eq!(claim(&db, 5).await, Some(0));
    assert!(commit(&db, 5, 7).await);
    assert_eq!(claim(&db, 5).await, Some(7));
}

#[tokio::test]
async fn a_repeated_claim_with_the_same_fence_is_accepted() {
    let db = database().await;
    assert_eq!(claim(&db, 5).await, Some(0));
    assert!(commit(&db, 5, 3).await);
    assert_eq!(claim(&db, 5).await, Some(3));
    assert!(commit(&db, 5, 4).await);
}

#[tokio::test]
async fn a_larger_fence_rejects_the_previous_owner_commit() {
    let db = database().await;
    assert_eq!(claim(&db, 5).await, Some(0));
    assert!(commit(&db, 5, 1).await);
    assert_eq!(claim(&db, 9).await, Some(1));
    assert!(!commit(&db, 5, 2).await);
    assert!(commit(&db, 9, 3).await);
    assert_eq!(claim(&db, 9).await, Some(3));
}

#[tokio::test]
async fn a_smaller_fence_claim_returns_none() {
    let db = database().await;
    assert_eq!(claim(&db, 9).await, Some(0));
    assert_eq!(claim(&db, 5).await, None);
    assert!(!commit(&db, 5, 2).await);
    assert_eq!(claim(&db, 9).await, Some(0));
}

#[tokio::test]
async fn a_fence_beyond_bigint_is_rejected() {
    let db = database().await;
    let claimed = COUNTERS
        .claim(&db, "a", u64::MAX, [("value", Expr::val(0_i64))])
        .await;
    assert!(claimed.is_err());
    let committed = COUNTERS
        .commit(&db, "a", u64::MAX, [("value", Expr::val(1_i64))])
        .await;
    assert!(committed.is_err());
}
