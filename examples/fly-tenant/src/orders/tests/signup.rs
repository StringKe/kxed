//! 自助注册只开户：新账户在 acme 没有角色，列表、详情与首页汇总都读不到 acme 的订单。

use super::{block_on, fixture, order, viewer};
use crate::signup::{register, Signup};
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind};
use kxed::plugins::livecell::sdui::TableQuery;
use kxed::plugins::security::RateLimiter;

#[test]
fn a_signed_up_account_reads_no_orders_of_an_existing_tenant() {
    block_on(async {
        let (orders, people) = fixture().await;
        let alice = viewer(&people.alice, "acme");
        let acme = orders
            .create(&alice, &order("A-1", "Acme order", 10))
            .await
            .unwrap();
        let signup = Signup {
            username: "frank".to_owned(),
            password: "signup-test-password".to_owned(),
        };
        let limiter = RateLimiter::process_local();
        let frank = register(&orders.accounts, &limiter, "203.0.113.7", &signup)
            .await
            .unwrap();

        let frank = viewer(&frank.to_string(), "acme");
        assert_eq!(orders.accounts.member_role_of(&frank).await.unwrap(), None);
        let listed = orders.records(&frank).load(&TableQuery::new()).await;
        assert!(listed.unwrap_err().is_forbidden());
        let found = orders.find(&frank, &acme).await.unwrap_err();
        assert_eq!(found.kind(), ResourceErrorKind::Denied);
        let summary = orders.summary(&frank).await.unwrap_err();
        assert_eq!(summary.kind(), ResourceErrorKind::Denied);
    });
}
