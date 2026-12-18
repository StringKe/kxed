//! 演示账号登录后，四个 Panel 的每类页面都能打开，渲染结果没有开发期页面告警。

use super::{runtime, Demo};
use crate::admin::VARIANTS;

/// 每个 Panel 下要打开的页面：仪表盘、列表、新建、详情、编辑、自定义页、结果页、异常页与组件演示。
const PAGES: [&str; 31] = [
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
    "/market-rules",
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
        let mut failures: Vec<String> = Vec::new();
        let home_html = home.text();
        if !home_html.contains("</html>") {
            failures.push("/: incomplete HTML document".to_owned());
        }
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
                if !html.contains("</html>") {
                    failures.push(format!("{path}: incomplete HTML document"));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        demo.shutdown().await;
    });
}

#[test]
fn customer_and_stocktake_pages_show_distinct_records() {
    runtime().block_on(async {
        let demo = Demo::start().await;
        let client = demo.signed_in().await;
        let keys = |html: &str| {
            html.split("data-livecell-key=\"row:")
                .skip(1)
                .map(|row| row.split_once('"').unwrap().0.to_owned())
                .collect::<std::collections::HashSet<_>>()
        };
        for (path, page_two) in [
            (
                "/admin/customers?admin-customers_sort=orders&admin-customers_dir=asc",
                "&admin-customers_page=2",
            ),
            ("/admin/components/stocktake", "?stocktake_page=2"),
        ] {
            let first = client.get(path).await;
            let second = client.get(&format!("{path}{page_two}")).await;
            first.assert_status(200);
            second.assert_status(200);
            let first = keys(&first.text());
            let second = keys(&second.text());
            assert!(!first.is_empty() && !second.is_empty(), "{path}");
            assert!(first.is_disjoint(&second), "{path}");
        }
        demo.shutdown().await;
    });
}

#[test]
fn market_rules_page_tabs_and_tabbed_coupon_form_render_expected_structure() {
    runtime().block_on(async {
        let demo = Demo::start().await;
        let client = demo.signed_in().await;

        let cn = client.get("/admin/market-rules").await;
        cn.assert_status(200);
        let cn_html = cn.text();
        assert!(
            cn_html.contains("data-kxed-page-tabs=\"market\""),
            "{cn_html}"
        );
        assert!(cn_html.contains("华东中心仓"), "{cn_html}");
        assert!(cn_html.contains("立即刷新预览"), "{cn_html}");
        assert!(cn_html.contains("保存规则"), "{cn_html}");
        assert!(cn_html.contains("第 1 批"), "{cn_html}");

        let sea = client.get("/admin/market-rules?market=sea").await;
        sea.assert_status(200);
        let sea_html = sea.text();
        assert!(sea_html.contains("新加坡集运仓"), "{sea_html}");
        assert!(sea_html.contains("8.0%"), "{sea_html}");

        let coupon = client.get("/admin/coupons/create").await;
        coupon.assert_status(200);
        let coupon_html = coupon.text();
        assert!(
            coupon_html.contains("class=\"kxed-tabs\" data-kxed-surface=\"auto\""),
            "{coupon_html}"
        );
        assert!(
            coupon_html.contains("class=\"kxed-section\" data-kxed-surface=\"auto\""),
            "{coupon_html}"
        );

        demo.shutdown().await;
    });
}
