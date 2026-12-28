use super::attribute;
use crate::sdui::actions::modal_testing;
use crate::sdui::{Action, ActionGroup};

fn row_actions() -> Vec<Action> {
    vec![
        Action::make("view").label("View"),
        Action::make("edit").label("Edit").authorize(false),
        Action::make("duplicate").label("Duplicate"),
        Action::make("delete")
            .label("Delete")
            .requires_confirmation(),
    ]
}

#[test]
fn overflow_keeps_the_first_visible_actions_inline_and_folds_the_rest_into_a_menu() {
    let group = ActionGroup::make(row_actions())
        .label("More")
        .key("row-7")
        .overflow(2);
    let html = modal_testing::render_open(&group, &["delete"]);
    assert!(
        html.starts_with("<div class=\"kxed-action-group\""),
        "{html}"
    );
    assert!(html.contains("data-livecell-key=\"action-group:row-7\""));
    assert!(
        !html.contains("data-livecell-click=\"edit\""),
        "unauthorized actions take no slot"
    );
    let menu_at = html.find("data-livecell-menu").expect("folded menu");
    let (inline, menu) = html.split_at(menu_at);
    assert!(inline.contains("data-livecell-click=\"view\""));
    assert!(inline.contains("data-livecell-click=\"duplicate\""));
    assert!(!inline.contains("role=\"menuitem\""), "{html}");
    assert!(menu.contains("data-livecell-click=\"delete\""));
    assert_eq!(menu.matches("role=\"menuitem\"").count(), 1, "{html}");
    assert!(
        menu.contains("class=\"kxed-modal\""),
        "confirmation travels with the folded action"
    );
    let trigger = &menu[menu.find("<button").unwrap()..];
    assert_eq!(attribute(trigger, "aria-haspopup"), Some("menu"));
    assert!(
        trigger.contains("<!--kx:t-->More<!--/kx:t--></button>"),
        "{html}"
    );
    assert!(html.contains("data-placement=\"bottom-end\""));
}

#[test]
fn overflow_without_leftovers_renders_no_menu() {
    let group = ActionGroup::make(row_actions()).overflow(3);
    let html = modal_testing::render_open(&group, &["delete"]);
    assert!(!html.contains("data-livecell-menu"), "{html}");
    assert!(!html.contains("aria-haspopup=\"menu\""), "{html}");
    assert!(html.contains("data-livecell-click=\"delete\""));
}

#[test]
fn menu_mode_puts_every_visible_action_behind_the_trigger() {
    let html = ActionGroup::make(row_actions())
        .label("Row actions")
        .align_start()
        .menu()
        .render_to_string();
    let menu_at = html.find("data-livecell-menu").expect("menu");
    assert!(!html[..menu_at].contains("data-livecell-click"), "{html}");
    assert_eq!(html.matches("role=\"menuitem\"").count(), 3, "{html}");
    assert!(html.contains("data-placement=\"bottom-start\""));
    assert!(!html.contains("kxed-action-group-panel"), "{html}");

    let hidden = ActionGroup::make(row_actions())
        .menu()
        .authorize(false)
        .render_to_string();
    assert_eq!(hidden, "");
}
