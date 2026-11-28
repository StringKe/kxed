//! 演示账号登录后，四个 Panel 的每类页面都能打开，渲染结果没有开发期页面告警。

use super::{runtime, Demo};
use crate::admin::VARIANTS;
use kxed::plugins::livecell::sdui::lint::page_warnings;

/// 每个 Panel 下要打开的页面：仪表盘、列表、新建、详情、编辑、自定义页、结果页、异常页与组件演示。
const PAGES: [&str; 30] = [
    "",
    "/analysis",
    "/products",
    "/products/create",
    "/products/1",
    "/products/1/edit",
    "/categories",
    "/categories/1",
    "/stock-moves",
    "/stock-moves/create",
    "/quick-edit",
    "/orders",
    "/orders/1",
    "/orders/1/detail",
    "/place-order",
    "/results/order-placed?order=1",
    "/results/order-failed?reason=stock",
    "/customers",
    "/customers/create",
    "/customers/1",
    "/customers/1/edit",
    "/coupons",
    "/coupons/create",
    "/settings",
    "/exceptions/403",
    "/exceptions/404",
    "/exceptions/500",
    "/components/display",
    "/components/inputs",
    "/components/stocktake",
];

#[test]
fn every_page_of_every_panel_opens_without_page_warnings() {
    runtime().block_on(async {
        let demo = Demo::start().await;
        let home = demo.app.session_client().get("/").await;
        home.assert_status(200).assert_see("演示数据每次重启重置");
        let mut failures: Vec<String> = page_warnings(&home.text())
            .iter()
            .map(|warning| format!("/: {:?} {}", warning.rule, warning.snippet))
            .collect();
        for variant in &VARIANTS {
            // 一个会话可恢复的页面数有上限，每个 Panel 换一个新会话。
            let client = demo.signed_in().await;
            for page in PAGES {
                let path = format!("{}{page}", variant.base);
                let response = client.get(&path).await;
                let html = response.text();
                if response.status() != 200 {
                    failures.push(format!(
                        "{path}: status {} {}",
                        response.status(),
                        html.chars().take(300).collect::<String>()
                    ));
                    continue;
                }
                for warning in page_warnings(&html) {
                    failures.push(format!(
                        "{path}: {:?} {} {}",
                        warning.rule, warning.message, warning.snippet
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        demo.shutdown().await;
    });
}
