use super::{fixture, Fixture};
use sea_orm::DatabaseConnection;

/// 并发加入同一成员关系只有一次返回新建（`true`），另一次返回已存在（`false`）。
pub(super) async fn concurrent_member_add_is_idempotent(db: &DatabaseConnection) {
    let Fixture {
        accounts, carol, ..
    } = fixture(db).await;
    let (first, second) = tokio::join!(
        accounts.add_member_in_tenant(carol, "acme", "member"),
        accounts.add_member_in_tenant(carol, "acme", "editor"),
    );
    let added = [first.unwrap(), second.unwrap()];
    assert_eq!(added.iter().filter(|added| **added).count(), 1, "{added:?}");
}
