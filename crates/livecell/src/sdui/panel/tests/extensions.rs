use super::super::{
    HelpAction, HelpCallout, HelpCalloutTone, HelpVideo, NavigationItem, PageHeader, PanelLayout,
    SubNavigation, SubNavigationPosition, TimezoneChoice, TimezoneSwitch,
};

#[test]
fn page_header_help_action_renders_callout_and_safe_video_modal() {
    let help = HelpAction::make("Order Workflow Guide")
        .trigger_label("Guide")
        .description("How fulfillment works")
        .callout(
            HelpCallout::make("Tip", "Use filters to narrow by region.")
                .tone(HelpCalloutTone::Tip)
                .image("/docs/workflow.png", "Workflow diagram"),
        )
        .video(
            HelpVideo::make("Walkthrough", "https://cdn.example.com/walkthrough.mp4")
                .poster("https://cdn.example.com/poster.png")
                .caption("2 min overview"),
        )
        .video(HelpVideo::embed(
            "Embed Demo",
            "https://player.example.com/embed/123",
        ))
        .video(HelpVideo::make("Unsafe", "javascript:alert(1)"));

    let html = PageHeader::make("Orders")
        .subheading("Manage daily orders")
        .help_action(help)
        .render()
        .into_string();

    assert!(html.contains("aria-haspopup=\"dialog\""), "{html}");
    assert!(html.contains("role=\"dialog\""), "{html}");
    assert!(html.contains("Order Workflow Guide"), "{html}");
    assert!(html.contains("data-kxed-callout-tone=\"tip\""), "{html}");
    assert!(html.contains("/docs/workflow.png"), "{html}");
    assert!(html.contains("<video "), "{html}");
    assert!(
        html.contains("https://cdn.example.com/walkthrough.mp4"),
        "{html}"
    );
    assert!(html.contains("<iframe "), "{html}");
    assert!(
        html.contains("sandbox=\"allow-scripts allow-same-origin allow-presentation\""),
        "{html}"
    );
    assert!(!html.contains("javascript:alert"), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn panel_layout_accepts_help_action_in_header() {
    let html = PanelLayout::make()
        .heading("Billing")
        .help_action(HelpAction::make("Billing Help").callout(HelpCallout::make("Note", "Monthly")))
        .render()
        .into_string();

    assert!(html.contains("Billing Help"), "{html}");
    assert!(html.contains("data-kxed-page-help=\"true\""), "{html}");
}

#[test]
fn sub_navigation_supports_top_and_sidebar_positions() {
    let top = SubNavigation::make("/admin/settings/general")
        .item(NavigationItem::make("General", "/admin/settings/general"))
        .render()
        .into_string();
    assert!(top.contains("data-kxed-subnav-position=\"top\""), "{top}");

    let sidebar = SubNavigation::make("/admin/settings/general")
        .position(SubNavigationPosition::Sidebar)
        .item(NavigationItem::make("General", "/admin/settings/general"))
        .render()
        .into_string();
    assert!(
        sidebar.contains("data-kxed-subnav-position=\"sidebar\""),
        "{sidebar}"
    );
}

#[test]
fn timezone_switch_renders_clock_pinned_group_and_csp_safe_actions() {
    let html = TimezoneSwitch::make(
        "Asia/Shanghai",
        [
            TimezoneChoice::new("UTC", "UTC").pinned(),
            TimezoneChoice::new("Asia/Shanghai", "Shanghai (UTC+8)").pinned(),
            TimezoneChoice::new("America/New_York", "New York"),
        ],
    )
    .clock_text("14:30")
    .render()
    .into_string();

    assert!(html.contains("data-kxed-tz-clock=\"true\""), "{html}");
    assert!(html.contains(">14:30<"), "{html}");
    assert!(html.contains("data-kxed-tz-group=\"pinned\""), "{html}");
    assert!(html.contains("data-kxed-tz-group=\"other\""), "{html}");
    assert!(html.contains("kxed-menu-divider"), "{html}");
    assert!(
        html.contains("data-livecell-click=\"$panel.set_timezone\""),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-timezone-option=\"Asia/Shanghai\""),
        "{html}"
    );
    crate::sdui::csp_subset::assert_csp_subset(&html);
}
