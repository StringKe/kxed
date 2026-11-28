use super::{order, revoke_admin, runtime, Shop};
use crate::orders::store::Draft;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind, ResourceOperation};

/// 预检放行之后成员角色被撤销：写语句里的 admin 子查询仍拒绝这次写入，权限检查不能替代写入时的条件；
/// 撤销之后再调用，流水线的 Policy 重读成员角色，同样拒绝。
#[test]
fn a_write_after_the_admin_role_is_revoked_is_refused_even_though_the_check_passed() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let orders = &shop.orders;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        let bobs = shop.create(&bob, order("B-9", "Bob order", 20)).await;
        let checked = shop.run(&alice, orders.access(&alice, Some(&bobs))).await;
        assert!(checked.unwrap().allows(ResourceOperation::Update));

        revoke_admin(&shop, "alice").await;

        let taken = Draft {
            reference: "B-9".to_owned(),
            title: "Taken over".to_owned(),
            amount: 99,
        };
        let statement = shop
            .run(&alice, orders.store.update(&alice, bobs, &taken))
            .await;
        assert!(statement.unwrap_err().is_not_found());
        let refused = shop
            .run(
                &alice,
                orders.update(&alice, &bobs, &order("B-9", "Taken over", 99)),
            )
            .await
            .unwrap_err();
        assert_eq!(refused.kind(), ResourceErrorKind::Denied);
        let kept = shop.run(&bob, orders.find(&bob, &bobs)).await.unwrap();
        assert_eq!(kept["title"], "Bob order");
        shop.shutdown().await;
    });
}
