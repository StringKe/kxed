//! 回收站：删除的订单只在本租户的回收站里，能改删这行的人才能恢复；汇总与列表不计回收站里的行。

use super::{order, runtime, Shop};
use crate::orders::Summary;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind, ResourceOperation};
use kxed::plugins::livecell::sdui::Viewer;

async fn trash(shop: &Shop, viewer: &Viewer) -> Vec<String> {
    let page = shop.trashed(viewer).await;
    assert_eq!(page.total(), Some(page.records().len() as u64));
    page.records()
        .iter()
        .map(|record| record.value()["reference"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_deleted_order_stays_in_its_tenants_trash_until_restore_returns_it_to_the_list() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        let bob = shop.viewer("bob", "acme").await;
        let carol = shop.viewer("carol", "globex").await;
        let id = shop.create(&bob, order("B-1", "Bob order", 20)).await;
        shop.run(&bob, orders.delete(&bob, &id)).await.unwrap();

        assert_eq!(shop.total(&bob).await, 0);
        let found = shop.run(&bob, orders.find(&bob, &id)).await;
        assert_eq!(found.unwrap_err().kind(), ResourceErrorKind::NotFound);
        let page = shop.trashed(&bob).await;
        assert_eq!(page.records()[0].value()["owner"], "Bob");
        assert_eq!(trash(&shop, &bob).await, ["B-1"]);
        assert!(trash(&shop, &carol).await.is_empty());
        let restored = shop.run(&carol, orders.restore(&carol, &id)).await;
        assert_eq!(restored.unwrap_err().kind(), ResourceErrorKind::NotFound);
        let reused = shop
            .run(&bob, orders.create(&bob, &order("B-1", "Bob order", 20)))
            .await;
        assert_eq!(reused.unwrap_err().kind(), ResourceErrorKind::Conflict);

        shop.run(&bob, orders.restore(&bob, &id)).await.unwrap();
        assert_eq!(shop.total(&bob).await, 1);
        assert!(trash(&shop, &bob).await.is_empty());
        let found = shop.run(&bob, orders.find(&bob, &id)).await.unwrap();
        assert_eq!(found["title"], "Bob order");
        let again = shop.run(&bob, orders.restore(&bob, &id)).await;
        assert_eq!(again.unwrap_err().kind(), ResourceErrorKind::NotFound);
        shop.shutdown().await;
    });
}

#[test]
fn only_the_creator_or_a_tenant_admin_may_restore_a_deleted_order() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        let dave = shop.viewer("dave", "acme").await;
        let id = shop.create(&bob, order("B-1", "Bob order", 20)).await;
        shop.run(&bob, orders.delete(&bob, &id)).await.unwrap();

        let dave_level = shop.run(&dave, orders.access(&dave, None)).await;
        assert!(dave_level.unwrap().allows(ResourceOperation::Restore));
        let dave_on_bobs = shop.run(&dave, orders.access(&dave, Some(&id))).await;
        assert!(!dave_on_bobs.unwrap().allows(ResourceOperation::Restore));
        assert!(trash(&shop, &dave).await.is_empty());
        let refused = shop.run(&dave, orders.restore(&dave, &id)).await;
        assert_eq!(refused.unwrap_err().kind(), ResourceErrorKind::Denied);

        let alice_on_bobs = shop.run(&alice, orders.access(&alice, Some(&id))).await;
        assert!(alice_on_bobs.unwrap().allows(ResourceOperation::Restore));
        assert_eq!(trash(&shop, &alice).await, ["B-1"]);
        shop.run(&alice, orders.restore(&alice, &id)).await.unwrap();
        let found = shop.run(&bob, orders.find(&bob, &id)).await.unwrap();
        assert_eq!(found["reference"], "B-1");
        assert_eq!(shop.total(&dave).await, 1);
        shop.shutdown().await;
    });
}

#[test]
fn deleted_orders_leave_the_summary_until_they_are_restored() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        shop.create(&alice, order("A-1", "Alice order", 10)).await;
        let bobs = shop.create(&bob, order("B-1", "Bob order", 20)).await;
        shop.run(&bob, orders.delete(&bob, &bobs)).await.unwrap();

        let summary = |orders, amount, mine| Summary {
            orders,
            amount,
            mine,
        };
        assert_eq!(orders.summary(&alice).await.unwrap(), summary(1, 10, 1));
        assert_eq!(orders.summary(&bob).await.unwrap(), summary(1, 10, 0));
        shop.run(&bob, orders.restore(&bob, &bobs)).await.unwrap();
        assert_eq!(orders.summary(&bob).await.unwrap(), summary(2, 30, 1));
        shop.shutdown().await;
    });
}
