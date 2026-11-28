use super::{order, runtime, Shop};
use crate::orders::Summary;
use kxed::plugins::livecell::fly::ResourceErrorKind;

#[test]
fn the_summary_counts_only_the_rows_of_the_viewers_tenant() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        let carol = shop.viewer("carol", "globex").await;
        for (who, reference, amount) in [
            (&alice, "A-1", 100),
            (&alice, "A-2", 130),
            (&bob, "B-1", 1000),
            (&carol, "G-1", 500),
        ] {
            shop.create(who, order(reference, "Summary order", amount))
                .await;
        }
        let summary = |orders, amount, mine| Summary {
            orders,
            amount,
            mine,
        };
        let orders = &shop.orders;
        assert_eq!(orders.summary(&alice).await.unwrap(), summary(3, 1_230, 2));
        assert_eq!(orders.summary(&bob).await.unwrap(), summary(3, 1_230, 1));
        assert_eq!(orders.summary(&carol).await.unwrap(), summary(1, 500, 1));

        let outsider = shop.viewer("carol", "acme").await;
        let refused = orders.summary(&outsider).await.unwrap_err();
        assert_eq!(refused.kind(), ResourceErrorKind::Denied);
        shop.shutdown().await;
    });
}
