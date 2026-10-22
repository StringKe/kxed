//! 自助注册只开户：新账户在 acme 没有角色，列表、详情与首页汇总都读不到 acme 的订单。

use super::{block_on, fixture, order, viewer};
use kxed::plugins::livecell::fly::account::NewAccount;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind};
use kxed::plugins::livecell::sdui::TableQuery;

#[test]
fn a_signed_up_account_reads_no_orders_of_an_existing_tenant() {
    block_on(async {
        let (orders, people) = fixture().await;
        let alice = viewer(&people.alice, "acme");
        let acme = orders
            .create(&alice, &order("A-1", "Acme order", 10))
            .await
            .unwrap();
        let account = NewAccount {
            username: "frank",
            display_name: "frank",
            password: "signup-test-password",
        };
        let source = "203.0.113.7".parse().ok();
        let frank = people.service.register(account, source).await.unwrap();

        let frank = viewer(&frank.subject, "acme");
        assert_eq!(orders.accounts.member_role_of(&frank).await.unwrap(), None);
        let listed = orders.records(&frank).load(&TableQuery::new()).await;
        assert!(listed.unwrap_err().is_forbidden());
        let found = orders.find(&frank, &acme).await.unwrap_err();
        assert_eq!(found.kind(), ResourceErrorKind::Denied);
        let summary = orders.summary(&frank).await.unwrap_err();
        assert_eq!(summary.kind(), ResourceErrorKind::Denied);
    });
}
