//! 导出与导入是 host 挂的 HTTP 路由，不在页面回调里：它们读写订单时槽位里的 procedure 仍按请求者的身份调用，列表页的汇总行也来自同一个 `orders.list`。

use super::{order, runtime, Shop, PASSWORD};
use kxed::testing::TestClient;

/// Panel 只认 session：走登录页的表单，带同源 `Origin` 过 CSRF 检查。
async fn signed_in(shop: &Shop, username: &str) -> TestClient {
    let client = shop.app.session_client();
    let page = client.get("/account/login").await;
    let html = page.text();
    let csrf = html
        .split("name=\"csrf\"")
        .nth(1)
        .and_then(|rest| rest.split("value=\"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .expect("the login form carries a CSRF token");
    let form = [
        ("csrf", csrf),
        ("username", username),
        ("password", PASSWORD),
    ];
    let origin = shop.app.url("");
    let sent = client
        .post("/account/login")
        .header("origin", origin.trim_end_matches('/'))
        .form(&form)
        .await;
    assert!(sent.status() < 400, "{}", sent.text());
    client
}

#[test]
fn the_list_page_the_export_and_the_import_form_read_through_the_orders_procedures() {
    runtime().block_on(async {
        let shop = Shop::start().await;
        let alice = shop.viewer("alice", "acme").await;
        let carol = shop.viewer("carol", "globex").await;
        shop.create(&alice, order("A-1", "Acme order", 10)).await;
        shop.create(&alice, order("A-2", "Second acme order", 20))
            .await;
        shop.create(&carol, order("G-1", "Globex order", 30)).await;

        let client = signed_in(&shop, "alice").await;
        let page = client.get("/t/acme/orders").await;
        page.assert_status(200)
            .assert_see("A-1")
            .assert_see("Orders in tenant")
            .assert_dont_see("G-1");

        let export = client.get("/t/acme/orders/export").await;
        export
            .assert_status(200)
            .assert_see("A-1")
            .assert_see("A-2");
        export.assert_dont_see("G-1");
        client.get("/t/acme/orders/import").await.assert_status(200);

        let other = signed_in(&shop, "carol").await;
        let export = other.get("/t/globex/orders/export").await;
        export.assert_status(200).assert_see("G-1");
        export.assert_dont_see("A-1");
        other.get("/t/acme/orders/export").await.assert_status(403);
        shop.shutdown().await;
    });
}
