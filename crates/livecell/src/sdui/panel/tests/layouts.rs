//! 三种导航摆放、固定顶栏与多标签页栏的渲染合同：根节点属性、导航落在哪一块、Mix 侧栏只含当前一级，标签栏只交出当前页的路径与标题。

use super::admin_navigation;
use crate::sdui::panel::{
    Brand, ContentWidth, Navigation, NavigationGroup, NavigationItem, NavigationMode, PanelLayout,
    RouteSkeleton,
};

/// 从含 `needle` 的开始标签起，到其后第一个 `close` 为止的片段。
fn region<'a>(html: &'a str, needle: &str, close: &str) -> &'a str {
    let found = html
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} missing in {html}"));
    let start = html[..found].rfind('<').expect("tag start");
    let end = start
        + html[start..]
            .find(close)
            .unwrap_or_else(|| panic!("{close} after {needle}"));
    &html[start..end]
}

fn layout(mode: NavigationMode, path: &str) -> String {
    PanelLayout::make()
        .brand(Brand::make("Acme"))
        .navigation(admin_navigation().resolve_public(path))
        .navigation_mode(mode)
        .render()
        .into_string()
}

#[test]
fn side_is_the_default_and_keeps_navigation_and_breadcrumb_where_they_were() {
    let html = PanelLayout::make()
        .navigation(admin_navigation().resolve_public("/orders"))
        .breadcrumb_from_navigation()
        .render()
        .into_string();
    assert!(html.contains("data-kxed-layout=\"side\""), "{html}");
    assert!(html.contains("data-kxed-header=\"fixed\""), "{html}");
    assert!(region(&html, "<aside", "</aside>").contains("href=\"/orders\""));
    assert!(!html.contains("kxed-topnav"), "{html}");
    assert!(region(&html, "class=\"kxed-panel-topbar\"", "</header>").contains("kxed-breadcrumbs"));
}

