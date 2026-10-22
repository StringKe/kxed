use super::{block_on, fixture, viewer};
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind};

/// 0 与负数不是哪张订单的 ID：详情与编辑页的权限检查以 `Invalid` 结束，页面出「请求无效」结果页，不当成订单不存在。
#[test]
fn an_order_id_below_one_is_an_invalid_link() {
    block_on(async {
        let (orders, people) = fixture().await;
        let alice = viewer(&people.alice, "acme");
        for id in [0, -7] {
            let error = orders.access(&alice, Some(&id)).await.unwrap_err();
            assert_eq!(error.kind(), ResourceErrorKind::Invalid);
        }
        assert_eq!(
            orders.access(&alice, Some(&1)).await.unwrap_err().kind(),
            ResourceErrorKind::NotFound
        );
    });
}
