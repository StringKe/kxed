//! 导航解析的顺序、批量与错误合同：`parent` 嵌套不依赖声明顺序，整棵树一次批量裁决，裁决或异步可见性失败让解析以错误结束。

use super::{admin_navigation, DenyPrefix};
use crate::sdui::panel::navigation::NavigationAccess;
use crate::sdui::panel::{Navigation, NavigationGroup, NavigationItem};
use crate::sdui::{render_to_string, ClosureCtx, PreEscaped, Viewer};
use std::future::Ready;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn labels(items: &[crate::sdui::panel::navigation::ResolvedItem]) -> Vec<String> {
    items
        .iter()
        .map(|item| item.label_text(&ClosureCtx::empty()))
        .collect()
}

fn out_of_order() -> Navigation {
    Navigation::new().items([
        NavigationItem::make("Admin", "/admin").key("a"),
        NavigationItem::make("Grants", "/admin/roles/grants")
            .key("c")
            .parent("b"),
        NavigationItem::make("Roles", "/admin/roles")
            .key("b")
            .parent("a"),
    ])
}

#[test]
fn a_child_declared_before_its_parent_still_nests_under_it() {
    let tree = out_of_order().resolve_public("/");
    let top = tree.groups()[0].items();
    assert_eq!(labels(top), ["Admin"]);
    assert_eq!(labels(top[0].children()), ["Roles"]);
    assert_eq!(labels(top[0].children()[0].children()), ["Grants"]);
}

