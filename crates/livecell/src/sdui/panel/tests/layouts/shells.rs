use super::super::admin_navigation;
use super::region;
use crate::sdui::SchemaNode;
use crate::sdui::panel::{
    AppLayout, Brand, NavigationItem, NavigationMode, PageLayout, PanelLayout, SubNavigation,
};

#[test]
fn page_layout_renders_generic_public_shell_without_sidebar_or_admin_chrome() {
    let html = PageLayout::make()
        .brand(Brand::make("Acme"))
        .header_end(SchemaNode::view("Docs"))
        .heading("Welcome")
        .wide()
        .child(SchemaNode::view("Landing body"))
        .footer(SchemaNode::view("© Acme"))
        .render_to_string();

    assert!(html.contains("class=\"kxed-page-layout\""), "{html}");
    assert!(html.contains("data-kxed-layout=\"page\""), "{html}");
    assert!(html.contains("data-kxed-content=\"wide\""), "{html}");
    assert!(html.contains("class=\"kxed-page-header\""), "{html}");
    assert!(html.contains("class=\"kxed-page-main\""), "{html}");
    assert!(html.contains("class=\"kxed-page-footer\""), "{html}");
    assert!(html.contains("Landing body"), "{html}");
    assert!(html.contains("© Acme"), "{html}");
    assert!(!html.contains("kxed-panel-sidebar"), "{html}");
    assert!(!html.contains("kxed-panel-toggle"), "{html}");
    assert!(!html.contains("kxed-theme-switch"), "{html}");
}

#[test]
fn app_layout_renders_topbar_subnav_and_back_link_without_sidebar_or_toggle() {
    let sub_nav = SubNavigation::make("/account/profile")
        .item(NavigationItem::make("Profile", "/account/profile"))
        .item(NavigationItem::make("Sessions", "/account/sessions"));

    let html = AppLayout::make()
        .brand(Brand::make("Acme Admin").url("/admin"))
        .back_link("Back to panel", "/admin")
        .topbar_end(SchemaNode::view("UserMenuSlot"))
        .sub_navigation(sub_nav)
        .heading("Account")
        .child(SchemaNode::view("Profile body"))
        .render_to_string();

    assert!(html.contains("data-kxed-layout=\"app\""), "{html}");
    assert!(html.contains("kxed-app-layout"), "{html}");
    assert!(html.contains("Acme Admin"), "{html}");
    assert!(html.contains("kxed-app-back"), "{html}");
    assert!(html.contains("Back to panel"), "{html}");
    assert!(html.contains("UserMenuSlot"), "{html}");
    assert!(html.contains("kxed-theme-switch"), "{html}");
    assert!(html.contains("kxed-subnav"), "{html}");
    assert!(html.contains("Profile body"), "{html}");
    assert!(!html.contains("kxed-panel-sidebar"), "{html}");
    assert!(!html.contains("kxed-panel-toggle"), "{html}");
    assert!(!html.contains("kxedSidebar"), "{html}");
    assert!(!html.contains("data-kxed-sidebar"), "{html}");
}

#[test]
fn app_layout_renders_app_launcher_divider_and_rejects_unsafe_href() {
    let html = AppLayout::make()
        .brand(Brand::make("Growth 平台"))
        .app_launcher("/apps", "应用启动器")
        .back_link("返回后台", "/admin")
        .render_to_string();

    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    let launcher_pos = topbar
        .find("class=\"kxed-launcher-trigger\"")
        .expect("launcher trigger");
    let back_pos = topbar.find("kxed-app-back").expect("back link");
    let divider_pos = topbar
        .find("<span class=\"kxed-topbar-divider\" aria-hidden=\"true\"></span>")
        .expect("topbar divider");
    let brand_pos = topbar.find("class=\"kxed-brand").expect("brand");
    assert!(
        launcher_pos < back_pos && back_pos < divider_pos && divider_pos < brand_pos,
        "unexpected topbar order: {topbar}"
    );
    let trigger = region(topbar, "class=\"kxed-launcher-trigger\"", "</a>");
    assert!(trigger.contains("href=\"/apps\""), "{trigger}");
    assert!(trigger.contains("aria-label=\"应用启动器\""), "{trigger}");
    assert!(!trigger.contains(" title="), "{trigger}");
    assert!(
        trigger.contains("data-livecell-external=\"true\""),
        "{trigger}"
    );
    assert!(
        trigger.contains(crate::sdui::icons::grid().as_str()),
        "{trigger}"
    );

    let unsafe_html = AppLayout::make()
        .brand(Brand::make("Growth 平台"))
        .app_launcher("javascript:alert(1)", "恶意入口")
        .render_to_string();
    assert!(
        !unsafe_html.contains("kxed-launcher-trigger"),
        "{unsafe_html}"
    );
    assert!(!unsafe_html.contains("javascript:"), "{unsafe_html}");
    assert!(
        !unsafe_html.contains("kxed-topbar-divider"),
        "{unsafe_html}"
    );
}

