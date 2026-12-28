//! 发货台：行动作的放行来自 `orders.ship` 的 `admit_many`，`ship` 的记录级规则（只给 admin）在 `TenantAuthorizer`，与列表同一套身份。
//! `orders.ship` 对外登记，`/_rpc` 上要凭据并按同一规则判定。

use super::{Shop, order, runtime};
use kxed::plugins::livecell::sdui::{Viewer, current_procedures};
use kxed::serde_json::json;

async fn admitted(shop: &Shop, viewer: &Viewer, ids: &[i64]) -> Vec<bool> {
    let keys = ids.iter().map(|id| json!(id.to_string())).collect();
    let admit = async {
        let owned = current_procedures().expect("inside a procedure scope");
        owned.procedures().admit_many("orders.ship", keys).await
    };
    shop.run(viewer, admit).await.unwrap()
}

#[test]
fn only_a_tenant_admin_is_admitted_to_ship_and_other_tenants_rows_are_not() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        let bob = shop.viewer("bob", "acme").await;
        let carol = shop.viewer("carol", "globex").await;
        let first = shop.create(&bob, order("B-1", "Bob order", 20)).await;
        let second = shop.create(&alice, order("A-1", "Alice order", 10)).await;

        assert_eq!(
            admitted(&shop, &alice, &[first, second]).await,
            [true, true]
        );
        assert_eq!(
            admitted(&shop, &bob, &[first, second]).await,
            [false, false]
        );
        assert_eq!(admitted(&shop, &carol, &[first]).await, [false]);
        shop.shutdown().await;
    });
}
