use super::{runtime, Shop};
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind};

/// 0 与负数不是哪张订单的 ID：详情与编辑页的权限检查以 `Invalid` 结束，页面出「请求无效」结果页；本租户里没有的 ID 才是不存在。
#[test]
fn an_order_id_below_one_is_an_invalid_link() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        for (id, kind) in [
            (0, ResourceErrorKind::Invalid),
            (-7, ResourceErrorKind::Invalid),
            (1, ResourceErrorKind::NotFound),
        ] {
            let access = shop
                .run(&alice, shop.orders.access(&alice, Some(&id)))
                .await;
            assert_eq!(access.unwrap_err().kind(), kind, "{id}");
            let found = shop.run(&alice, shop.orders.find(&alice, &id)).await;
            assert_eq!(found.unwrap_err().kind(), kind, "{id}");
        }
        shop.shutdown().await;
    });
}
