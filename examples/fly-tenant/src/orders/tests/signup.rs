//! 自助注册只开户：新账户在 acme 没有角色，列表、详情与首页汇总都读不到 acme 的订单。

use super::{order, runtime, Shop, GUARD};
use crate::signup;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind};
use kxed::plugins::livecell::sdui::{TableQuery, Viewer};
use kxed::serde_json::json;

#[test]
fn a_signed_up_account_reads_no_orders_of_an_existing_tenant() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        let alice = shop.viewer("alice", "acme").await;
        let acme = shop.create(&alice, order("A-1", "Acme order", 10)).await;
        let account = json!({"username": "frank", "password": "signup-test-password"});
        let created = shop.app.post_json(signup::ROUTE, &account).await;
        created.assert_status(201);
        let frank = Viewer::authenticated(created.text())
            .with_guard(GUARD)
            .with_tenant("acme");

        assert_eq!(shop.accounts().member_role_of(&frank).await.unwrap(), None);
        let listed = shop
            .run(&frank, orders.list(&frank, &TableQuery::new()))
            .await;
        assert_eq!(listed.unwrap_err().kind(), ResourceErrorKind::Denied);
        let found = shop.run(&frank, orders.find(&frank, &acme)).await;
        assert_eq!(found.unwrap_err().kind(), ResourceErrorKind::Denied);
        let summary = orders.summary(&frank).await.unwrap_err();
        assert_eq!(summary.kind(), ResourceErrorKind::Denied);
        shop.shutdown().await;
    });
}