#[test]
fn side_layout_places_app_switcher_in_sidebar_and_launcher_in_topbar_and_drawer_footer() {
    let html = PanelLayout::make()
        .brand(Brand::make("归因平台"))
        .app_launcher("/apps", "打开应用启动器")
        .app_switcher(SchemaNode::raw_html(
            "<div class=\"test-app-switcher\">AppSwitcherSlot</div>",
        ))
        .navigation(admin_navigation().resolve_public("/orders"))
        .breadcrumb_from_navigation()
        .render_to_string();

    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    let toggle_pos = topbar.find("kxed-panel-toggle").expect("toggle");
    let launcher_pos = topbar
        .find("class=\"kxed-launcher-trigger\"")
        .expect("launcher");
    let divider_pos = topbar
        .find("<span class=\"kxed-topbar-divider\" aria-hidden=\"true\"></span>")
        .expect("divider");
    let crumb_pos = topbar.find("kxed-breadcrumbs").expect("breadcrumbs");
    assert!(
        toggle_pos < launcher_pos && launcher_pos < divider_pos && divider_pos < crumb_pos,
        "unexpected side topbar order: {topbar}"
    );
    assert!(
        !topbar.contains("test-app-switcher"),
        "side mode should not place app_switcher in topbar: {topbar}"
    );

    let aside = region(&html, "<aside", "</aside>");
    let sidebar_header = region(
        aside,
        "kxed-panel-sidebar-header",
        "kxed-panel-sidebar-body",
    );
    assert!(
        sidebar_header.contains("test-app-switcher"),
        "side mode should render app_switcher in sidebar_header: {sidebar_header}"
    );
    let footer_start = aside
        .find("kxed-panel-sidebar-footer")
        .expect("sidebar footer");
    let footer = &aside[footer_start..];
    assert!(
        footer.contains("class=\"kxed-sidebar-launcher-link\""),
        "{footer}"
    );
    assert!(footer.contains("href=\"/apps\""), "{footer}");
    assert!(
        footer.contains("data-livecell-external=\"true\""),
        "{footer}"
    );
    assert!(footer.contains("打开应用启动器"), "{footer}");
    assert!(
        footer.contains(crate::sdui::icons::arrow_right().as_str()),
        "{footer}"
    );
    assert!(
        footer.contains(crate::sdui::icons::grid().as_str()),
        "{footer}"
    );
}

#[test]
fn top_layout_renders_launcher_and_app_switcher_in_topbar_without_duplicate_brand() {
    let html = PanelLayout::make()
        .brand(Brand::make("游戏网关"))
        .app_launcher("/apps", "应用启动器")
        .app_switcher(SchemaNode::raw_html(
            "<div class=\"test-app-switcher\">游戏网关切换器</div>",
        ))
        .navigation(admin_navigation().resolve_public("/admin/users"))
        .navigation_mode(NavigationMode::Top)
        .render_to_string();

    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    let toggle_pos = topbar.find("kxed-panel-toggle").expect("toggle");
    let launcher_pos = topbar
        .find("class=\"kxed-launcher-trigger\"")
        .expect("launcher");
    let switcher_pos = topbar.find("test-app-switcher").expect("switcher");
    let divider_pos = topbar
        .find("<span class=\"kxed-topbar-divider\" aria-hidden=\"true\"></span>")
        .expect("divider");
    let nav_pos = topbar.find("kxed-topnav").expect("topnav");
    assert!(
        toggle_pos < launcher_pos
            && launcher_pos < switcher_pos
            && switcher_pos < divider_pos
            && divider_pos < nav_pos,
        "unexpected top topbar order: {topbar}"
    );
    assert!(
        !topbar.contains("class=\"kxed-brand"),
        "top mode with app_switcher must not render duplicate bare brand: {topbar}"
    );

    let aside = region(&html, "<aside", "</aside>");
    assert!(
        aside.contains("class=\"kxed-sidebar-launcher-link\""),
        "top drawer should render launcher link in footer: {aside}"
    );
}

