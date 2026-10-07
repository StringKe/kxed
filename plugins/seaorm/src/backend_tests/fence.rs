//! `FencedTable` 在真实 PostgreSQL、MySQL 与 TiDB 上的计数语义：MySQL 系只计实际改变的行时，
//! 相同 fence 的重复 claim 与写入值不变的 commit 会被误判为已被接管。

use super::server;
use crate::fence::FencedTable;
use sea_orm::sea_query::{ColumnDef, Expr, Table};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use std::time::{SystemTime, UNIX_EPOCH};

struct Fixture {
    db: DatabaseConnection,
    table: FencedTable,
}

impl Fixture {
    async fn new() -> Self {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let name = format!("kxed_fence_{}_{}", std::process::id(), stamp.as_nanos());
        let table = FencedTable {
            table: name.leak(),
            id: "id",
            fence: "fence",
        };
        let db = Database::connect(server()).await.unwrap();
        let create = Table::create()
            .table(table.table)
            .col(
                ColumnDef::new(table.id)
                    .string_len(128)
                    .not_null()
                    .primary_key(),
            )
            .col(ColumnDef::new("value").big_integer().not_null())
            .col(ColumnDef::new(table.fence).big_integer().not_null())
            .to_owned();
        db.execute(&create).await.unwrap();
        Self { db, table }
    }

    async fn claim(&self, fence: u64) -> Option<i64> {
        let row = self
            .table
            .claim(&self.db, "a", fence, [("value", Expr::val(0_i64))])
            .await
            .unwrap()?;
        Some(row.try_get("", "value").unwrap())
    }

    async fn commit(&self, fence: u64, value: i64) -> bool {
        self.table
            .commit(&self.db, "a", fence, [("value", Expr::val(value))])
            .await
            .unwrap()
    }

    async fn remove(self) {
        let drop = Table::drop().table(self.table.table).to_owned();
        self.db.execute(&drop).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires KXED_SEAORM_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_repeated_claim_and_an_unchanged_commit_keep_the_owner_on_a_server() {
    let fixture = Fixture::new().await;
    assert_eq!(fixture.claim(5).await, Some(0));
    assert!(
        fixture.commit(5, 0).await,
        "a commit writing the stored value is still the current owner's write"
    );
    assert_eq!(
        fixture.claim(5).await,
        Some(0),
        "a repeated claim with the same fence is accepted"
    );
    assert!(fixture.commit(5, 4).await);
    assert!(fixture.commit(5, 4).await);
    assert_eq!(fixture.claim(5).await, Some(4));
    fixture.remove().await;
}

#[tokio::test]
#[ignore = "requires KXED_SEAORM_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_larger_fence_rejects_the_previous_owner_on_a_server() {
    let fixture = Fixture::new().await;
    assert_eq!(fixture.claim(5).await, Some(0));
    assert!(fixture.commit(5, 1).await);
    assert_eq!(fixture.claim(9).await, Some(1));
    assert!(
        !fixture.commit(5, 1).await,
        "the previous owner's write affects no row even when the value is unchanged"
    );
    assert!(!fixture.commit(5, 2).await);
    assert_eq!(fixture.claim(5).await, None);
    assert!(fixture.commit(9, 1).await);
    assert!(fixture.commit(9, 3).await);
    assert_eq!(fixture.claim(9).await, Some(3));
    fixture.remove().await;
}
