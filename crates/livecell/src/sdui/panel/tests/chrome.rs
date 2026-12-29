use super::super::{Brand, Navigation, NavigationItem, NavigationMode, RouteSkeleton, ThemeSwitch};
use crate::sdui::{ClosureCtx, PreEscaped, render_to_string};

#[test]
fn an_item_declares_the_loading_skeleton_shape_on_its_link_in_both_navigations() {
    let tree = Navigation::new()
        .items([
            NavigationItem::make("Orders", "/orders").skeleton(RouteSkeleton::List),
            NavigationItem::make("New order", "/orders/new").skeleton(RouteSkeleton::Form),
            NavigationItem::make("Settings", "/settings").skeleton(RouteSkeleton::TabbedForm),
            NavigationItem::make("Home", "/home"),
        ])
        .resolve_public("/");
    let ctx = ClosureCtx::empty();
    let side = render_to_string(|sink| {
        crate::sdui::panel::navigation::render_navigation(&tree, &ctx, "Main", sink);
    });
    let top = render_to_string(|sink| {
        crate::sdui::panel::navigation::render_top_navigation(
            &tree,
            &ctx,
            "Main",
            NavigationMode::Top,
            sink,
        );
    });
    for html in [side, top] {
        let tag = |href: &str| {
            html.split('<')
                .find(|tag| tag.contains(&format!("href=\"{href}\"")))
                .expect("link")
                .to_owned()
        };
        assert!(
            tag("/orders").contains("data-kxed-skeleton=\"list\""),
            "{html}"
        );
        assert!(
            tag("/orders/new").contains("data-kxed-skeleton=\"form\""),
            "{html}"
        );
        assert!(
            tag("/settings").contains("data-kxed-skeleton=\"form-tabs\""),
            "{html}"
        );
        assert!(!tag("/home").contains("data-kxed-skeleton"), "{html}");
    }
}

#[test]
fn theme_switch_only_touches_browser_state() {
    let html = ThemeSwitch::make().render_to_string();
    let light = html.find(">Light<").expect("light option");
    let dark = html.find(">Dark<").expect("dark option");
    let auto = html.find(">Auto<").expect("auto option");
    assert!(light < dark && dark < auto);
    assert!(!html.contains("data-livecell-click"));
    assert!(!html.contains("data-livecell-model"));
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn theme_switch_is_one_icon_button_opening_a_menu_of_modes() {
    let html = ThemeSwitch::make().render_to_string();
    assert_eq!(html.matches("aria-haspopup=\"menu\"").count(), 1, "{html}");
    assert!(html.contains("aria-label=\"Theme: Auto\""), "{html}");
    assert!(!html.contains(" title="), "{html}");
    assert!(
        html.contains("x-bind:aria-label=\"modeLabel($el)\""),
        "按钮名称随当前档位改：{html}"
    );
    for name in [
        "data-kxed-light-label=\"Theme: Light\"",
        "data-kxed-dark-label=\"Theme: Dark\"",
        "data-kxed-system-label=\"Theme: Auto\"",
        "data-kxed-label=\"Theme\"",
    ] {
        assert!(html.contains(name), "{name}: {html}");
    }
    assert!(html.contains("x-data=\"kxedThemeSwitch()\""), "{html}");
    assert!(html.contains("role=\"menu\""));
    assert_eq!(html.matches("role=\"menuitemradio\"").count(), 3);
    for mode in ["light", "dark", "system"] {
        let set = format!("x-on:click=\"setMode(&#39;{mode}&#39;)\"");
        assert!(html.contains(&set), "{mode}: {html}");
    }
    let current: Vec<_> = html
        .split("role=\"menuitemradio\"")
        .skip(1)
        .filter(|item| item.contains("aria-checked=\"true\""))
        .collect();
    assert_eq!(current.len(), 1, "首帧只有一档是当前档：{html}");
    assert!(current[0].contains(">Auto<"), "首帧按跟随系统：{html}");
}

#[test]
fn brand_without_logo_keeps_an_initial_mark_for_the_collapsed_sidebar() {
    let html = Brand::make("星河数码").render_to_string();
    assert!(
        html.contains("<span class=\"kxed-brand-initial\" aria-hidden=\"true\""),
        "{html}"
    );
    assert!(html.contains("><!--kx:t-->星<!--/kx:t--></span>"), "{html}");
    let logo = Brand::make("星河数码")
        .logo(PreEscaped("L".to_owned()))
        .render_to_string();
    assert!(!logo.contains("kxed-brand-initial"), "{logo}");
}

#[test]
fn brand_renders_both_themed_images_and_a_wordmark_stands_in_for_the_name() {
    let html = Brand::make("Kxed")
        .logo_image_themed("/mark-light.svg", "/mark-dark.svg", "")
        .wordmark_image_themed("/word-light.svg", "/word-dark.svg")
        .url("/")
        .render_to_string();
    for (class, src) in [
        ("kxed-brand-light", "/mark-light.svg"),
        ("kxed-brand-dark", "/mark-dark.svg"),
        ("kxed-brand-light", "/word-light.svg"),
        ("kxed-brand-dark", "/word-dark.svg"),
    ] {
        assert!(
            html.contains(&format!("class=\"{class}\"")) && html.contains(src),
            "{src}: {html}"
        );
    }
    assert!(html.contains("class=\"kxed-brand-wordmark\""), "{html}");
    assert!(html.contains("data-kxed-wordmark"), "{html}");
    assert!(
        html.contains("<span class=\"kxed-sr-only\"><!--kx:t-->Kxed<!--/kx:t--></span>"),
        "名称只剩可访问名：{html}"
    );
    assert!(!html.contains("kxed-brand-name"), "{html}");
}

#[test]
fn brand_drops_an_unsafe_image_source_but_keeps_the_other_theme() {
    let html = Brand::make("Kxed")
        .logo_image_themed("/mark-light.svg", "javascript:alert(1)", "")
        .render_to_string();
    assert!(!html.contains("javascript:"), "{html}");
    assert!(html.contains("/mark-light.svg"), "{html}");
}

#[test]
fn brand_refuses_to_emit_an_unsafe_href() {
    let html = Brand::make("Acme")
        .url("javascript:alert(1)")
        .render_to_string();
    assert!(!html.contains("javascript:"));
    assert!(!html.contains("<a "));
    assert!(html.contains("class=\"kxed-brand\""));
}
