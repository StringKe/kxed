//! 回收站：删除的订单只在本租户的回收站里，能改删这行的人才能恢复；汇总与列表不计回收站里的行。

use super::{block_on, fixture, order, total, viewer};
use crate::orders::{Orders, Summary};
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind, ResourceOperation};
use kxed::plugins::livecell::sdui::{TableQuery, Viewer};

async fn trash(orders: &Orders, viewer: &Viewer) -> Vec<String> {
    let page = orders
        .list_deleted(viewer, &TableQuery::new())
        .await
        .expect("trash page");
    assert_eq!(page.total(), Some(page.records().len() as u64));
    page.records()
        .iter()
        .map(|record| record.value()["reference"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_deleted_order_stays_in_its_tenants_trash_until_restore_returns_it_to_the_list() {
    block_on(async {
        let (orders, people) = fixture().await;
        let (bob, carol) = (viewer(&people.bob, "acme"), viewer(&people.carol, "globex"));
        let id = orders
            .create(&bob, &order("B-1", "Bob order", 20))
            .await
            .unwrap();
        orders.delete(&bob, &id).await.unwrap();

        assert_eq!(total(&orders, &bob).await, 0);
        assert_eq!(
            orders.find(&bob, &id).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
        let page = orders.list_deleted(&bob, &TableQuery::new()).await.unwrap();
        assert_eq!(page.records()[0].value()["owner"], "bob");
        assert_eq!(trash(&orders, &bob).await, ["B-1"]);
        assert!(trash(&orders, &carol).await.is_empty());
        assert_eq!(
            orders.restore(&carol, &id).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
        let reused = orders.create(&bob, &order("B-1", "Bob order", 20)).await;
        assert_eq!(reused.unwrap_err().kind(), ResourceErrorKind::Conflict);

        orders.restore(&bob, &id).await.unwrap();
        assert_eq!(total(&orders, &bob).await, 1);
        assert!(trash(&orders, &bob).await.is_empty());
        assert_eq!(orders.find(&bob, &id).await.unwrap()["title"], "Bob order");
        assert_eq!(
            orders.restore(&bob, &id).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
    });
}

#[test]
fn only_the_creator_or_a_tenant_admin_may_restore_a_deleted_order() {
    block_on(async {
        let (orders, people) = fixture().await;
        let (alice, bob, erin) = (
            viewer(&people.alice, "acme"),
            viewer(&people.bob, "acme"),
            viewer(&people.erin, "acme"),
        );
        let id = orders
            .create(&bob, &order("B-1", "Bob order", 20))
            .await
            .unwrap();
        orders.delete(&bob, &id).await.unwrap();

        assert!(orders
            .access(&erin, None)
            .await
            .unwrap()
            .allows(ResourceOperation::Restore));
        let erin_on_bobs = orders.access(&erin, Some(&id)).await.unwrap();
        assert!(!erin_on_bobs.allows(ResourceOperation::Restore));
        assert!(trash(&orders, &erin).await.is_empty());
        assert_eq!(
            orders.restore(&erin, &id).await.unwrap_err().kind(),
            ResourceErrorKind::Denied
        );

        assert!(orders
            .access(&alice, Some(&id))
            .await
            .unwrap()
            .allows(ResourceOperation::Restore));
        assert_eq!(trash(&orders, &alice).await, ["B-1"]);
        orders.restore(&alice, &id).await.unwrap();
        assert_eq!(orders.find(&bob, &id).await.unwrap()["reference"], "B-1");
        assert_eq!(total(&orders, &erin).await, 1);
    });
}

#[test]
fn deleted_orders_leave_the_summary_until_they_are_restored() {
    block_on(async {
        let (orders, people) = fixture().await;
        let (alice, bob) = (viewer(&people.alice, "acme"), viewer(&people.bob, "acme"));
        orders
            .create(&alice, &order("A-1", "Alice order", 10))
            .await
            .unwrap();
        let bobs = orders
            .create(&bob, &order("B-1", "Bob order", 20))
            .await
            .unwrap();
        orders.delete(&bob, &bobs).await.unwrap();

        let summary = |orders, amount, mine| Summary {
            orders,
            amount,
            mine,
        };
        assert_eq!(orders.summary(&alice).await.unwrap(), summary(1, 10, 1));
        assert_eq!(orders.summary(&bob).await.unwrap(), summary(1, 10, 0));
        orders.restore(&bob, &bobs).await.unwrap();
        assert_eq!(orders.summary(&bob).await.unwrap(), summary(2, 30, 1));
    });
}
