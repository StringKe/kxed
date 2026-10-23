use super::navigation::{navigation_badge_target, NavigationAccess, NavigationBadge};
use super::{
    Brand, Breadcrumb, ContentWidth, Navigation, NavigationGroup, NavigationItem, PanelLayout,
    SubNavigation, ThemeSwitch,
};
use crate::schema::Color;
use crate::Viewer;
use std::sync::atomic::{AtomicUsize, Ordering};

mod breadcrumb;
mod navigation;

/// 拒绝一段路径前缀的裁剪器。真实宿主接自己的 authz，这里只要证明 `resolve` 尊重结果。
struct DenyPrefix(&'static str);

impl NavigationAccess for DenyPrefix {
    async fn allows(&self, url: &str, _viewer: &Viewer) -> Result<bool, String> {
        Ok(!url.starts_with(self.0))
    }
}

fn admin_navigation() -> Navigation {
    Navigation::new()
        .group(NavigationGroup::make("Shop").sort(-1).items([
            NavigationItem::make("Orders", "/orders").sort(1),
            NavigationItem::make("Customers", "/customers").sort(0),
        ]))
        .group(NavigationGroup::make("Admin").items([
            NavigationItem::make("Users", "/admin/users").key("users"),
            NavigationItem::make("Roles", "/admin/users/roles").parent("users"),
            NavigationItem::make("Docs", "/admin/docs").public(),
        ]))
}

#[test]
fn panel_renders_three_regions_and_pins_the_content_width() {
    let html = PanelLayout::make()
        .brand(Brand::make("Acme"))
        .heading("Orders")
        .subheading("A & B")
        .width(ContentWidth::Wide)
        .render()
        .into_string();

    assert!(html.contains("class=\"kxed-panel\""));
    assert!(html.contains("<aside id=\"kxed-panel-sidebar\""));
    assert!(html.contains("class=\"kxed-panel-topbar\""));
    assert!(html.contains("class=\"kxed-panel-content\""));
    assert!(html.contains("data-kxed-content=\"wide\""));
    assert!(html.contains("--kxed-content-max:96rem"));
    assert!(html.contains("<h1 class=\"kxed-panel-heading\">Orders</h1>"));
    assert!(html.contains("A &amp; B"));
}

#[test]
fn sidebar_state_lives_in_the_browser_and_can_be_switched_off() {
    let collapsible = PanelLayout::make()
        .collapsed_sidebar()
        .render()
        .into_string();
    assert!(collapsible.contains("data-kxed-sidebar=\"collapsed\""));
    assert!(collapsible.contains("x-bind:data-kxed-sidebar"));
    assert!(collapsible.contains("class=\"kxed-panel-toggle\""));
    assert!(collapsible.contains("aria-controls=\"kxed-panel-sidebar\""));
    // 折叠是一次性 UI 偏好，不回传服务端，因此不应出现任何 wire 目标。
    assert!(!collapsible.contains("data-livecell-click"));

    let fixed = PanelLayout::make().fixed_sidebar().render().into_string();
    assert!(!fixed.contains("kxed-panel-toggle"));
    assert!(!fixed.contains("x-bind:data-kxed-sidebar"));

    let bare = PanelLayout::make().without_sidebar().render().into_string();
    assert!(!bare.contains("kxed-panel-sidebar"));
}

/// 窄屏打开的侧栏是一个模态区域：Escape 与遮罩点击关闭、Tab 困在侧栏里、背后内容 inert，
/// 关闭键与 `close()` 把焦点还给触发按钮。
#[test]
fn a_collapsible_sidebar_behaves_as_a_keyboard_reachable_overlay() {
    let html = PanelLayout::make()
        .collapsed_sidebar()
        .render()
        .into_string();
    let tag = |class: &str| -> String {
        let start = html.find(class).expect(class);
        let open = html[..start].rfind('<').expect("tag start");
        let end = start + html[start..].find('>').expect("tag end");
        html[open..end].to_string()
    };
    assert!(html.contains("x-on:keydown.escape=\"close()\""));
    assert!(html.contains("x-on:keydown.tab=\"trap($event)\""));
    let backdrop = tag("kxed-panel-backdrop");
    assert!(backdrop.contains("x-on:click=\"close()\""), "{backdrop}");
    assert!(backdrop.contains("aria-hidden=\"true\""), "{backdrop}");
    assert!(
        backdrop.contains("x-show=\"narrow &amp;&amp; sidebar\""),
        "{backdrop}"
    );
    assert!(
        backdrop.contains("x-transition:enter=\"kxed-motion-fade-enter\""),
        "{backdrop}"
    );
    assert!(
        backdrop.contains("x-transition:leave=\"kxed-motion-fade-leave\""),
        "{backdrop}"
    );
    assert!(tag("kxed-panel-main").contains("x-bind:inert=\"narrow &amp;&amp; sidebar\""));
    assert!(tag("kxed-panel-sidebar-close").contains("x-on:click=\"close()\""));
    assert!(tag("kxed-panel-toggle").contains("x-ref=\"toggle\""));
    assert!(html.contains("x-ref=\"sidebar\""));
    assert!(html.contains("x-data=\"kxedSidebar()\""));
    crate::csp_subset::assert_csp_subset(&html);
    assert!(html.contains("data-kxed-sidebar=\"collapsed\""));
    assert!(tag("kxed-panel-sidebar\"").contains("x-on:click=\"closeOnLink($event)\""));

    let fixed = PanelLayout::make().fixed_sidebar().render().into_string();
    assert!(!fixed.contains("x-on:keydown.tab"));
    assert!(!fixed.contains("x-bind:inert"));
    assert!(!fixed.contains("kxed-panel-backdrop"));
}

#[tokio::test]
async fn resolution_drops_denied_branches_and_keeps_public_targets() {
    let tree = admin_navigation()
        .resolve(
            &DenyPrefix("/admin"),
            &Viewer::authenticated("alice"),
            "/orders",
        )
        .await
        .expect("navigation resolves");
    let html = PanelLayout::make()
        .navigation(tree.clone())
        .render()
        .into_string();

    assert!(html.contains("/orders"));
    // 父条目被拒时整棵子树消失，子路由不该单独留在菜单上。
    assert!(!html.contains("/admin/users"));
    assert!(html.contains("/admin/docs"));
    assert_eq!(tree.groups().len(), 2);
}

#[tokio::test]
async fn empty_groups_disappear_after_pruning() {
    let navigation = Navigation::new()
        .group(NavigationGroup::make("Admin").item(NavigationItem::make("Users", "/admin/users")));
    let tree = navigation
        .resolve(&DenyPrefix("/admin"), &Viewer::anonymous(), "/")
        .await
        .expect("navigation resolves");
    assert!(tree.is_empty());
    assert!(tree.groups().is_empty());
}

#[test]
fn parent_declarations_nest_and_sort_is_stable() {
    let tree = admin_navigation().resolve_public("/admin/users/roles");
    let shop = &tree.groups()[0];
    assert_eq!(shop.group_key(), "group-0");
    let labels: Vec<String> = shop
        .items()
        .iter()
        .map(|item| item.label_text(&crate::ClosureCtx::empty()))
        .collect();
    assert_eq!(labels, ["Customers", "Orders"]);

    let admin = &tree.groups()[1];
    assert_eq!(admin.items().len(), 2);
    let users = &admin.items()[0];
    assert_eq!(users.item_key(), "users");
    assert_eq!(users.children().len(), 1);
    assert_eq!(users.children()[0].url_path(), "/admin/users/roles");
}

#[test]
fn a_missing_parent_key_keeps_the_item_at_the_top_level() {
    let tree = Navigation::new()
        .item(NavigationItem::make("Roles", "/roles").parent("typo"))
        .resolve_public("/");
    assert_eq!(tree.groups()[0].items().len(), 1);
    assert_eq!(tree.groups()[0].items()[0].url_path(), "/roles");
}

#[test]
fn the_active_branch_is_marked_and_its_ancestors_expand() {
    let tree = admin_navigation().resolve_public("/admin/users/roles?tab=1");
    assert_eq!(tree.current_path(), "/admin/users/roles");
    let trail: Vec<&str> = tree
        .active_trail()
        .iter()
        .map(|item| item.url_path())
        .collect();
    assert_eq!(trail, ["/admin/users", "/admin/users/roles"]);

    let html = super::navigation::render_navigation(&tree, &crate::ClosureCtx::empty(), "Main");
    let html = html.into_string();
    assert!(html.contains("aria-label=\"Main\""));
    // 父子条目都按前缀命中，当前页只落在最深的一个上，父条目改标所在分支。
    assert_eq!(html.matches("aria-current=\"page\"").count(), 1);
    assert_eq!(html.matches("data-kxed-active=\"true\"").count(), 1);
    assert!(
        html.contains("data-kxed-trail=\"true\" data-livecell-navigate=\"\" href=\"/admin/users\"")
    );
}

#[test]
fn collapsed_groups_still_open_when_they_hold_the_active_page() {
    let navigation = Navigation::new().group(
        NavigationGroup::make("Admin")
            .collapsed()
            .item(NavigationItem::make("Users", "/admin/users")),
    );
    let closed = navigation.resolve_public("/orders");
    assert!(!closed.groups()[0].is_expanded());
    let opened = navigation.resolve_public("/admin/users");
    assert!(opened.groups()[0].is_expanded());
}

#[test]
fn deferred_badges_leave_a_morph_target_for_the_push_side() {
    let tree = Navigation::new()
        .item(
            NavigationItem::make("Orders", "/orders")
                .key("orders")
                .badge(NavigationBadge::deferred().color(Color::Danger)),
        )
        .resolve_public("/");
    let html = super::navigation::render_navigation(&tree, &crate::ClosureCtx::empty(), "Main")
        .into_string();

    assert_eq!(navigation_badge_target("orders"), "nav-badge-orders");
    assert!(html.contains("id=\"lc-nav-badge-orders\""));
    assert!(html.contains("aria-hidden=\"true\""));
}

#[test]
fn sub_navigation_marks_the_current_page_only() {
    let html = SubNavigation::make("/settings/profile")
        .label("Settings")
        .items([
            NavigationItem::make("Profile", "/settings/profile"),
            NavigationItem::make("Security", "/settings/security"),
        ])
        .render()
        .into_string();
    assert_eq!(html.matches("data-kxed-active=\"true\"").count(), 1);
    assert!(html.contains("aria-label=\"Settings\""));
}

#[test]
fn theme_switch_only_touches_browser_state() {
    let html = ThemeSwitch::make().render().into_string();
    let light = html.find(">Light<").expect("light option");
    let dark = html.find(">Dark<").expect("dark option");
    let auto = html.find(">Auto<").expect("auto option");
    assert!(light < dark && dark < auto);
    assert!(!html.contains("data-livecell-click"));
    assert!(!html.contains("data-livecell-model"));
    crate::csp_subset::assert_csp_subset(&html);
}

#[test]
fn theme_switch_reuses_the_segmented_control_at_the_topbar_size() {
    let html = ThemeSwitch::make().render().into_string();
    assert!(
        html.starts_with("<div class=\"kxed-theme-switch kxed-segmented\" role=\"radiogroup\""),
        "{html}"
    );
    assert!(!html.contains("data-kxed-size"), "取 md 档：{html}");
    assert_eq!(html.matches("class=\"kxed-segmented-item\"").count(), 3);
    assert_eq!(html.matches("class=\"kxed-theme-switch-text\"").count(), 3);
    assert_eq!(html.matches("aria-hidden=\"true\"><svg").count(), 3);
    assert_eq!(html.matches("type=\"radio\"").count(), 3);
    assert_eq!(html.matches(" checked").count(), 1);
    assert!(
        html.contains("<label class=\"kxed-theme-switch-option\" data-kxed-theme-option=\"dark\">")
    );
    assert!(html.contains("x-on:change=\"mode = $theme.set(&#39;dark&#39;)\""));
    assert!(html.contains("x-bind:checked=\"mode === &#39;system&#39;\""));
    assert!(!html.contains("aria-pressed"));
}

#[test]
fn brand_refuses_to_emit_an_unsafe_href() {
    let html = Brand::make("Acme")
        .url("javascript:alert(1)")
        .render()
        .into_string();
    assert!(!html.contains("javascript:"));
    assert!(!html.contains("<a "));
    assert!(html.contains("class=\"kxed-brand\""));
}

#[test]
fn container_items_render_without_a_dead_link() {
    let tree = Navigation::new()
        .item(
            NavigationItem::make("Reports", "")
                .key("reports")
                .child(NavigationItem::make("Sales", "/reports/sales")),
        )
        .resolve_public("/reports/sales");
    let html = super::navigation::render_navigation(&tree, &crate::ClosureCtx::empty(), "Main")
        .into_string();
    assert!(html.contains("class=\"kxed-nav-item\" data-kxed-trail=\"true\">"));
    assert!(html.contains("class=\"kxed-nav-children\""));
}

/// 数一数裁剪器被问了几次。render 是同步的，导航树必须是 mount 期算好的状态。
struct CountingAccess(AtomicUsize);

impl NavigationAccess for CountingAccess {
    async fn allows(&self, _url: &str, _viewer: &Viewer) -> Result<bool, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

/// 渲染读的是已经解析好的树：面板渲染多少次，裁剪器的调用次数都停在 resolve 那一刻。
/// 一旦有人把 authz 挪进 render，这个计数就会跟着渲染次数往上走。
#[tokio::test]
async fn render_reads_the_resolved_tree_and_never_asks_authz_again() {
    let access = CountingAccess(AtomicUsize::new(0));
    let tree = admin_navigation()
        .resolve(&access, &Viewer::authenticated("alice"), "/orders")
        .await
        .expect("navigation resolves");
    let resolved = access.0.load(Ordering::SeqCst);
    assert!(resolved > 0, "resolve 必须问过裁剪器");

    for _ in 0..3 {
        let html = PanelLayout::make()
            .navigation(tree.clone())
            .breadcrumb(Breadcrumb::from_navigation(&tree))
            .render()
            .into_string();
        assert!(html.contains("/orders"));
        assert!(html.contains("class=\"kxed-navigation\""));
    }
    assert_eq!(access.0.load(Ordering::SeqCst), resolved);
}
