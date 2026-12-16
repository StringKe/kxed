//! Panel 下未登记的地址：外壳与导航照常出，主体是「页面不存在」，返回入口回到 Panel 首页。

use super::{Access, Counter};
use crate::fly::panel::{Layout, Panel};
use crate::sdui::{
    LiveComponent, LiveError, LiveResult, LivecellRuntime, MountCtx, MountError, RenderCtx,
    RenderSsr, Viewer,
};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn counter() -> Counter {
    Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    }
}

fn panel(base: &str) -> Panel {
    Panel::new("admin", base, Arc::new(Access(AtomicBool::new(true)))).page(
        "work",
        "Workbench",
        counter,
    )
}

async fn mount(runtime: &LivecellRuntime, path: &str) -> Result<String, MountError> {
    let page = runtime
        .mount(path, None, Viewer::authenticated("alice"))
        .await?;
    Ok(page.html)
}

#[tokio::test]
async fn unknown_paths_render_the_not_found_page_inside_the_panel_shell() {
    let runtime = LivecellRuntime::default();
    panel("/admin").register(&runtime).unwrap();
    for path in ["/admin/ghost", "/admin/ghost/deeper/still"] {
        let html = mount(&runtime, path).await.unwrap();
        assert!(html.contains("<aside"), "{html}");
        assert!(html.contains("href=\"/admin/work\""), "{html}");
        assert!(html.contains("Page not found"), "{html}");
        assert!(html.contains("href=\"/admin\""), "{html}");
        assert_eq!(html.matches("<h1").count(), 1, "{html}");
        assert!(html.contains("<h1 class=\"kxed-result-title\">"), "{html}");
    }
}

/// 用户报障要给得出请求编号：编号来自 Viewer，页面带复制键；没有编号时整行不出现。
#[tokio::test]
async fn the_not_found_page_shows_a_copyable_request_id_when_the_viewer_has_one() {
    let runtime = LivecellRuntime::default();
    panel("/admin").register(&runtime).unwrap();
    let with_id = runtime
        .mount(
            "/admin/ghost",
            None,
            Viewer::authenticated("alice").with_request_id("req-404-abc"),
        )
        .await
        .unwrap()
        .html;
    let with_id = crate::fly::strip_kx_anchors(&with_id);
    assert!(with_id.contains("kxed-result-request-id"), "{with_id}");
    assert!(with_id.contains("<code>req-404-abc</code>"), "{with_id}");
    assert!(
        with_id.contains("data-livecell-copy=\"req-404-abc\""),
        "{with_id}"
    );
    let without_id = mount(&runtime, "/admin/ghost").await.unwrap();
    assert!(
        !without_id.contains("kxed-result-request-id"),
        "{without_id}"
    );
}

#[tokio::test]
async fn the_not_found_page_answers_with_a_real_404_and_registered_pages_with_200() {
    let runtime = LivecellRuntime::default();
    panel("/admin").register(&runtime).unwrap();
    let status = |path: &'static str| {
        let runtime = &runtime;
        async move {
            let page = runtime
                .mount(path, None, Viewer::authenticated("alice"))
                .await
                .unwrap();
            page.chrome.status_or_ok()
        }
    };
    assert_eq!(status("/admin/ghost").await, 404);
    assert_eq!(status("/admin/work").await, 200);
}

#[tokio::test]
async fn registered_pages_win_over_the_not_found_fallback() {
    let runtime = LivecellRuntime::default();
    panel("/admin").register(&runtime).unwrap();
    let html = mount(&runtime, "/admin/work").await.unwrap();
    assert!(!html.contains("Page not found"), "{html}");
}

#[tokio::test]
async fn a_panel_with_a_parameter_right_under_its_base_keeps_its_own_routing() {
    let runtime = LivecellRuntime::default();
    panel("/admin")
        .hidden_page("{slug}", counter)
        .register(&runtime)
        .unwrap();
    let html = mount(&runtime, "/admin/anything").await.unwrap();
    assert!(!html.contains("Page not found"), "{html}");
}

#[tokio::test]
async fn a_panel_at_the_site_root_does_not_swallow_sibling_paths() {
    let runtime = LivecellRuntime::default();
    panel("/").register(&runtime).unwrap();
    assert!(matches!(
        mount(&runtime, "/ghost").await,
        Err(MountError::NotFound)
    ));
}

/// 详情页按编号取不到记录：自定义页面只管报 `NotFound`，不必自己画结果页。
struct Gone;

impl LiveComponent for Gone {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        Err(LiveError::not_found("Order not found"))
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {}
}

fn orders(layout: Layout) -> Panel {
    panel("/admin")
        .layout(layout)
        .page("orders", "Orders", counter)
        .hidden_page("orders/{id}/detail", || Gone)
}

#[tokio::test]
async fn a_page_that_reports_not_found_renders_the_missing_record_page_inside_the_panel() {
    let runtime = LivecellRuntime::default();
    orders(Layout::side()).register(&runtime).unwrap();
    let page = runtime
        .mount(
            "/admin/orders/9/detail",
            None,
            Viewer::authenticated("alice"),
        )
        .await
        .unwrap();
    assert_eq!(page.chrome.status_or_ok(), 404);
    let html = page.html;
    assert!(html.contains("<aside"), "{html}");
    assert!(
        html.contains("Record not found") && html.contains("Order not found"),
        "{html}"
    );
    assert!(
        html.contains("href=\"/admin/orders\"") && html.contains("Back to Orders"),
        "{html}"
    );
}

#[tokio::test]
async fn not_found_pages_are_not_remembered_by_the_tab_bar() {
    let runtime = LivecellRuntime::default();
    orders(Layout::mix().tabs_bar()).register(&runtime).unwrap();
    let html = |path: &'static str| {
        let runtime = &runtime;
        async move { mount(runtime, path).await.unwrap() }
    };
    assert!(html("/admin/work").await.contains("data-kxed-tabs-key"));
    for path in ["/admin/orders/9/detail", "/admin/ghost"] {
        assert!(!html(path).await.contains("data-kxed-tabs-key"), "{path}");
    }
}
