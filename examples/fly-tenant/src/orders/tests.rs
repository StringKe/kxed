use super::Orders;
use crate::db::{self, Db};
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind, ResourceOperation};
use kxed::plugins::livecell::sdui::{TableQuery, Viewer};
use serde_json::{json, Value};
use std::future::Future;

fn block_on<F: Future>(future: F) -> F::Output {
    kxed::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

/// 订单规则只依赖成员表，测试直接写成员关系，不经过密码哈希。
async fn fixture() -> Orders {
    let db: Db = db::connect("sqlite::memory:", 1)
        .await
        .expect("in-memory database");
    for (id, name) in crate::seed::TENANTS {
        db::execute(
            &db,
            "INSERT INTO fly_tenants (id, name) VALUES (?, ?)",
            vec![id.into(), name.into()],
        )
        .await
        .unwrap();
    }
    for (id, name, tenant, role) in [
        (1001, "alice", "acme", "admin"),
        (1002, "bob", "acme", "member"),
        (1003, "carol", "globex", "admin"),
        (1005, "erin", "acme", "member"),
    ] {
        db::execute(&db, "INSERT INTO fly_users (id, username, display_name, password_hash, stamp) VALUES (?, ?, ?, 'unused', 'stamp')", vec![i64::from(id).into(), name.into(), name.into()]).await.unwrap();
        db::execute(
            &db,
            "INSERT INTO fly_memberships (user_id, tenant_id, role) VALUES (?, ?, ?)",
            vec![i64::from(id).into(), tenant.into(), role.into()],
        )
        .await
        .unwrap();
    }
    Orders::new(db)
}

fn viewer(subject: &str, tenant: &str) -> Viewer {
    Viewer::authenticated(subject.to_owned()).with_tenant(tenant.to_owned())
}

fn order(reference: &str, title: &str, amount: i64) -> Value {
    json!({"reference": reference, "title": title, "amount": amount})
}

async fn total(orders: &Orders, viewer: &Viewer) -> u64 {
    let page = orders
        .records(viewer)
        .load(&TableQuery::new())
        .await
        .expect("orders page");
    assert!(page
        .records()
        .iter()
        .all(|record| record.value()["id"].is_i64()));
    page.total().expect("orders total")
}

#[test]
fn members_change_only_their_own_rows_and_admins_change_every_row_in_their_tenant() {
    block_on(async {
        let orders = fixture().await;
        let (alice, bob, erin) = (
            viewer("1001", "acme"),
            viewer("1002", "acme"),
            viewer("1005", "acme"),
        );
        let alices = orders
            .create(&alice, &order("A-1", "Alice order", 10))
            .await
            .unwrap();
        let bobs = orders
            .create(&bob, &order("B-1", "Bob order", 20))
            .await
            .unwrap();

        let refused = orders
            .update(&bob, &alices, &order("A-1", "Taken over", 99))
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ResourceErrorKind::Denied);
        assert_eq!(
            orders.delete(&bob, &alices).await.unwrap_err().kind(),
            ResourceErrorKind::Denied
        );
        let kept = orders.find(&alice, &alices).await.unwrap();
        assert_eq!(
            (kept["title"].as_str(), kept["amount"].as_i64()),
            (Some("Alice order"), Some(10))
        );

        let bob_on_alices = orders.access(&bob, Some(&alices)).await.unwrap();
        assert!(bob_on_alices.allows(ResourceOperation::View));
        assert!(!bob_on_alices.allows(ResourceOperation::Update));
        assert!(orders
            .access(&bob, Some(&bobs))
            .await
            .unwrap()
            .allows(ResourceOperation::Update));
        assert!(!orders
            .access(&erin, Some(&bobs))
            .await
            .unwrap()
            .allows(ResourceOperation::Delete));

        orders
            .update(&bob, &bobs, &order("B-1", "Bob edited", 21))
            .await
            .unwrap();
        orders
            .update(&alice, &bobs, &order("B-1", "Admin edited", 22))
            .await
            .unwrap();
        assert_eq!(
            orders.find(&bob, &bobs).await.unwrap()["title"],
            "Admin edited"
        );
        orders.delete(&alice, &bobs).await.unwrap();
        assert_eq!(total(&orders, &alice).await, 1);
    });
}

#[test]
fn rows_of_another_tenant_do_not_exist_for_any_operation() {
    block_on(async {
        let orders = fixture().await;
        let (alice, carol) = (viewer("1001", "acme"), viewer("1003", "globex"));
        let acme = orders
            .create(&alice, &order("A-1", "Acme order", 10))
            .await
            .unwrap();
        orders
            .create(&carol, &order("G-1", "Globex order", 30))
            .await
            .unwrap();

        assert_eq!(
            orders.find(&carol, &acme).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
        assert_eq!(
            orders.access(&carol, Some(&acme)).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
        assert_eq!(
            orders
                .update(&carol, &acme, &order("A-1", "Hijacked", 1))
                .await
                .unwrap_err()
                .kind(),
            ResourceErrorKind::NotFound
        );
        assert_eq!(
            orders.delete(&carol, &acme).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
        assert_eq!(total(&orders, &carol).await, 1);
        assert_eq!(total(&orders, &alice).await, 1);
        assert_eq!(
            orders.find(&alice, &acme).await.unwrap()["title"],
            "Acme order"
        );
    });
}

#[test]
fn a_tenant_the_viewer_does_not_belong_to_grants_nothing() {
    block_on(async {
        let orders = fixture().await;
        let forged = viewer("1003", "acme");
        assert!(!orders
            .access(&forged, None)
            .await
            .unwrap()
            .allows(ResourceOperation::List));
        assert_eq!(
            orders
                .create(&forged, &order("X-1", "Forged", 1))
                .await
                .unwrap_err()
                .kind(),
            ResourceErrorKind::Denied
        );
        let refused = orders
            .records(&forged)
            .load(&TableQuery::new())
            .await
            .unwrap_err();
        assert!(refused.is_denied());
        assert_eq!(total(&orders, &viewer("1001", "acme")).await, 0);
    });
}

#[test]
fn resubmitting_the_same_reference_returns_the_existing_order() {
    block_on(async {
        let orders = fixture().await;
        let (alice, bob) = (viewer("1001", "acme"), viewer("1002", "acme"));
        let first = orders
            .create(&bob, &order("R-7", "Retry me", 5))
            .await
            .unwrap();
        assert_eq!(
            orders
                .create(&bob, &order("R-7", "Retry me", 5))
                .await
                .unwrap(),
            first
        );
        assert_eq!(
            orders
                .create(&bob, &order("R-7", "Different", 5))
                .await
                .unwrap_err()
                .kind(),
            ResourceErrorKind::Conflict
        );
        assert_eq!(
            orders
                .create(&alice, &order("R-7", "Retry me", 5))
                .await
                .unwrap_err()
                .kind(),
            ResourceErrorKind::Conflict
        );
        let too_much = orders
            .create(&bob, &order("R-8", "Too much", 1_000_001))
            .await
            .unwrap_err();
        assert_eq!(too_much.kind(), ResourceErrorKind::Invalid);
        assert_eq!(too_much.field(), Some("amount"));
        assert_eq!(total(&orders, &alice).await, 1);
    });
}
