//! List 的批量操作条：只在选中非空时出现，数量走 `aria-live`，清除选择经 store 往返后集合为空，批量动作按选中数禁用或先弹确认。

use super::{loaded, people, people_list, render_with};
use crate::sdui::list::ListState;
use crate::sdui::store::{FieldApply, apply_field_operation};
use crate::sdui::{
    Action, ActionBarPosition, ClosureCtx, Color, ComponentEvent, ComponentOperation,
};
use serde_json::{Value, json};

fn tag_around<'a>(html: &'a str, needle: &str) -> &'a str {
    let at = html.find(needle).expect("needle is rendered");
    let start = html[..at].rfind('<').expect("tag start");
    let end = at + html[at..].find('>').expect("tag end");
    &html[start..end]
}

fn count_of(ctx: &ClosureCtx<'_>) -> u64 {
    ctx.get("count").and_then(Value::as_u64).unwrap_or(0)
}

#[tokio::test]
async fn an_empty_selection_renders_no_action_bar() {
    let state = loaded(ListState::new("people", people(3)), None).await;
    let list = people_list(&state).bulk_actions([Action::make("archive").label("Archive")]);

    let html = render_with(&list, &json!({}));
    assert!(!html.contains("kxed-action-bar"));
    assert!(!html.contains("Archive"));
}

#[tokio::test]
async fn the_bar_announces_the_count_and_offers_select_all_until_complete() {
    let state = loaded(ListState::new("people", people(3)), None).await;
    let list = people_list(&state).bulk_actions([Action::make("archive").label("Archive")]);

    let html = render_with(
        &list,
        &json!({"$list": {"people": {"selected": ["1", "3"]}}}),
    );
    let count = tag_around(&html, "kxed-action-bar-count");
    assert!(count.contains("aria-live=\"polite\""));
    assert!(html.contains("><!--kx:t-->2 selected<!--/kx:t--></span>"));
    assert!(tag_around(&html, "class=\"kxed-action-bar").contains("role=\"group\""));
    assert!(html.contains("aria-label=\"Bulk actions\""));
    let target = "data-livecell-update=\"field:$list.people.selected\"";
    assert!(html.contains(&format!(
        "{target} data-livecell-update-value=\"[&quot;1&quot;,&quot;2&quot;,&quot;3&quot;]\""
    )));
    assert!(html.contains(&format!("{target} data-livecell-update-value=\"[]\"")));
    assert!(html.contains("kxed-action-bar-bottom"));
}

#[tokio::test]
async fn clearing_the_selection_round_trips_through_the_store_and_hides_the_bar() {
    let state = loaded(ListState::new("people", people(3)), None).await;
    let list = people_list(&state).bulk_actions([Action::make("archive").label("Archive")]);
    let mut store = json!({"$list": {"people": {"selected": ["1", "2"]}}});
    assert_eq!(
        state.selection(&store),
        vec!["1".to_string(), "2".to_string()]
    );

    let clear = ComponentEvent {
        target: state.selected_target(),
        payload: json!({"value": []}),
        operation: ComponentOperation::Update { value: json!([]) },
    };
    assert_eq!(
        apply_field_operation(&mut store, &clear),
        FieldApply::Written
    );
    assert!(state.selection(&store).is_empty());
    assert!(!render_with(&list, &store).contains("kxed-action-bar"));
}

#[tokio::test]
async fn the_list_passes_close_button_escape_and_corner_position_to_the_bar() {
    let state = loaded(ListState::new("people", people(3)), None).await;
    let store = json!({"$list": {"people": {"selected": ["1"]}}});

    let archive = || people_list(&state).bulk_actions([Action::make("archive").label("Archive")]);
    let plain = render_with(&archive(), &store);
    assert!(plain.contains("kxed-action-bar-close"));
    assert!(!plain.contains("data-kxed-close-on-escape"));

    let list = archive()
        .without_action_bar_close_button()
        .action_bar_position(ActionBarPosition::BottomEnd);
    let bare = render_with(&list, &store);
    assert!(!bare.contains("kxed-action-bar-close"));
    let bar = bare.find("kxed-action-bar-end").expect("corner bar");
    assert!(bar > bare.find("class=\"kxed-list\"").expect("items"));

    let escape = render_with(&list.action_bar_close_on_escape(), &store);
    assert!(escape.contains("data-kxed-close-on-escape=\"true\""));
    assert!(tag_around(&escape, "kxed-action-bar-close").contains(" hidden"));
}

#[tokio::test]
async fn bulk_actions_disable_by_count_and_confirm_before_running() {
    let state = loaded(ListState::new("people", people(3)), None).await;
    let list = people_list(&state)
        .bulk_actions([
            Action::make("merge")
                .label("Merge")
                .disabled_if(|ctx: &ClosureCtx<'_>| count_of(ctx) < 2),
            Action::make("purge")
                .label("Purge")
                .color(Color::Danger)
                .requires_confirmation(),
        ])
        .action_bar_position(ActionBarPosition::Bottom);

    let mut open = crate::sdui::actions::modal_testing::open_state(&["purge"]);
    open["$list"] = json!({"people": {"selected": ["1"]}});
    let one = render_with(&list, &open);
    assert!(tag_around(&one, "data-livecell-click=\"merge\"").contains(" disabled"));
    assert!(one.contains("role=\"dialog\""));
    assert!(one.contains("kxed-color-danger"));
    let bar = one.find("kxed-action-bar-bottom").expect("floating bar");
    assert!(bar > one.find("class=\"kxed-list\"").expect("items"));
    let kept = one
        .find("class=\"kxed-list-toolbar\"")
        .expect("top toolbar stays");
    assert!(kept < one.find("class=\"kxed-list\"").expect("items"));

    let two = render_with(
        &list,
        &json!({"$list": {"people": {"selected": ["1", "2"]}}}),
    );
    assert!(!tag_around(&two, "data-livecell-click=\"merge\"").contains(" disabled"));
}