#[test]
fn mix_layout_renders_launcher_and_app_switcher_in_topbar_and_keeps_sidebar_clean() {
    let html = PanelLayout::make()
        .brand(Brand::make("Growth 中台"))
        .app_launcher("/apps", "应用启动器")
        .app_switcher(SchemaNode::raw_html(
            "<div class=\"test-app-switcher\">Growth 切换器</div>",
        ))
        .navigation(admin_navigation().resolve_public("/admin/users"))
        .navigation_mode(NavigationMode::Mix)
        .render_to_string();

    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    let toggle_pos = topbar.find("kxed-panel-toggle").expect("toggle");
    let launcher_pos = topbar
        .find("class=\"kxed-launcher-trigger\"")
        .expect("launcher");
    let switcher_pos = topbar.find("test-app-switcher").expect("switcher");
    let divider_pos = topbar
        .find("<span class=\"kxed-topbar-divider\" aria-hidden=\"true\"></span>")
        .expect("divider");
    let nav_pos = topbar.find("kxed-topnav").expect("topnav");
    assert!(
        toggle_pos < launcher_pos
            && launcher_pos < switcher_pos
            && switcher_pos < divider_pos
            && divider_pos < nav_pos,
        "unexpected mix topbar order: {topbar}"
    );
    assert!(
        !topbar.contains("class=\"kxed-brand"),
        "mix mode with app_switcher must not render duplicate bare brand: {topbar}"
    );

    let aside = region(&html, "<aside", "</aside>");
    assert!(
        !aside.contains("kxed-brand"),
        "mix sidebar must never render brand: {aside}"
    );
    assert!(
        !aside.contains("test-app-switcher"),
        "mix sidebar must never render app_switcher: {aside}"
    );
    assert!(aside.contains("data-kxed-section-title"), "{aside}");
    assert!(aside.contains("href=\"/admin/users\""), "{aside}");
    assert!(
        aside.contains("class=\"kxed-sidebar-launcher-link\""),
        "mix drawer should render launcher link in footer: {aside}"
    );
}

#[test]
fn top_layout_without_app_switcher_still_separates_launcher_and_brand() {
    let html = PanelLayout::make()
        .brand(Brand::make("游戏网关"))
        .app_launcher("/apps", "应用启动器")
        .navigation(admin_navigation().resolve_public("/orders"))
        .navigation_mode(NavigationMode::Top)
        .render_to_string();

    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    let launcher_pos = topbar
        .find("class=\"kxed-launcher-trigger\"")
        .expect("launcher");
    let divider_pos = topbar
        .find("<span class=\"kxed-topbar-divider\" aria-hidden=\"true\"></span>")
        .expect("divider");
    let brand_pos = topbar.find("class=\"kxed-brand").expect("brand");
    let nav_pos = topbar.find("kxed-topnav").expect("topnav");
    assert!(
        launcher_pos < divider_pos && divider_pos < brand_pos && brand_pos < nav_pos,
        "unexpected topbar order without switcher: {topbar}"
    );
}

/// 下游页尾是裸文本时也包进元素，与启动器链接并列；`web/src/shell/sidebar/__tests__/sidebar-footer-visible.browser.test.mjs` 用同一结构验证桌面宽度可见。
#[test]
fn bare_text_sidebar_footer_sits_in_its_own_element_beside_the_launcher_link() {
    for text in ["", "演示数据", "v2.5", "البيانات"] {
        let mut panel = PanelLayout::make()
            .brand(Brand::make("Acme"))
            .app_launcher("/apps", "Workspace")
            .navigation(admin_navigation().resolve_public("/orders"));
        if !text.is_empty() {
            panel = panel.sidebar_footer(SchemaNode::view(text));
        }
        let html = panel.render_to_string();
        let aside = region(&html, "<aside", "</aside>");
        let footer = &aside[aside.find("kxed-panel-sidebar-footer").expect("footer")..];
        let content = "kxed-panel-sidebar-footer-content";
        assert!(
            footer.contains("class=\"kxed-sidebar-launcher-link\""),
            "{footer}"
        );
        assert_eq!(
            footer.matches(content).count(),
            usize::from(!text.is_empty()),
            "{footer}"
        );
        if !text.is_empty() {
            assert!(
                footer.contains(&format!("<div class=\"{content}\">{text}</div>")),
                "{footer}"
            );
        }
    }
}
