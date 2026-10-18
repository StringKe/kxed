//! 首页汇总只数本租户的行：别的租户的订单不进数字，不属于该租户的 viewer 得到无权。

use super::{block_on, fixture, order, viewer};
use crate::orders::Summary;
use kxed::plugins::livecell::fly::{ResourceContract, ResourceErrorKind};

#[test]
fn the_summary_counts_only_the_rows_of_the_viewers_tenant() {
    block_on(async {
        let (orders, people) = fixture().await;
        let (alice, bob, carol) = (
            viewer(&people.alice, "acme"),
            viewer(&people.bob, "acme"),
            viewer(&people.carol, "globex"),
        );
        for (who, reference, amount) in [
            (&alice, "A-1", 10),
            (&alice, "A-2", 1_200),
            (&bob, "B-1", 20),
            (&carol, "G-1", 500),
        ] {
            orders
                .create(who, &order(reference, "Summary order", amount))
                .await
                .unwrap();
        }

        let summary = |orders, amount, mine| Summary {
            orders,
            amount,
            mine,
        };
        assert_eq!(orders.summary(&alice).await.unwrap(), summary(3, 1_230, 2));
        assert_eq!(orders.summary(&bob).await.unwrap(), summary(3, 1_230, 1));
        assert_eq!(orders.summary(&carol).await.unwrap(), summary(1, 500, 1));

        let outsider = viewer(&people.bob, "globex");
        let refused = orders.summary(&outsider).await.unwrap_err();
        assert_eq!(refused.kind(), ResourceErrorKind::Denied);
    });
}
