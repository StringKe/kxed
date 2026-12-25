use crate::fly::parts::{
    ACTION_SELECT_PAGE_TAB, PageTabItem, PageTabs, parse_tab_query, with_tab_query,
};
use crate::sdui::{
    ComponentEvent, Effect, EventCtx, Icon, LiveComponent, LiveResult, LivecellRuntime, MountCtx,
    RenderCtx, RenderSsr, RenderSsrExt, Viewer,
};
use serde_json::json;

#[test]
fn tab_query_helpers_preserve_other_params_and_support_reset_keys() {
    assert_eq!(
        parse_tab_query(Some("foo=1&market=in&bar=2"), "market"),
        Some("in".to_owned())
    );
    assert_eq!(parse_tab_query(Some("foo=1"), "market"), None);
    let (url, encoded) = with_tab_query(
        "/demo-rtp",
        Some("foo=1&market=us&preview_page=3"),
        "market",
        "br",
        &["preview_page".to_owned()],
    );
    assert_eq!(url, "/demo-rtp?foo=1&market=br");
    assert_eq!(encoded, "foo=1&market=br");
}

#[test]
fn page_tabs_fallback_disabled_hide_when_single_and_frameless_markup() {
    let mut single = PageTabs::new([PageTabItem::new("in", "India")]).without_single_tab_bar();
    single.sync_location("/settings", None);
    assert!(!single.is_visible());
    assert_eq!(single.active_slug(), Some("in"));
    assert!(
        single
            .render(RenderCtx::new("test", 0))
            .render_to_string()
            .is_empty()
    );

    let mut tabs = PageTabs::new([
        PageTabItem::new("disabled", "Disabled").with_disabled(true),
        PageTabItem::new("in", "India")
            .icon(Icon::Globe)
            .badge_count(3),
        PageTabItem::new("br", "Brazil").badge("Beta"),
    ])
    .query_key("market")
    .without_single_tab_bar();

    // 缺省或指向禁用项时自动回退到首个可用项。
    tabs.sync_location("/demo-rtp", Some("market=disabled&sort=asc"));
    assert!(tabs.is_visible());
    assert_eq!(tabs.active_slug(), Some("in"));
    assert_eq!(tabs.url_for("br"), "/demo-rtp?sort=asc&market=br");

    let html =
        crate::fly::strip_kx_anchors(&tabs.render(RenderCtx::new("test", 0)).render_to_string());
    assert!(html.contains("class=\"kxed-tab-list\""));
    assert!(!html.contains("data-kxed-surface"));
    assert!(html.contains("href=\"/demo-rtp?sort=asc&amp;market=br\""));
    assert!(html.contains("data-livecell-navigate=\"true\""));
    assert!(html.contains("aria-selected=\"true\""));
    assert!(html.contains("disabled"));
    assert!(html.contains("Beta"));
    assert!(html.contains(">3</span>"));
}

struct TabHostPage {
    tabs: PageTabs,
}

impl LiveComponent for TabHostPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.tabs.sync_mount(ctx);
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let _ = self.tabs.handle_event(&event, ctx);
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        self.tabs.render(ctx)
    }
}

#[tokio::test]
async fn page_tabs_handle_event_updates_active_and_navigates_with_preserved_query() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/demo-rtp", || TabHostPage {
            tabs: PageTabs::new([
                PageTabItem::new("in", "India"),
                PageTabItem::new("br", "Brazil"),
                PageTabItem::new("locked", "Locked").with_disabled(true),
            ])
            .query_key("market"),
        })
        .unwrap();

    let mut page = runtime
        .test("/demo-rtp?view=full&market=in", Viewer::anonymous())
        .await
        .unwrap();
    page.assert_see("data-kxed-page-tab=\"in\"");

    // 禁用项不允许程序化切换。
    let ignored = page
        .call(ACTION_SELECT_PAGE_TAB, [json!("locked")])
        .await
        .unwrap();
    assert!(
        !ignored
            .effects
            .iter()
            .any(|e| matches!(e, Effect::Navigate { .. }))
    );

    let switched = page
        .call(ACTION_SELECT_PAGE_TAB, [json!("br")])
        .await
        .unwrap();
    assert!(switched.effects.iter().any(|e| matches!(
        e,
        Effect::Navigate { url, .. } if url == "/demo-rtp?view=full&market=br"
    )));
}
