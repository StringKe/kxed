use super::attribute;
use crate::sdui::feedback::{
    Alert, AlertKind, EmptyState, LoadingOverlay, Skeleton, SkeletonBlock, Spin,
};
use crate::sdui::{Button, Schema, Size, TextInput};

#[test]
fn skeleton_announces_loading_and_hides_its_placeholder_blocks() {
    let html = Skeleton::make()
        .with_avatar()
        .rows(20)
        .round()
        .label("Loading orders")
        .render_to_string();
    assert!(
        html.starts_with(
            "<div class=\"kxed-skeleton kxed-skeleton-active kxed-skeleton-round\" role=\"status\""
        ),
        "{html}"
    );
    assert_eq!(attribute(&html, "aria-busy"), Some("true"));
    assert_eq!(attribute(&html, "aria-live"), Some("polite"));
    assert!(
        html.contains("<span class=\"kxed-sr-only\"><!--kx:t-->Loading orders<!--/kx:t--></span>")
    );
    assert!(html.contains("<div class=\"kxed-skeleton-body\" aria-hidden=\"true\">"));
    assert!(html.contains("kxed-skeleton-avatar kxed-skeleton-circle"));
    assert_eq!(
        html.matches("kxed-skeleton-line").count(),
        12,
        "rows clamp to 12"
    );
    assert_eq!(
        html.matches("--kxed-skeleton-width:61%").count(),
        1,
        "only the last row is short"
    );
}

#[test]
fn skeleton_blocks_clamp_widths_and_loaded_skeleton_renders_its_content() {
    let html = Skeleton::blocks([
        SkeletonBlock::Line { width: 0 },
        SkeletonBlock::Line { width: 250 },
        SkeletonBlock::Button,
    ])
    .render_to_string();
    assert!(html.contains("--kxed-skeleton-width:1%"));
    assert!(html.contains("--kxed-skeleton-width:100%"));
    assert!(html.contains("kxed-skeleton-button"));
    assert!(!html.contains("kxed-skeleton-title"));
    assert_eq!(attribute(&html, "data-kxed-size"), None);
    let still = Skeleton::input().without_animation().render_to_string();
    assert!(!still.contains("kxed-skeleton-active"), "{still}");
    let small = Skeleton::input().size(Size::Xs).render_to_string();
    assert_eq!(attribute(&small, "data-kxed-size"), Some("xs"));
    let loaded = Skeleton::make()
        .loading(false)
        .content(Schema::new().component(TextInput::make("name")))
        .render_to_string();
    assert!(!loaded.contains("kxed-skeleton"));
    assert!(loaded.contains("name=\"name\""), "{loaded}");
    assert!(
        Skeleton::make()
            .loading(false)
            .render_to_string()
            .is_empty()
    );
}

#[test]
fn empty_state_renders_title_description_and_actions_or_a_compact_form() {
    let html = EmptyState::make()
        .title("No orders yet")
        .description("Orders appear here after checkout")
        .actions(Schema::new().component(Button::make("Create order").action("create")))
        .render_to_string();
    assert!(
        html.contains("<p class=\"kxed-empty-title\"><!--kx:t-->No orders yet<!--/kx:t--></p>")
    );
    assert!(html.contains(
        "<p class=\"kxed-empty-description\"><!--kx:t-->Orders appear here after checkout<!--/kx:t--></p>"
    ));
    assert!(html.contains("<div class=\"kxed-empty-icon\" aria-hidden=\"true\"><!--kx:t--><svg"));
    assert!(html.contains("data-livecell-click=\"create\""));
    let simple = EmptyState::make()
        .title("ignored")
        .simple()
        .render_to_string();
    assert!(simple.contains("kxed-empty kxed-empty-simple"));
    assert!(!simple.contains("ignored"));
    assert!(simple.contains("<!--kx:t-->No data<!--/kx:t--></p>"));
}

#[test]
fn spin_follows_server_state_or_the_runtime_in_flight_state() {
    let spinning = Spin::make().tip("Saving").render_to_string();
    assert_eq!(attribute(&spinning, "role"), Some("status"));
    assert!(
        spinning.contains("<span class=\"kxed-spin-tip\"><!--kx:t-->Saving<!--/kx:t--></span>")
    );
    assert!(Spin::make().spinning(false).render_to_string().is_empty());
    let bare = Spin::make().render_to_string();
    assert!(
        bare.contains("<span class=\"kxed-sr-only\"><!--kx:t-->Loading<!--/kx:t--></span>")
            && !bare.contains("kxed-spin-tip"),
        "{bare}"
    );
    assert_eq!(attribute(&bare, "data-kxed-size"), Some("md"));

    let in_flight = Spin::make()
        .while_loading(["save", "publish"])
        .render_to_string();
    assert!(in_flight.contains(" hidden"), "{in_flight}");
    assert!(in_flight.contains("data-livecell-loading=\"\""));
    assert_eq!(
        attribute(&in_flight, "data-livecell-target"),
        Some("save,publish")
    );

    let wrapped = Spin::make()
        .content(Schema::new().raw_html("table"))
        .render_to_string();
    assert!(wrapped.contains("aria-busy=\"true\""));
    assert!(wrapped.contains("data-spinning"));
    assert!(
        wrapped.contains("<div class=\"kxed-spin-content\"><!--kx:t-->table<!--/kx:t--></div>")
    );
    let idle = Spin::make()
        .spinning(false)
        .content(Schema::new().raw_html("table"))
        .render_to_string();
    assert!(!idle.contains("aria-busy"));
    assert!(!idle.contains("kxed-spin-overlay"));
}

