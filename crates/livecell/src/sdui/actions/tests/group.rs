use crate::sdui::actions::{Action, ActionGroup};
use crate::sdui::menu::{Menu, MenuPlacement};

fn two_actions() -> [Action; 2] {
    [
        Action::make("edit").label("Edit"),
        Action::make("delete").label("Delete"),
    ]
}

/// 从菜单根起的片段：分组外壳之外的部分与单独渲染的 Menu 逐字相同。
fn menu_part(html: &str) -> &str {
    let at = html.find("<div class=\"kxed-menu\"").expect("menu root");
    let tail = html[at..].strip_suffix("</div>").unwrap_or(&html[at..]);
    tail.strip_suffix("<!--/kx:t-->").unwrap_or(tail)
}

#[test]
fn dropdown_group_renders_the_same_menu_as_menu_itself() {
    let html = ActionGroup::make(two_actions())
        .label("More")
        .key("row-1")
        .align_start()
        .render_to_string();
    assert!(
        html.starts_with("<div class=\"kxed-action-group\""),
        "{html}"
    );
    assert!(html.contains("data-livecell-key=\"action-group:row-1\""));
    crate::sdui::csp_subset::assert_csp_subset(&html);
    let menu = Menu::make("More")
        .key("action-group-row-1")
        .placement(MenuPlacement::BottomStart)
        .action(Action::make("edit").label("Edit"))
        .action(Action::make("delete").label("Delete"))
        .render_to_string();
    assert_eq!(menu_part(&html), menu, "{html}");
    assert!(!html.contains("kxed-action-group-panel"), "{html}");
}

#[test]
fn dropdown_group_items_are_menu_items_with_the_slide_transition() {
    let html = ActionGroup::make(two_actions())
        .label("More")
        .render_to_string();
    assert!(html.contains("role=\"menu\""), "{html}");
    assert_eq!(html.matches("role=\"menuitem\"").count(), 2, "{html}");
    assert!(html.contains("aria-haspopup=\"menu\""), "{html}");
    assert!(html.contains("data-placement=\"bottom-end\""), "{html}");
    assert!(html.contains("x-transition:enter=\"kxed-motion-slide-enter\""));
    assert!(html.contains("x-transition:leave=\"kxed-motion-slide-leave\""));
}

#[test]
fn inline_group_drops_the_trigger_and_the_menu() {
    let html = ActionGroup::make(two_actions())
        .inline()
        .render_to_string();
    assert!(html.contains("class=\"kxed-action-group\""));
    assert!(!html.contains("x-data"));
    assert!(!html.contains("data-livecell-menu"));
    assert!(!html.contains("role=\"menuitem\""));
    assert!(html.contains("data-livecell-click=\"edit\""));
    assert!(html.contains("data-livecell-click=\"delete\""));
}

#[test]
fn group_visibility_and_member_visibility_are_decided_separately() {
    assert_eq!(
        ActionGroup::make(two_actions())
            .visible(false)
            .render_to_string(),
        ""
    );

    let html = ActionGroup::make([
        Action::make("edit").label("Edit"),
        Action::make("delete").label("Delete").authorize(false),
    ])
    .render_to_string();
    assert!(html.contains("data-livecell-click=\"edit\""));
    assert!(!html.contains("data-livecell-click=\"delete\""));
}
