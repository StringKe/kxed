//! 真实 Chrome 走一遍登录到订单列表：alice 在登录页填用户名与密码，落在 acme 的订单列表，新建一条订单后在列表里看到它。

use super::{loader, runtime, PASSWORD};
use crate::{build_app, seed};
use kxed::plugins::livecell::LiveBrowser;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[test]
fn browser_signs_in_and_adds_an_order_to_the_list() {
    let directory = tempfile::tempdir().unwrap();
    let loader = loader(directory.path());
    runtime().block_on(async {
        let app = TestApp::start(build_app(loader).unwrap()).await.unwrap();
        let accounts = app.app().fly_accounts().unwrap();
        seed::demo_accounts(accounts.admin().unwrap(), PASSWORD)
            .await
            .unwrap();
        let mut browser = LiveBrowser::launch(app.url("")).await;

        browser.visit("/account/login").await;
        browser.fill("Username", "alice").await;
        browser.fill("Password", PASSWORD).await;
        browser.click("Sign in").await;
        // 紧跟整页跳转的断言落在新页面：登录页没有空列表提示，订单列表也不再有用户名标签。
        browser
            .assert_see("Nothing here yet")
            .await
            .assert_dont_see("Username")
            .await;
        browser.assert_path("/t/acme/orders").await;

        browser.click("New Order").await;
        browser.assert_path("/t/acme/orders/create").await;
        browser.fill("Reference", "PO-1001").await;
        browser.fill("Title", "Desk lamp").await;
        browser.fill("Amount", "120").await;
        browser.click("Create").await;
        browser.assert_see("Order created").await;

        browser.visit("/t/acme/orders").await;
        browser
            .assert_see("PO-1001")
            .await
            .assert_see("Desk lamp")
            .await;
        browser.assert_dont_see("Nothing here yet").await;
        // 发货台：admin 点「Ship」，`orders.ship` 在服务端重新判定后写入，表格重新取数显示已发货。
        browser.visit("/t/acme/board").await;
        browser
            .assert_see("PO-1001")
            .await
            .assert_see("Awaiting shipment")
            .await;
        browser.click("Ship").await;
        browser
            .assert_see("Order shipped")
            .await
            .assert_dont_see("Awaiting shipment")
            .await;
        browser.close().await;
        app.shutdown().await.unwrap();
    });
}