#[test]
fn a_collapsible_group_uses_grid_transition_and_inert_without_x_show() {
    let tree = Navigation::new()
        .group(
            NavigationGroup::make("Admin")
                .collapsible()
                .item(NavigationItem::make("Users", "/admin/users")),
        )
        .group(
            NavigationGroup::make("Settings")
                .collapsed()
                .item(NavigationItem::make("Keys", "/settings/keys")),
        )
        .group(NavigationGroup::make("Fixed").item(NavigationItem::make("Home", "/home")))
        .resolve_public("/");
    let html = render_to_string(|sink| {
        crate::sdui::panel::navigation::render_navigation(&tree, &ClosureCtx::empty(), "Main", sink);
    });
    assert!(!html.contains("x-show=\"expanded\""), "{html}");
    assert!(
        html.contains("x-bind:data-kxed-group-open=\"openState\""),
        "{html}"
    );
    assert!(
        !html.contains("expanded ?"),
        "avoid ternary expressions in nav group bindings: {html}"
    );
    let bodies: Vec<&str> = html
        .split('<')
        .filter(|tag| tag.starts_with("div ") && tag.contains("kxed-nav-group-body"))
        .collect();
    assert_eq!(
        bodies.len(),
        2,
        "only collapsible groups wrap a body: {html}"
    );
    assert!(
        bodies[0].contains("x-bind:inert=\"collapsed\""),
        "{}",
        bodies[0]
    );
    assert!(
        !bodies[0].contains(" inert "),
        "expanded starts interactive: {}",
        bodies[0]
    );
    assert!(
        bodies[1].contains("x-bind:inert=\"collapsed\""),
        "{}",
        bodies[1]
    );
    assert!(
        bodies[1].contains(" inert "),
        "collapsed starts inert: {}",
        bodies[1]
    );
    assert_eq!(html.matches("kxed-nav-group-inner").count(), 2, "{html}");
    assert!(html.contains("aria-expanded=\"true\""), "{html}");
    assert!(html.contains("aria-expanded=\"false\""), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn nested_groups_resolve_render_and_expand_when_descendant_is_active() {
    let tree = Navigation::new()
        .group(
            NavigationGroup::make("Platform")
                .key("platform")
                .collapsed()
                .item(NavigationItem::make("Overview", "/platform"))
                .group(
                    NavigationGroup::make("Security")
                        .key("security")
                        .collapsed()
                        .item(NavigationItem::make("Audit", "/platform/security/audit"))
                        .group(
                            NavigationGroup::make("Keys")
                                .collapsed()
                                .item(NavigationItem::make("API Keys", "/platform/security/keys")),
                        ),
                ),
        )
        .resolve_public("/platform/security/keys");

    assert_eq!(tree.groups().len(), 1);
    let platform = &tree.groups()[0];
    assert!(
        platform.is_expanded(),
        "outer group expands for active descendant"
    );
    assert_eq!(platform.groups().len(), 1);
    let security = &platform.groups()[0];
    assert!(
        security.is_expanded(),
        "middle group expands for active descendant"
    );
    assert_eq!(security.groups().len(), 1);
    let keys = &security.groups()[0];
    assert_eq!(keys.group_key(), "security-group-0");
    assert!(keys.is_expanded(), "inner group expands for active item");
    assert!(tree.has_path("/platform/security/keys"));
    assert_eq!(
        tree.active_trail()
            .into_iter()
            .map(|item| item.url_path())
            .collect::<Vec<_>>(),
        ["/platform/security/keys"]
    );

    let html = render_to_string(|sink| {
        crate::sdui::panel::navigation::render_navigation(&tree, &ClosureCtx::empty(), "Main", sink);
    });
    assert_eq!(
        html.matches("x-data=\"kxedNavGroup()\"").count(),
        3,
        "{html}"
    );
    assert_eq!(html.matches("kxed-nav-group-body").count(), 3, "{html}");
    assert_eq!(html.matches("kxed-nav-group-inner").count(), 3, "{html}");
    assert!(html.contains("data-kxed-group=\"platform\""), "{html}");
    assert!(html.contains("data-kxed-group=\"security\""), "{html}");
    assert!(
        html.contains("data-kxed-group=\"security-group-0\""),
        "{html}"
    );
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[tokio::test]
async fn nested_groups_share_one_access_batch_and_drop_empty_subgroups() {
    let access = Batch::default();
    let tree = Navigation::new()
        .group(
            NavigationGroup::make("Platform")
                .key("platform")
                .group(
                    NavigationGroup::make("Restricted")
                        .key("restricted")
                        .item(NavigationItem::make("Users", "/admin/users")),
                )
                .group(
                    NavigationGroup::make("Allowed")
                        .key("allowed")
                        .item(NavigationItem::make("Billing", "/billing")),
                ),
        )
        .resolve(&access, &Viewer::authenticated("alice"), "/")
        .await
        .expect("navigation resolves");
    assert_eq!(access.batches.load(Ordering::SeqCst), 1);
    let platform = &tree.groups()[0];
    assert_eq!(platform.groups().len(), 1);
    assert_eq!(platform.groups()[0].group_key(), "allowed");
}

#[test]
fn nav_group_css_supports_smooth_grid_transition_collapsed_rail_and_reduced_motion() {
    let nav_css = include_str!("../../../../assets/panel-navigation.css");
    let group_css = include_str!("../../../../assets/panel-navigation-groups.css");
    for needle in [
        ".kxed-nav-group-body {",
        "grid-template-rows: 1fr;",
        "grid-template-rows: 0fr;",
        "grid-template-rows var(--kxed-duration-mid) var(--kxed-ease-out), opacity var(--kxed-duration-mid) var(--kxed-ease-out)",
        ".kxed-nav-group-inner {",
        "overflow: hidden;",
        "min-height: 0;",
        ".kxed-nav-group .kxed-nav-group {",
        "opacity: 0;",
        "rotate: -45deg;",
        "@media (prefers-reduced-motion: reduce)",
        "transition: none;",
    ] {
        assert!(nav_css.contains(needle), "missing `{needle}` in panel-navigation.css");
    }
    assert!(
        group_css.contains(
            ".kxed-panel[data-kxed-sidebar='collapsed'] .kxed-nav-group[data-kxed-group-open='false'] > .kxed-nav-group-body"
        ),
        "collapsed rail must still reveal items of collapsed groups"
    );
    assert!(group_css.contains("grid-template-rows: 1fr;"));
    assert!(group_css.contains("opacity: 1;"));
}

#[test]
fn collapsed_entries_keep_an_icon_or_initial_and_a_tooltip_named_after_the_label() {
    let tree = Navigation::new()
        .group(
            NavigationGroup::make("Sales")
                .collapsible()
                .item(NavigationItem::make("orders", "/orders"))
                .item(NavigationItem::make("Users", "/users").icon(PreEscaped("U".to_owned()))),
        )
        .resolve_public("/");
    let html = render_to_string(|sink| {
        crate::sdui::panel::navigation::render_navigation(&tree, &ClosureCtx::empty(), "Main", sink);
    });
    assert!(
        html.contains("<span class=\"kxed-nav-initial\" aria-hidden=\"true\"")
            && html.contains("><!--kx:t-->O<!--/kx:t--></span>"),
        "{html}"
    );
    let header = html
        .split("kxed-nav-group-header")
        .nth(1)
        .and_then(|rest| rest.split("</button>").next())
        .expect("group header");
    assert!(
        !header.contains("kxed-nav-initial") && !header.contains("-icon"),
        "分组头只有文字，不与条目抢图标列：{header}"
    );
    assert!(
        html.contains("<span class=\"kxed-nav-item-icon\" aria-hidden=\"true\"")
            && html.contains("><!--kx:t-->U<!--/kx:t--></span>"),
        "{html}"
    );
    assert!(
        html.contains("aria-describedby=\"kxed-tooltip-nav-_orders\""),
        "{html}"
    );
    assert!(
        html.contains("aria-describedby=\"kxed-tooltip-nav-_users\""),
        "{html}"
    );
    assert_eq!(html.matches("kxed-nav-tooltip").count(), 3, "{html}");
    assert_eq!(html.matches("role=\"tooltip\"").count(), 3, "{html}");
    assert_eq!(html.matches("data-placement=\"end\"").count(), 3, "{html}");
    for label in ["orders", "Users", "Sales"] {
        let count = html
            .matches(&format!("<!--kx:t-->{label}<!--/kx:t--></span>"))
            .count()
            + html
                .matches(&format!("<!--kx:t-->{label}<!--/kx:t--><!--/kx:b:3--></span>"))
                .count();
        assert_eq!(count, 2, "label and tooltip: {html}");
    }
    assert!(html.contains("x-on:click=\"toggle()\""), "{html}");
    assert!(html.contains("x-data=\"kxedNavGroup()\""), "{html}");
    assert!(html.contains("data-kxed-group-open=\"true\""), "{html}");
    assert!(!html.contains(" title="), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn same_initial_entries_get_distinct_marks_and_badge_counts_join_the_collapsed_name() {
    let tree = Navigation::new()
        .items([
            NavigationItem::make("订单", "/orders").badge_text("12"),
            NavigationItem::make("订单统计", "/orders/stats"),
        ])
        .resolve_public("/");
    let html = render_to_string(|sink| {
        crate::sdui::panel::navigation::render_navigation(&tree, &ClosureCtx::empty(), "Main", sink);
    });
    for mark in ["订单", "订统"] {
        assert!(
            html.split("<span class=\"kxed-nav-initial\" aria-hidden=\"true\"")
                .skip(1)
                .any(|rest| rest.split_once('>').is_some_and(|(_, after)| {
                    after.starts_with(&format!("<!--kx:t-->{mark}<!--/kx:t--></span>"))
                })),
            "{html}"
        );
    }
    assert!(
        html.contains("<!--kx:b:3--><!--kx:t-->订单 (12)<!--/kx:t--><!--/kx:b:3--></span>"),
        "{html}"
    );
    assert!(
        html.contains("<!--kx:b:3--><!--kx:t-->订单统计<!--/kx:t--><!--/kx:b:3--></span>"),
        "{html}"
    );
}

#[tokio::test]
async fn a_denied_parent_takes_descendants_declared_before_it_along() {
    let tree = out_of_order()
        .resolve(&DenyPrefix("/admin"), &Viewer::authenticated("alice"), "/")
        .await
        .expect("navigation resolves");
    assert!(tree.is_empty());
}

#[test]
fn siblings_keep_their_declaration_order_whatever_the_parent_position() {
    let tree = Navigation::new()
        .items([
            NavigationItem::make("First", "/p/first").parent("p"),
            NavigationItem::make("Parent", "/p").key("p"),
            NavigationItem::make("Second", "/p/second").parent("p"),
        ])
        .resolve_public("/");
    let parent = &tree.groups()[0].items()[0];
    assert_eq!(labels(parent.children()), ["First", "Second"]);
}

#[test]
fn a_parent_cycle_leaves_its_members_at_the_top_level() {
    let tree = Navigation::new()
        .items([
            NavigationItem::make("Left", "/left").key("l").parent("r"),
            NavigationItem::make("Right", "/right").key("r").parent("l"),
        ])
        .resolve_public("/");
    assert_eq!(labels(tree.groups()[0].items()), ["Left", "Right"]);
}

/// 记录同时在途的裁决数。每次裁决让出一次调度，顺序 await 时在途数永远是 1。
#[derive(Default)]
struct Overlap {
    current: AtomicUsize,
    peak: AtomicUsize,
    calls: AtomicUsize,
}

impl NavigationAccess for Overlap {
    async fn allows(&self, _url: &str, _viewer: &Viewer) -> Result<bool, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        tokio::task::yield_now().await;
        self.current.fetch_sub(1, Ordering::SeqCst);
        Ok(true)
    }
}

#[tokio::test]
async fn independent_decisions_are_in_flight_together() {
    let access = Overlap::default();
    let tree = admin_navigation()
        .resolve(&access, &Viewer::authenticated("alice"), "/")
        .await
        .expect("navigation resolves");
    assert_eq!(tree.groups().len(), 2);
    // 整棵树同批裁决：Orders、Customers、Users 与 Roles 一起在途，Docs 是公开条目不问。
    assert_eq!(access.peak.load(Ordering::SeqCst), 4);
    assert_eq!(access.calls.load(Ordering::SeqCst), 4);
}

/// 覆盖 `allows_all` 的宿主：记录批次数与收到的目标，按前缀拒绝，可注入失败或错位的结果条数。
#[derive(Default)]
struct Batch {
    batches: AtomicUsize,
    urls: Mutex<Vec<String>>,
    fail: bool,
    short: bool,
}

impl NavigationAccess for Batch {
    async fn allows(&self, _url: &str, _viewer: &Viewer) -> Result<bool, String> {
        Err("allows_all must be the only entry".to_string())
    }

    async fn allows_all(&self, urls: &[String], _viewer: &Viewer) -> Result<Vec<bool>, String> {
        self.batches.fetch_add(1, Ordering::SeqCst);
        self.urls.lock().unwrap().extend(urls.iter().cloned());
        if self.fail {
            return Err("authz unavailable".to_string());
        }
        let mut grants: Vec<bool> = urls
            .iter()
            .map(|url| !url.starts_with("/admin/users"))
            .collect();
        if self.short {
            grants.pop();
        }
        Ok(grants)
    }
}

#[tokio::test]
async fn one_resolve_is_one_batch_and_denied_parents_still_drop_their_subtree() {
    let access = Batch::default();
    let tree = admin_navigation()
        .resolve(&access, &Viewer::authenticated("alice"), "/")
        .await
        .expect("navigation resolves");
    assert_eq!(access.batches.load(Ordering::SeqCst), 1);
    assert_eq!(
        *access.urls.lock().unwrap(),
        [
            "/customers",
            "/orders",
            "/admin/users",
            "/admin/users/roles"
        ]
    );
    let admin = &tree.groups()[1];
    assert_eq!(labels(admin.items()), ["Docs"]);
}

#[tokio::test]
async fn a_failed_or_mismatched_batch_ends_resolve_with_an_error() {
    let failing = Batch {
        fail: true,
        ..Batch::default()
    };
    let error = admin_navigation()
        .resolve(&failing, &Viewer::authenticated("alice"), "/")
        .await
        .err();
    assert_eq!(error.as_deref(), Some("authz unavailable"));

    let short = Batch {
        short: true,
        ..Batch::default()
    };
    let error = admin_navigation()
        .resolve(&short, &Viewer::authenticated("alice"), "/")
        .await
        .err();
    assert!(error.is_some_and(|error| error.contains("mismatched decision count")));
}

fn visibility(
    calls: Arc<AtomicUsize>,
    outcome: Result<bool, &'static str>,
) -> impl Fn(Viewer) -> Ready<Result<bool, String>> + Send + Sync + 'static {
    move |_viewer| {
        calls.fetch_add(1, Ordering::SeqCst);
        std::future::ready(outcome.map_err(str::to_string))
    }
}

#[tokio::test]
async fn async_visibility_runs_only_for_granted_items_and_its_errors_fail_resolve() {
    let calls = Arc::new(AtomicUsize::new(0));
    let navigation = |outcome| {
        Navigation::new().items([
            NavigationItem::make("Orders", "/orders")
                .authorize_with(visibility(calls.clone(), outcome)),
            NavigationItem::make("Users", "/admin/users")
                .authorize_with(visibility(calls.clone(), outcome)),
            NavigationItem::make("Roles", "/admin/users/roles")
                .parent("/admin/users")
                .authorize_with(visibility(calls.clone(), outcome)),
            NavigationItem::make("Docs", "/docs"),
        ])
    };
    let viewer = Viewer::authenticated("alice");

    let hidden = navigation(Ok(false))
        .resolve(&DenyPrefix("/admin"), &viewer, "/")
        .await
        .expect("navigation resolves");
    assert_eq!(labels(hidden.groups()[0].items()), ["Docs"]);
    // Users 被拒，它与子项 Roles 的可见性回调都不该被调用。
    assert_eq!(calls.swap(0, Ordering::SeqCst), 1);

    let shown = navigation(Ok(true))
        .resolve(&DenyPrefix("/admin"), &viewer, "/")
        .await
        .expect("navigation resolves");
    assert_eq!(labels(shown.groups()[0].items()), ["Orders", "Docs"]);

    let error = navigation(Err("visibility failed"))
        .resolve(&DenyPrefix("/admin"), &viewer, "/")
        .await;
    assert_eq!(error.err().as_deref(), Some("visibility failed"));
    // resolve_public 不求值异步可见性。
    calls.store(0, Ordering::SeqCst);
    let public = navigation(Ok(false)).resolve_public("/");
    assert_eq!(
        labels(public.groups()[0].items()),
        ["Orders", "Users", "Docs"]
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn active_with_replaces_the_prefix_match_with_the_given_predicate() {
    let item = NavigationItem::make("Reports", "/reports")
        .active_with(|path| path.starts_with("/insights"));
    assert!(item.is_active("/insights/weekly"));
    assert!(!item.is_active("/reports"));
}