#[test]
fn top_puts_every_entry_in_the_topbar_and_keeps_the_full_tree_for_the_narrow_drawer() {
    let html = layout(NavigationMode::Top, "/admin/users/roles");
    assert!(html.contains("data-kxed-layout=\"top\""), "{html}");
    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    assert!(topbar.contains("data-kxed-topnav=\"top\""), "{topbar}");
    assert!(topbar.contains("class=\"kxed-brand"), "{topbar}");
    // 有子项的一级入口是下拉：Shop 与 Admin 分组，Users 下的 Roles 也在面板里。
    assert!(topbar.contains("x-data=\"kxedDisclosure()\""), "{topbar}");
    for url in [
        "/orders",
        "/customers",
        "/admin/users",
        "/admin/users/roles",
        "/admin/docs",
    ] {
        assert!(
            topbar.contains(&format!("href=\"{url}\"")),
            "{url}: {topbar}"
        );
    }
    assert!(topbar.contains("aria-current=\"page\""), "{topbar}");
    // 抽屉在窄屏才出现，默认关着，里面是整棵树。
    assert!(html.contains("data-kxed-sidebar=\"collapsed\""), "{html}");
    assert!(html.contains("x-data=\"kxedSidebar()\""), "{html}");
    assert!(region(&html, "<aside", "</aside>").contains("href=\"/orders\""));
    // 顶栏留给导航，面包屑改在内容区顶部。
    assert!(!topbar.contains("kxed-breadcrumbs"));
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn top_ignores_a_fixed_or_removed_sidebar_because_the_drawer_is_its_only_narrow_navigation() {
    let html = PanelLayout::make()
        .navigation(admin_navigation().resolve_public("/orders"))
        .navigation_mode(NavigationMode::Top)
        .fixed_sidebar()
        .without_sidebar()
        .render()
        .into_string();
    assert!(html.contains("<aside"), "{html}");
    assert!(html.contains("class=\"kxed-panel-toggle\""), "{html}");
}

#[test]
fn mix_sidebar_carries_every_section_and_hides_all_but_the_current_one() {
    let html = layout(NavigationMode::Mix, "/admin/users");
    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    // 顶栏入口与侧栏分段共用序号：浏览器点顶栏时据此先换侧栏，不等往返。
    let shop = region(topbar, "href=\"/customers\"", "</a>");
    let admin = region(topbar, "href=\"/admin/users\"", "</a>");
    assert!(shop.contains("data-kxed-section=\"0\""), "{shop}");
    assert!(admin.contains("data-kxed-section=\"1\""), "{admin}");
    let aside = region(&html, "<aside", "</aside>");
    let hidden_shop = region(aside, "data-kxed-section=\"0\"", "<nav");
    assert!(hidden_shop.contains("hidden"), "{hidden_shop}");
    let current = region(aside, "data-kxed-section=\"1\"", "<nav");
    assert!(!current.contains("hidden"), "{current}");
    assert!(aside.contains("data-kxed-section-title"), "{aside}");
}

#[test]
fn mix_section_link_declares_the_skeleton_of_its_landing_page() {
    let navigation = Navigation::new()
        .item(NavigationItem::make("Home", "/").skeleton(RouteSkeleton::Dashboard))
        .group(
            NavigationGroup::make("Shop")
                .item(NavigationItem::make("Orders", "/orders").skeleton(RouteSkeleton::ListMedia)),
        );
    let html = PanelLayout::make()
        .navigation(navigation.resolve_public("/"))
        .navigation_mode(NavigationMode::Mix)
        .render()
        .into_string();
    let shop = region(&html, "href=\"/orders\"", "</a>");
    assert!(shop.contains("data-kxed-skeleton=\"list-media\""), "{shop}");
}

#[test]
fn mix_shows_groups_in_the_topbar_and_only_the_current_group_in_the_sidebar() {
    let html = layout(NavigationMode::Mix, "/admin/users");
    assert!(html.contains("data-kxed-layout=\"mix\""), "{html}");
    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    assert!(topbar.contains("data-kxed-topnav=\"mix\""), "{topbar}");
    // 一级入口是链接，唯一的下拉是放不下时收纳入口的「更多」。
    assert_eq!(topbar.matches("kxedDisclosure").count(), 1, "{topbar}");
    // 一级入口链到分组里第一个可见页面，当前分组高亮。
    let shop = region(topbar, "href=\"/customers\"", "</a>");
    assert!(
        shop.contains(">Shop<") && !shop.contains("data-kxed-active"),
        "{shop}"
    );
    let admin = region(topbar, "href=\"/admin/users\"", "</a>");
    assert!(
        admin.contains(">Admin<") && admin.contains("data-kxed-active=\"true\""),
        "{admin}"
    );
    let aside = region(&html, "<aside", "</aside>");
    assert!(
        aside.contains("href=\"/admin/users\"") && aside.contains("href=\"/admin/docs\""),
        "{aside}"
    );
    // 分组名在顶栏上，侧栏不出分组头，也不重复品牌位；分组名成了侧栏导航区的可访问名。
    assert!(!aside.contains("kxed-nav-group-header"), "{aside}");
    assert!(!aside.contains("kxed-brand"), "{aside}");
    assert!(aside.contains("aria-label=\"Admin\""), "{aside}");
}

#[test]
fn top_keeps_a_hidden_copy_of_every_entry_in_the_more_dropdown_for_the_browser_to_reveal() {
    let html = layout(NavigationMode::Top, "/admin/users/roles");
    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    assert!(topbar.contains("x-data=\"kxedTopnav()\""), "{topbar}");
    let more = region(topbar, "kxed-topnav-more", "</nav>");
    assert!(more.contains("hidden"), "{more}");
    assert!(more.contains(">More<") || more.contains("更多"), "{more}");
    // 分组与带子项的入口以小标题加缩进子项收纳，没有子项的入口是链接。
    for index in 0..2 {
        let row = region(more, &format!("data-kxed-overflow=\"{index}\""), "</li><li");
        assert!(row.contains("hidden"), "{row}");
        assert!(row.contains("kxed-topnav-heading"), "{row}");
    }
    assert!(more.contains("href=\"/admin/users/roles\""), "{more}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn mix_more_dropdown_keeps_the_section_index_so_a_click_still_swaps_the_sidebar_first() {
    let html = layout(NavigationMode::Mix, "/admin/users");
    let topbar = region(&html, "class=\"kxed-panel-topbar\"", "</header>");
    let more = region(topbar, "kxed-topnav-more", "</nav>");
    let row = region(more, "data-kxed-overflow=\"1\"", "</li>");
    assert!(row.contains("data-kxed-section=\"1\""), "{row}");
    assert!(row.contains("href=\"/admin/users\""), "{row}");
}

#[test]
fn mix_drops_the_sidebar_when_the_current_entry_has_nothing_below_it() {
    let navigation = Navigation::new()
        .item(NavigationItem::make("Home", "/"))
        .group(NavigationGroup::make("Shop").item(NavigationItem::make("Orders", "/orders")));
    let html = PanelLayout::make()
        .navigation(navigation.resolve_public("/"))
        .navigation_mode(NavigationMode::Mix)
        .render()
        .into_string();
    assert!(!html.contains("<aside"), "{html}");
    assert!(!html.contains("data-kxed-sidebar"), "{html}");
    assert!(!html.contains("kxedSidebar"), "{html}");
    let home = region(&html, "href=\"/\"", "</a>");
    assert!(home.contains("aria-current=\"page\""), "{home}");
}

#[test]
fn the_sidebar_preference_key_follows_the_panel_scope() {
    let render = |layout: PanelLayout| {
        layout
            .navigation(admin_navigation().resolve_public("/admin/users/roles"))
            .render()
            .into_string()
    };
    let shared = render(PanelLayout::make());
    assert!(
        shared.contains("data-kxed-sidebar-key=\"kxed-sidebar\""),
        "{shared}"
    );
    let compact = render(PanelLayout::make().sidebar_scope("compact"));
    assert!(
        compact.contains("data-kxed-sidebar-key=\"kxed-sidebar:compact\""),
        "{compact}"
    );
    let fixed = render(PanelLayout::make().fixed_sidebar().sidebar_scope("compact"));
    assert!(!fixed.contains("data-kxed-sidebar-key"), "{fixed}");
}

#[test]
fn fixed_header_can_be_switched_off() {
    let html = PanelLayout::make()
        .without_fixed_header()
        .render()
        .into_string();
    assert!(html.contains("data-kxed-header=\"static\""), "{html}");
}

#[test]
fn the_tabs_bar_hands_the_browser_only_the_current_page_and_its_storage_key() {
    let html = PanelLayout::make()
        .navigation(admin_navigation().resolve_public("/admin/users/roles"))
        .tabs_bar()
        .render()
        .into_string();
    let bar = region(&html, "class=\"kxed-panel-tabs\"", "</nav>");
    assert!(bar.contains("x-data=\"kxedTabsBar()\""), "{bar}");
    assert!(bar.contains("data-kxed-tabs-key=\"kxed-tabs\""), "{bar}");
    assert!(
        bar.contains("data-kxed-tab-path=\"/admin/users/roles\""),
        "{bar}"
    );
    assert!(bar.contains("data-kxed-tab-title=\"Roles\""), "{bar}");
    assert!(bar.contains("data-kxed-tab-home=\"/customers\""), "{bar}");
    assert!(
        bar.contains("data-kxed-tab-home-title=\"Customers\""),
        "{bar}"
    );
    crate::sdui::csp_subset::assert_csp_subset(&html);

    let scoped = PanelLayout::make()
        .tabs_bar_scope("admin")
        .tab_title("Settings")
        .heading("Ignored")
        .render()
        .into_string();
    assert!(
        scoped.contains("data-kxed-tabs-key=\"kxed-tabs:admin\""),
        "{scoped}"
    );
    assert!(
        scoped.contains("data-kxed-tab-title=\"Settings\""),
        "{scoped}"
    );
    assert!(!scoped.contains("data-kxed-tab-home"), "{scoped}");

    let plain = PanelLayout::make().render().into_string();
    assert!(!plain.contains("kxed-panel-tabs"), "{plain}");
}

#[test]
fn content_width_marks_inner_container_and_preserves_non_full_tiers() {
    let full = PanelLayout::make().full_width().render().into_string();
    let full_inner = region(&full, "class=\"kxed-panel-content-inner\"", ">");
    assert!(full.contains("data-kxed-content=\"full\""), "{full}");
    assert!(full.contains("--kxed-content-max:none"), "{full}");
    assert!(
        full_inner.contains("data-kxed-content-width=\"full\""),
        "{full_inner}"
    );

    for (width, expected_name, expected_max) in [
        (ContentWidth::Narrow, "narrow", "48rem"),
        (ContentWidth::Normal, "normal", "72rem"),
        (ContentWidth::Wide, "wide", "96rem"),
        (ContentWidth::custom("prose", "65ch"), "prose", "65ch"),
    ] {
        let html = PanelLayout::make().width(width).render().into_string();
        let inner = region(&html, "class=\"kxed-panel-content-inner\"", ">");
        assert!(
            html.contains(&format!("data-kxed-content=\"{expected_name}\"")),
            "{html}"
        );
        assert!(
            html.contains(&format!("--kxed-content-max:{expected_max}")),
            "{html}"
        );
        assert!(
            inner.contains(&format!("data-kxed-content-width=\"{expected_name}\"")),
            "{inner}"
        );
        assert!(
            !inner.contains("data-kxed-content-width=\"full\""),
            "{inner}"
        );
    }
}

#[test]
fn full_width_css_unlocks_form_pages_and_supports_explicit_narrow_override() {
    let css = crate::page::STYLE_CSS;
    assert!(
        css.contains(
            ".kxed-panel-content-inner[data-kxed-content-width=\"full\"] .kxed-resource-page:has(.kxed-resource-form)"
        ),
        "full width rule for form page missing"
    );
    assert!(
        css.contains("max-inline-size: none;") && css.contains("margin-inline: 0;"),
        "full width reset declarations missing"
    );
    assert!(
        css.contains("data-kxed-form-width=\"narrow\""),
        "explicit narrow override selector missing"
    );
    let pat_css = include_str!("../../../../assets/api-tokens.css");
    assert!(
        pat_css
            .contains(".kxed-panel-content-inner[data-kxed-content-width=\"full\"] .kxed-fly-pat"),
        "full width rule for api-tokens page missing"
    );
    assert!(
        pat_css.contains("data-kxed-form-width=\"narrow\""),
        "narrow override rule for api-tokens page missing"
    );
}

#[test]
fn page_layout_renders_generic_public_shell_without_sidebar_or_admin_chrome() {
    use crate::sdui::panel::PageLayout;
    use crate::sdui::Html;

    let html = PageLayout::make()
        .brand(Brand::make("Acme"))
        .header_end(Html::text("Docs"))
        .heading("Welcome")
        .wide()
        .child(Html::text("Landing body"))
        .footer(Html::text("© Acme"))
        .render()
        .into_string();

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
    use crate::sdui::panel::{AppLayout, SubNavigation};
    use crate::sdui::Html;

    let sub_nav = SubNavigation::make("/account/profile")
        .item(NavigationItem::make("Profile", "/account/profile"))
        .item(NavigationItem::make("Sessions", "/account/sessions"));

    let html = AppLayout::make()
        .brand(Brand::make("Acme Admin").url("/admin"))
        .back_link("Back to panel", "/admin")
        .topbar_end(Html::text("UserMenuSlot"))
        .sub_navigation(sub_nav)
        .heading("Account")
        .child(Html::text("Profile body"))
        .render()
        .into_string();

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
    use crate::sdui::panel::AppLayout;

    let html = AppLayout::make()
        .brand(Brand::make("Growth 平台"))
        .app_launcher("/apps", "应用启动器")
        .back_link("返回后台", "/admin")
        .render()
        .into_string();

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
    assert!(trigger.contains("title=\"应用启动器\""), "{trigger}");
    assert!(trigger.contains("data-livecell-external=\"true\""), "{trigger}");
    assert!(
        trigger.contains(&crate::sdui::icons::app_launcher().into_string()),
        "{trigger}"
    );

    let unsafe_html = AppLayout::make()
        .brand(Brand::make("Growth 平台"))
        .app_launcher("javascript:alert(1)", "恶意入口")
        .render()
        .into_string();
    assert!(!unsafe_html.contains("kxed-launcher-trigger"), "{unsafe_html}");
    assert!(!unsafe_html.contains("javascript:"), "{unsafe_html}");
    assert!(!unsafe_html.contains("kxed-topbar-divider"), "{unsafe_html}");
}

#[test]
fn side_layout_places_app_switcher_in_sidebar_and_launcher_in_topbar_and_drawer_footer() {
    use crate::sdui::Html;

    let html = PanelLayout::make()
        .brand(Brand::make("归因平台"))
        .app_launcher("/apps", "打开应用启动器")
        .app_switcher(Html::dangerously_from_raw(
            "<div class=\"test-app-switcher\">AppSwitcherSlot</div>",
        ))
        .navigation(admin_navigation().resolve_public("/orders"))
        .breadcrumb_from_navigation()
        .render()
        .into_string();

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
    let sidebar_header = region(aside, "kxed-panel-sidebar-header", "kxed-panel-sidebar-body");
    assert!(
        sidebar_header.contains("test-app-switcher"),
        "side mode should render app_switcher in sidebar_header: {sidebar_header}"
    );
    let footer_start = aside
        .find("kxed-panel-sidebar-footer")
        .expect("sidebar footer");
    let footer = &aside[footer_start..];
    assert!(footer.contains("class=\"kxed-sidebar-launcher-link\""), "{footer}");
    assert!(footer.contains("href=\"/apps\""), "{footer}");
    assert!(footer.contains("data-livecell-external=\"true\""), "{footer}");
    assert!(footer.contains("打开应用启动器"), "{footer}");
    assert!(footer.contains("→"), "{footer}");
    assert!(
        footer.contains(&crate::sdui::icons::app_launcher().into_string()),
        "{footer}"
    );
}

#[test]
fn top_layout_renders_launcher_and_app_switcher_in_topbar_without_duplicate_brand() {
    use crate::sdui::Html;

    let html = PanelLayout::make()
        .brand(Brand::make("游戏网关"))
        .app_launcher("/apps", "应用启动器")
        .app_switcher(Html::dangerously_from_raw(
            "<div class=\"test-app-switcher\">游戏网关切换器</div>",
        ))
        .navigation(admin_navigation().resolve_public("/admin/users"))
        .navigation_mode(NavigationMode::Top)
        .render()
        .into_string();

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
    use crate::sdui::Html;

    let html = PanelLayout::make()
        .brand(Brand::make("Growth 中台"))
        .app_launcher("/apps", "应用启动器")
        .app_switcher(Html::dangerously_from_raw(
            "<div class=\"test-app-switcher\">Growth 切换器</div>",
        ))
        .navigation(admin_navigation().resolve_public("/admin/users"))
        .navigation_mode(NavigationMode::Mix)
        .render()
        .into_string();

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
        .render()
        .into_string();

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
