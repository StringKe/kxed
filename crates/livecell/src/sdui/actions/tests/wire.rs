use crate::sdui::actions::{Action, Link};
use serde_json::json;

#[test]
fn action_without_modal_dispatches_structured_call() {
    let html = Action::make("archive")
        .label("Archive")
        .arguments([json!(42)])
        .metadata(json!({"source": "row"}))
        .render()
        .into_string();
    assert!(html.contains("data-livecell-click=\"archive\""));
    assert!(html.contains("data-livecell-params=\"[42]\""));
    assert!(html.contains("source"));
    assert!(!html.contains("x-data"));
}

#[test]
fn link_only_emits_relative_and_http_hrefs() {
    for hostile in [
        "javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
        "JavaScript:alert(1)",
        " javascript:alert(1)",
    ] {
        let html = Link::make("go", hostile).render().into_string();
        assert!(!html.contains("href="), "{hostile} kept its href");
        assert!(html.contains("aria-disabled=\"true\""));
        assert!(!html.contains("data-livecell-navigate"));
        assert!(!html.to_ascii_lowercase().contains("script:"));
    }
    let html = Link::make("go", "/next?tab=1").render().into_string();
    assert!(html.contains("href=\"/next?tab=1\""));
    assert!(html.contains("data-livecell-navigate"));
    let html = Link::make("go", "https://example.test/x")
        .external()
        .render()
        .into_string();
    assert!(html.contains("href=\"https://example.test/x\""));
    assert!(!html.contains("data-livecell-navigate"));
}

#[test]
fn link_new_tab_shorthand_breaks_the_opener_reference() {
    let html = Link::make("Docs", "https://example.test")
        .external()
        .open_in_new_tab()
        .render()
        .into_string();
    assert!(html.contains("target=\"_blank\""));
    assert!(html.contains("rel=\"noopener noreferrer\""));
}

#[test]
fn disabled_links_render_without_a_navigable_target() {
    for link in [
        Link::make("Export", "/export").disabled(),
        Link::make("Export", "/export").button().disabled(),
        Link::make("Export", "/export").disabled_if(|_: &crate::sdui::ClosureCtx<'_>| true),
    ] {
        let html = link.render().into_string();
        assert!(!html.contains("href="), "{html}");
        assert!(!html.contains("data-livecell-navigate"), "{html}");
        assert!(html.contains("aria-disabled=\"true\""), "{html}");
        assert!(html.contains("tabindex=\"-1\""), "{html}");
        assert!(html.contains("data-kxed-disabled"), "{html}");
        assert!(!html.contains(" disabled"), "{html}");
    }
    let html = Link::make("Export", "/export")
        .disabled_if(false)
        .render()
        .into_string();
    assert!(html.contains("href=\"/export\""));
    assert!(html.contains("data-livecell-navigate"));
    assert!(!html.contains("aria-disabled"));
}
