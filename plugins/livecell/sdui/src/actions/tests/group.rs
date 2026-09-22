use crate::actions::{Action, ActionGroup};

fn two_actions() -> [Action; 2] {
    [
        Action::make("edit").label("Edit"),
        Action::make("delete").label("Delete"),
    ]
}

#[test]
fn dropdown_group_puts_every_action_behind_one_alpine_panel() {
    let html = ActionGroup::make(two_actions())
        .label("More")
        .key("row-1")
        .align_start()
        .render()
        .into_string();
    assert!(html.contains("class=\"kxed-action-group\""));
    assert!(html.contains("kxed-action-group-trigger"));
    assert!(html.contains("aria-haspopup=\"menu\""));
    assert!(html.contains("x-bind:aria-expanded=\"open\""));
    assert!(html.contains("x-on:click=\"open=!open\""));
    assert!(html.contains("class=\"kxed-action-group-panel\""));
    assert!(html.contains("role=\"menu\""));
    assert!(html.contains("x-on:click.outside=\"open=false\""));
    assert!(html.contains("x-on:keydown.escape=\"open=false\""));
    assert!(html.contains("inset-inline-start:0"));
    assert!(html.contains("data-livecell-key=\"action-group:row-1\""));
    assert!(html.contains("data-livecell-click=\"edit\""));
    assert!(html.contains("data-livecell-click=\"delete\""));
}

#[test]
fn inline_group_drops_the_trigger_and_the_panel() {
    let html = ActionGroup::make(two_actions())
        .inline()
        .render()
        .into_string();
    assert!(html.contains("class=\"kxed-action-group\""));
    assert!(!html.contains("x-data"));
    assert!(!html.contains("kxed-action-group-panel"));
    assert!(!html.contains("kxed-action-group-trigger"));
    assert!(html.contains("data-livecell-click=\"edit\""));
    assert!(html.contains("data-livecell-click=\"delete\""));
}

#[test]
fn group_visibility_and_member_visibility_are_decided_separately() {
    assert_eq!(
        ActionGroup::make(two_actions())
            .visible(false)
            .render()
            .into_string(),
        ""
    );

    let html = ActionGroup::make([
        Action::make("edit").label("Edit"),
        Action::make("delete").label("Delete").authorize(false),
    ])
    .render()
    .into_string();
    assert!(html.contains("data-livecell-click=\"edit\""));
    assert!(!html.contains("data-livecell-click=\"delete\""));
}
