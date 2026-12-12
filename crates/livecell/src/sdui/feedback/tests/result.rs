use super::attribute;
use crate::sdui::feedback::{ResultStatus, ResultView};
use crate::sdui::{Button, Schema};

const STATUSES: [(ResultStatus, &str, &str, &str); 7] = [
    (
        ResultStatus::Success,
        "success",
        "status",
        "kxed-color-success",
    ),
    (ResultStatus::Error, "error", "alert", "kxed-color-danger"),
    (ResultStatus::Info, "info", "status", "kxed-color-info"),
    (
        ResultStatus::Warning,
        "warning",
        "status",
        "kxed-color-warning",
    ),
    (
        ResultStatus::Forbidden,
        "403",
        "status",
        "kxed-color-warning",
    ),
    (
        ResultStatus::NotFound,
        "404",
        "status",
        "kxed-color-default",
    ),
    (
        ResultStatus::ServerError,
        "500",
        "alert",
        "kxed-color-danger",
    ),
];

#[test]
fn every_status_renders_its_token_role_color_and_default_title() {
    for (status, token, role, color) in STATUSES {
        let html = ResultView::make(status).render_to_string();
        assert_eq!(attribute(&html, "data-status"), Some(token), "{html}");
        assert_eq!(attribute(&html, "role"), Some(role), "{html}");
        assert!(html.contains(color), "{token}: {html}");
        assert!(
            html.contains(&format!(
                "<!--kx:t-->{}<!--/kx:t--></h2>",
                status.default_title(&crate::sdui::ClosureCtx::empty())
            )),
            "{html}"
        );
        assert!(
            html.contains("<div class=\"kxed-result-icon\" aria-hidden=\"true\">"),
            "{html}"
        );
    }
}

#[test]
fn http_statuses_draw_an_illustration_with_their_code_and_semantic_statuses_draw_a_glyph() {
    for (status, code) in [
        (ResultStatus::Forbidden, "403"),
        (ResultStatus::NotFound, "404"),
        (ResultStatus::ServerError, "500"),
    ] {
        let html = ResultView::make(status).render_to_string();
        assert!(
            html.contains(&format!(
                "<span class=\"kxed-result-code\"><!--kx:t-->{code}<!--/kx:t--></span>"
            )),
            "{html}"
        );
        assert!(html.contains("<svg class=\"kxed-result-art\""), "{html}");
    }
    let success = ResultView::success().render_to_string();
    assert!(success.contains("<svg"));
    assert!(!success.contains("kxed-result-code"));
}

#[test]
fn title_subtitle_and_extra_are_escaped_and_ordered() {
    let html = ResultView::not_found()
        .title("Order <42> missing")
        .subtitle("It was deleted & archived")
        .extra(Schema::new().component(Button::make("Back to orders").action("back")))
        .content(Schema::new().raw_html("detail"))
        .render_to_string();
    assert!(html.contains("Order &lt;42&gt; missing"));
    assert!(html.contains("It was deleted &amp; archived"));
    let title = html.find("kxed-result-title").unwrap();
    let extra = html.find("kxed-result-extra").unwrap();
    let content = html.find("kxed-result-content").unwrap();
    assert!(title < extra && extra < content);
    assert!(html.contains("data-livecell-click=\"back\""));
    let (_, assets) = crate::sdui::render_with_assets(|sink| ResultView::success().render(sink));
    assert!(assets.iter().any(|asset| matches!(
        asset,
        crate::sdui::ViewAsset::StyleSheet { href, .. } if href.ends_with("feedback.css")
    )));
}
