//! 侧栏多应用切换器：未配置时零 DOM 变化；配置后渲染侧栏下拉菜单，外部链接不走 Livecell 内部拦截，非法 scheme 降级为不可点击项。

use super::{Access, Counter};
use crate::fly::panel::{AppLink, Panel};
use crate::sdui::{Html, LivecellRuntime, Viewer};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn counter() -> Counter {
    Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    }
}

async fn render_panel(apps: Vec<AppLink>) -> String {
    let runtime = LivecellRuntime::default();
    let mut panel = Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true)))).page(
        "work",
        "Workbench",
        counter,
    );
    if !apps.is_empty() {
        panel = panel.with_apps(apps);
    }
    panel.register(&runtime).unwrap();
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    page.html.__rendered().to_string()
}

fn aside(html: &str) -> &str {
    let start = html.find("<aside").expect("sidebar");
    &html[start..start + html[start..].find("</aside>").expect("sidebar end")]
}

#[tokio::test]
async fn panel_without_apps_renders_no_app_switcher() {
    let html = render_panel(Vec::new()).await;
    assert!(!html.contains("kxed-fly-app-switcher"), "{html}");
}

#[tokio::test]
async fn app_switcher_renders_in_sidebar_with_external_links_and_active_state() {
    let html = render_panel(vec![
        AppLink::new("Orders", "https://orders.example.com/admin")
            .description("Order fulfillment")
            .icon(Html::text("O"))
            .active(),
        AppLink::new("Billing", "https://billing.example.com/admin")
            .description("Invoices and payouts"),
    ])
    .await;
    let sidebar = aside(&html);
    assert!(sidebar.contains("kxed-fly-app-switcher"), "{sidebar}");
    assert!(
        sidebar.contains("kxed-fly-app-switcher-trigger"),
        "{sidebar}"
    );
    assert!(sidebar.contains("Order fulfillment"), "{sidebar}");
    assert!(sidebar.contains("Invoices and payouts"), "{sidebar}");
    assert!(sidebar.contains("kxed-fly-app-current"), "{sidebar}");
    assert!(sidebar.contains("aria-current=\"true\""), "{sidebar}");
    // 跨应用链接必须走浏览器整页跳转，不挂 data-livecell-navigate。
    let billing_href = "href=\"https://billing.example.com/admin\"";
    let at = sidebar.find(billing_href).expect("billing link");
    let tag_start = sidebar[..at].rfind("<a ").unwrap();
    let tag = &sidebar[tag_start..tag_start + sidebar[tag_start..].find('>').unwrap()];
    assert!(
        !tag.contains("data-livecell-navigate"),
        "cross-app link must not use Livecell navigation: {tag}"
    );
}

#[tokio::test]
async fn app_switcher_disables_unsafe_urls() {
    let html = render_panel(vec![
        AppLink::new("Orders", "/admin").active(),
        AppLink::new("Evil", "javascript:alert(1)"),
    ])
    .await;
    let sidebar = aside(&html);
    assert!(!sidebar.contains("javascript:"), "{sidebar}");
    assert!(sidebar.contains("aria-disabled=\"true\""), "{sidebar}");
}
