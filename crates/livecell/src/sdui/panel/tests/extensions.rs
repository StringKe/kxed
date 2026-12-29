use super::super::{
    HelpAction, HelpCallout, HelpCalloutTone, HelpVideo, LocaleChoice, LocaleSwitch,
    NavigationItem, PageHeader, PanelLayout, SubNavigation, SubNavigationPosition, TimezoneChoice,
    TimezoneSwitch,
};
use crate::sdui::Locale;
use crate::sdui::schema::{ClosureCtx, SchemaComponentExt};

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
        .render_to_string();

    assert!(html.contains("aria-haspopup=\"dialog\""), "{html}");
    assert!(html.contains("aria-expanded=\"false\""), "{html}");
    assert!(
        html.contains("aria-controls=\"kxed-page-help-modal-"),
        "{html}"
    );
    assert!(html.contains("id=\"kxed-page-help-modal-"), "{html}");
    assert!(html.contains("role=\"dialog\""), "{html}");
    // 面板套在弹窗根里，运行时才能把它搬进 Portal 并停用背景。
    let root = html.find("class=\"kxed-modal\"").expect("modal root");
    let panel = html
        .find("kxed-modal-panel kxed-page-help-modal")
        .expect("help panel");
    assert!(root < panel, "{html}");
    assert!(html.contains("x-bind:data-kxed-open=\"open\""), "{html}");
    assert!(
        html.contains("x-on:keydown.escape.window=\"escape($event)\""),
        "{html}"
    );
    assert!(html.contains("x-on:keydown.tab=\"trap($event)\""), "{html}");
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
        .render_to_string();

    assert!(html.contains("Billing Help"), "{html}");
    assert!(html.contains("data-kxed-page-help=\"true\""), "{html}");
    assert!(html.contains("show(&#39;entry&#39;)"), "{html}");
}

#[test]
fn sub_navigation_supports_top_and_sidebar_positions() {
    let top = SubNavigation::make("/admin/settings/general")
        .item(NavigationItem::make("General", "/admin/settings/general"))
        .render_to_string();
    assert!(top.contains("data-kxed-subnav-position=\"top\""), "{top}");

    let sidebar = SubNavigation::make("/admin/settings/general")
        .position(SubNavigationPosition::Sidebar)
        .item(
            NavigationItem::make("General", "/admin/settings/general")
                .icon(crate::sdui::icons::grid())
                .badge_text("3"),
        )
        .item(NavigationItem::make("Docs", "https://docs.example.com").open_in_new_tab())
        .render_to_string();
    assert!(
        sidebar.contains("data-kxed-subnav-position=\"sidebar\""),
        "{sidebar}"
    );
    assert!(sidebar.contains("kxed-sub-nav-icon"), "{sidebar}");
    assert!(sidebar.contains("kxed-badge"), "{sidebar}");
    assert!(sidebar.contains("target=\"_blank\""), "{sidebar}");
    assert!(sidebar.contains("rel=\"noopener noreferrer\""), "{sidebar}");
    assert!(
        !sidebar
            .split("https://docs.example.com")
            .nth(1)
            .unwrap()
            .split("</a>")
            .next()
            .unwrap()
            .contains("data-livecell-navigate"),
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
    .render_to_string();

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
    let radios: Vec<_> = html.split("role=\"menuitemradio\"").skip(1).collect();
    assert_eq!(radios.len(), 3, "{html}");
    let checked: Vec<_> = radios
        .iter()
        .filter(|item| item.contains("aria-checked=\"true\""))
        .collect();
    assert_eq!(checked.len(), 1, "{html}");
    assert!(checked[0].contains("data-kxed-timezone-option=\"Asia/Shanghai\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn locale_switch_renders_short_label_and_csp_safe_click() {
    let zh = Locale::parse("zh-CN").unwrap();
    let ctx = ClosureCtx::empty().with_language(&zh, None);
    let html = LocaleSwitch::make(
        "zh-CN",
        [
            LocaleChoice::new("zh-CN", "简体中文"),
            LocaleChoice::new("en", "English"),
        ],
    )
    .cookie_name("ops_locale")
    .render_schema_to_string(&ctx);

    assert!(html.contains(">中文<"), "{html}");
    assert!(html.contains("语言：简体中文"), "{html}");
    assert!(html.contains("data-kxed-locale=\"zh-CN\""), "{html}");
    assert!(
        html.contains("data-kxed-locale-cookie=\"ops_locale\""),
        "{html}"
    );
    assert!(html.contains("$kxed.setLocale(&quot;en&quot;)"), "{html}");
    let radios: Vec<_> = html.split("role=\"menuitemradio\"").skip(1).collect();
    assert_eq!(radios.len(), 2, "{html}");
    assert!(radios[0].contains("aria-checked=\"true\""), "{html}");
    assert!(radios[1].contains("aria-checked=\"false\""), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn help_action_and_timezone_switch_localize_defaults_in_zh_cn() {
    let zh = Locale::parse("zh-CN").unwrap();
    let ctx = ClosureCtx::empty().with_language(&zh, None);
    let help = HelpAction::make("操作说明").render_schema_to_string(&ctx);
    assert!(help.contains(">帮助<"), "{help}");
    assert!(!help.contains(">Help<"), "{help}");

    let tz = TimezoneSwitch::make(
        "Asia/Shanghai",
        [TimezoneChoice::new("Asia/Shanghai", "上海 (UTC+8)")],
    )
    .render_schema_to_string(&ctx);
    assert!(tz.contains("时区：上海 (UTC+8)"), "{tz}");
    assert!(!tz.contains("Timezone:"), "{tz}");
}
