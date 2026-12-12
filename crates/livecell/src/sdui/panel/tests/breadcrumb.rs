use super::admin_navigation;
use crate::sdui::panel::Breadcrumb;

#[test]
fn breadcrumb_last_segment_is_never_a_link() {
    let html = Breadcrumb::make()
        .item("Shop", "/shop")
        .item("Orders", "/shop/orders")
        .render_to_string();
    assert!(html.contains("class=\"kxed-breadcrumb-link\""));
    assert!(html.contains("href=\"/shop\""));
    assert!(!html.contains("href=\"/shop/orders\""));
    assert!(html.contains("aria-current=\"page\""));
    assert!(Breadcrumb::make().render_to_string().is_empty());
}

#[test]
fn breadcrumb_can_follow_the_resolved_active_trail() {
    let tree = admin_navigation().resolve_public("/admin/users/roles");
    let breadcrumb = Breadcrumb::from_navigation(&tree);
    assert_eq!(breadcrumb.len(), 2);
    let html = breadcrumb.render_to_string();
    assert!(html.contains("href=\"/admin/users\""));
    assert!(
        html.contains("<!--kx:t-->Roles<!--/kx:t--></span>"),
        "{html}"
    );
}

/// 超过五段时首段与末尾三段留下，中间折成省略号，读屏仍能读到被折叠的层级名。
#[test]
fn deep_breadcrumbs_fold_the_middle_levels() {
    let crumbs = |names: &[&str]| {
        let mut crumb = Breadcrumb::make();
        for name in names {
            crumb = crumb.item(*name, format!("/{name}"));
        }
        crumb
    };
    let html = crumbs(&["A", "B", "C", "D", "E", "F"]).render_to_string();
    assert!(html.contains("href=\"/A\""));
    assert!(!html.contains("href=\"/B\"") && !html.contains("href=\"/C\""));
    assert!(!html.contains(" title="), "{html}");
    assert!(html.contains("data-kxed-tooltip-text=\"B / C\""), "{html}");
    assert!(
        html.contains("data-kxed-tooltip-placement=\"bottom\""),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"kxed-sr-only\"><!--kx:t-->B / C<!--/kx:t--></span>"),
        "{html}"
    );
    assert!(
        html.contains("href=\"/D\"") && html.contains("<!--kx:t-->F<!--/kx:t--></span>"),
        "{html}"
    );

    let five = crumbs(&["A", "B", "C", "D", "E"]).render_to_string();
    assert!(!five.contains("kxed-breadcrumb-ellipsis"));
    assert!(five.contains("href=\"/B\""));
}
