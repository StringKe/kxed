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
        .active()
        .round()
        .label("Loading orders")
        .render()
        .into_string();
    assert!(
        html.starts_with(
            "<div class=\"kxed-skeleton kxed-skeleton-active kxed-skeleton-round\" role=\"status\""
        ),
        "{html}"
    );
    assert_eq!(attribute(&html, "aria-busy"), Some("true"));
    assert_eq!(attribute(&html, "aria-live"), Some("polite"));
    assert!(html.contains("<span class=\"kxed-sr-only\">Loading orders</span>"));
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
    .render()
    .into_string();
    assert!(html.contains("--kxed-skeleton-width:1%"));
    assert!(html.contains("--kxed-skeleton-width:100%"));
    assert!(html.contains("kxed-skeleton-button"));
    assert!(!html.contains("kxed-skeleton-title"));
    assert_eq!(attribute(&html, "data-kxed-size"), None);
    let small = Skeleton::input().size(Size::Sm).render().into_string();
    assert_eq!(attribute(&small, "data-kxed-size"), Some("sm"));
    let loaded = Skeleton::make()
        .loading(false)
        .content(Schema::new().component(TextInput::make("name")))
        .render()
        .into_string();
    assert!(!loaded.contains("kxed-skeleton"));
    assert!(loaded.contains("name=\"name\""), "{loaded}");
    assert!(Skeleton::make()
        .loading(false)
        .render()
        .__rendered()
        .is_empty());
}

#[test]
fn empty_state_renders_title_description_and_actions_or_a_compact_form() {
    let html = EmptyState::make()
        .title("No orders yet")
        .description("Orders appear here after checkout")
        .actions(Schema::new().component(Button::make("Create order").action("create")))
        .render()
        .into_string();
    assert!(html.contains("<p class=\"kxed-empty-title\">No orders yet</p>"));
    assert!(
        html.contains("<p class=\"kxed-empty-description\">Orders appear here after checkout</p>")
    );
    assert!(html.contains("<div class=\"kxed-empty-icon\" aria-hidden=\"true\"><svg"));
    assert!(html.contains("data-livecell-click=\"create\""));
    let simple = EmptyState::make()
        .title("ignored")
        .simple()
        .render()
        .into_string();
    assert!(simple.contains("kxed-empty kxed-empty-simple"));
    assert!(!simple.contains("ignored"));
    assert!(simple.contains(">No data</p>"));
}

#[test]
fn spin_follows_server_state_or_the_runtime_in_flight_state() {
    let spinning = Spin::make().tip("Saving").render().into_string();
    assert_eq!(attribute(&spinning, "role"), Some("status"));
    assert!(spinning.contains("<span class=\"kxed-spin-tip\">Saving</span>"));
    assert!(Spin::make()
        .spinning(false)
        .render()
        .__rendered()
        .is_empty());
    let bare = Spin::make().render().into_string();
    assert!(
        bare.contains("<span class=\"kxed-spin-tip\">Loading</span>"),
        "a lone spinner says what it waits for: {bare}"
    );
    let silent = Spin::make().silent().render().into_string();
    assert!(
        silent.contains("<span class=\"kxed-sr-only\">Loading</span>")
            && !silent.contains("kxed-spin-tip"),
        "{silent}"
    );

    let in_flight = Spin::make()
        .while_loading(["save", "publish"])
        .render()
        .into_string();
    assert!(in_flight.contains(" hidden"), "{in_flight}");
    assert!(in_flight.contains("data-livecell-loading=\"\""));
    assert_eq!(
        attribute(&in_flight, "data-livecell-target"),
        Some("save,publish")
    );

    let wrapped = Spin::make()
        .content(Schema::new().html(crate::sdui::Html::text("table")))
        .render()
        .into_string();
    assert!(wrapped.contains("aria-busy=\"true\""));
    assert!(wrapped.contains("data-spinning"));
    assert!(wrapped.contains("<div class=\"kxed-spin-content\">table</div>"));
    let idle = Spin::make()
        .spinning(false)
        .content(Schema::new().html(crate::sdui::Html::text("table")))
        .render()
        .into_string();
    assert!(!idle.contains("aria-busy"));
    assert!(!idle.contains("kxed-spin-overlay"));
}

#[test]
fn loading_overlay_covers_its_content_and_can_follow_in_flight_commands() {
    let html = LoadingOverlay::make()
        .label("Refreshing")
        .content(Schema::new().html(crate::sdui::Html::text("chart")))
        .render()
        .into_string();
    assert!(
        html.starts_with("<div class=\"kxed-loading-container\" aria-busy=\"true\">chart"),
        "{html}"
    );
    assert!(html.contains("kxed-loading-overlay-backdrop"));
    assert!(html.contains("<span class=\"kxed-sr-only\">Refreshing</span>"));
    let runtime = LoadingOverlay::make()
        .while_loading(["reload"])
        .render()
        .into_string();
    assert!(
        runtime.starts_with("<div class=\"kxed-loading-overlay\" hidden"),
        "{runtime}"
    );
    assert_eq!(attribute(&runtime, "data-livecell-target"), Some("reload"));
    assert!(LoadingOverlay::make()
        .visible(false)
        .render()
        .__rendered()
        .is_empty());
}

#[test]
fn alert_kinds_map_to_roles_colors_and_optional_dismissal() {
    for (kind, role, color) in [
        (AlertKind::Success, "status", "kxed-color-success"),
        (AlertKind::Info, "status", "kxed-color-info"),
        (AlertKind::Warning, "alert", "kxed-color-warning"),
        (AlertKind::Error, "alert", "kxed-color-danger"),
    ] {
        let html = Alert::make(kind, "Heads up").render().into_string();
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
        .render()
        .into_string();
    assert!(html.contains("kxed-alert-banner"));
    assert!(html.contains("x-data=\"{shown:true}\""));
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
    assert!(html.contains("<p class=\"kxed-alert-description\">Retry in a minute</p>"));
    let bare = Alert::info("Note").without_icon().render().into_string();
    assert!(!bare.contains("kxed-alert-icon"));
}