#[test]
fn loading_overlay_covers_its_content_and_can_follow_in_flight_commands() {
    let html = crate::sdui::strip_kx_anchors(
        &LoadingOverlay::make()
            .label("Refreshing")
            .content(Schema::new().raw_html("chart"))
            .render_to_string(),
    );
    assert!(
        html.starts_with("<div class=\"kxed-loading-container\" aria-busy=\"true\">chart"),
        "{html}"
    );
    assert!(html.contains("kxed-loading-overlay-backdrop"));
    assert!(html.contains("<span class=\"kxed-sr-only\">Refreshing</span>"));
    let runtime = LoadingOverlay::make()
        .while_loading(["reload"])
        .render_to_string();
    assert!(
        runtime.starts_with("<div class=\"kxed-loading-overlay\" hidden"),
        "{runtime}"
    );
    assert_eq!(attribute(&runtime, "data-livecell-target"), Some("reload"));
    assert!(
        LoadingOverlay::make()
            .visible(false)
            .render_to_string()
            .is_empty()
    );
}

#[test]
fn alert_kinds_map_to_roles_colors_and_optional_dismissal() {
    for (kind, role, color) in [
        (AlertKind::Success, "status", "kxed-color-success"),
        (AlertKind::Info, "status", "kxed-color-info"),
        (AlertKind::Warning, "alert", "kxed-color-warning"),
        (AlertKind::Error, "alert", "kxed-color-danger"),
    ] {
        let html = Alert::make(kind, "Heads up").render_to_string();
        assert_eq!(attribute(&html, "role"), Some(role));
        assert!(html.contains(color));
        assert_eq!(attribute(&html, "data-kind"), Some(kind.token()));
        assert!(
            !html.contains("x-data"),
            "static alerts carry no Alpine scope"
        );
    }
    let html = Alert::error("Sync failed")
        .description("Retry in a minute")
        .actions(Schema::new().component(Button::make("Retry").action("retry")))
        .close_action("dismissNotice")
        .close_label("Dismiss")
        .banner()
        .render_to_string();
    assert!(html.contains("kxed-alert-banner"));
    assert!(html.contains("x-data=\"kxedAlert()\""));
    assert!(html.contains("x-show=\"shown\""));
    assert!(html.contains("x-transition:leave=\"kxed-alert-leave\""));
    assert!(html.contains("x-transition:leave-end=\"kxed-alert-hidden\""));
    assert!(
        !html.contains("x-transition:enter"),
        "alerts arrive with the page and only animate out"
    );
    crate::sdui::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("aria-label=\"Dismiss\""));
    assert!(html.contains("data-livecell-click=\"dismissNotice\""));
    assert!(html.contains(
        "<p class=\"kxed-alert-description\"><!--kx:t-->Retry in a minute<!--/kx:t--></p>"
    ));
    assert!(!html.contains("kxed-alert-icon"), "{html}");
    let iconed = Alert::info("Note")
        .icon(crate::sdui::icons::info())
        .render_to_string();
    assert!(iconed.contains("kxed-alert-icon"), "{iconed}");
}

/// 只有正文的提示不出标题行，文字按说明样式渲染（常规字重、正文色），语义色与读屏角色仍随类型。
#[test]
fn alert_message_renders_body_text_without_a_title() {
    let html = Alert::message(AlertKind::Info, "Settings are read-only").render_to_string();
    assert!(!html.contains("kxed-alert-title"), "{html}");
    assert!(
        html.contains(
            "<p class=\"kxed-alert-description\"><!--kx:t-->Settings are read-only<!--/kx:t--></p>"
        ),
        "{html}"
    );
    assert!(html.contains("role=\"status\""), "{html}");
}

#[test]
fn alert_visible_when_hides_server_side_and_merges_with_closable() {
    use crate::sdui::{ClosureCtx, Condition, RenderOperation, SchemaComponentExt, Viewer};
    use std::collections::BTreeMap;
    let render = |alert: &Alert, state: &serde_json::Value| {
        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let ctx = ClosureCtx::for_render(&errors, state, &viewer, RenderOperation::Direct, false);
        alert.render_schema_to_string(&ctx)
    };
    let alert = Alert::warning("Too heavy").visible_when(Condition::field("weight").gt(100.0));
    let shown = render(&alert, &serde_json::json!({"weight": "101"}));
    assert!(shown.contains("x-show=\"$when\""), "{shown}");
    assert!(!shown.contains("display:none"), "{shown}");
    crate::sdui::csp_subset::assert_csp_subset(&shown);
    let hidden = render(&alert, &serde_json::json!({"weight": "100"}));
    assert!(hidden.contains("display:none"), "{hidden}");

    let closable = Alert::warning("Too heavy")
        .closable()
        .visible_when(Condition::field("weight").gt(100.0));
    let html = render(&closable, &serde_json::json!({"weight": 5}));
    assert!(html.contains("x-show=\"shown &amp;&amp; $when\""), "{html}");
    assert!(html.contains("x-data=\"kxedAlert()\""), "{html}");
    assert!(html.contains("display:none"), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
}
