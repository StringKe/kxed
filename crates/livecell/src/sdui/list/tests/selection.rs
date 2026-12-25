//! 选择集合的往返：勾选框写进 `$list.<名>.selected`，渲染与批量动作都只认当前记录里的 key。

use super::{loaded, people, people_list, render_with};
use crate::sdui::list::ListState;
use crate::sdui::store::{FieldApply, apply_field_operation};
use crate::sdui::{Action, ClosureCtx, ComponentEvent, ComponentOperation};
use serde_json::json;

#[tokio::test]
async fn checkboxes_bind_to_the_list_namespace_and_reflect_the_store() {
    let state = loaded(ListState::new("people", people(3)), None).await;
    let list = people_list(&state).bulk_actions([Action::make("archive").label(
        |ctx: &ClosureCtx<'_>| format!("Archive {}", crate::sdui::cell_text(ctx.get("count"))),
    )]);

    let idle = render_with(&list, &json!({}));
    assert!(idle.contains("data-livecell-field=\"$list.people.selected\""));
    assert!(idle.contains("data-livecell-model=\"field:$list.people.selected\""));
    assert!(idle.contains("aria-label=\"Select User 1\""));
    assert!(idle.contains("Select all"));
    assert!(!idle.contains("kxed-action-bar"));
    assert!(!idle.contains(" checked"));

    let store = json!({"$list": {"people": {"selected": ["2", "99", "2"]}}});
    let picked = render_with(&list, &store);
    assert_eq!(picked.matches(" checked").count(), 1);
    assert!(picked.contains("><!--kx:t-->1 selected<!--/kx:t--></span>"));
    assert!(picked.contains("Archive 1"));
}

#[tokio::test]
async fn a_browser_write_round_trips_through_the_store_and_is_filtered_on_read() {
    let state = loaded(ListState::new("people", people(3)), None).await;
    let mut store = json!({});
    let event = ComponentEvent {
        target: state.selected_target(),
        payload: json!({"value": ["3", "1", "evil"]}),
        operation: ComponentOperation::Update {
            value: json!(["3", "1", "evil"]),
        },
    };

    assert_eq!(
        apply_field_operation(&mut store, &event),
        FieldApply::Written
    );
    assert_eq!(
        state.selection(&store),
        vec!["1".to_string(), "3".to_string()]
    );

    let html = render_with(&people_list(&state).selectable(), &store);
    assert_eq!(html.matches(" checked").count(), 2);
}

#[tokio::test]
async fn select_all_writes_the_rendered_keys_and_hides_once_complete() {
    let state = loaded(ListState::new("people", people(2)), None).await;
    let list = people_list(&state).selectable();

    let none = render_with(&list, &json!({}));
    assert!(none.contains("data-livecell-update=\"field:$list.people.selected\" data-livecell-update-value=\"[&quot;1&quot;,&quot;2&quot;]\""), "{none}");

    crate::sdui::csp_subset::assert_csp_subset(&none);
    let all = render_with(
        &list,
        &json!({"$list": {"people": {"selected": ["1", "2"]}}}),
    );
    assert!(!all.contains("Select all"));
    assert!(all.contains("Clear selection"));
    assert!(
        all.contains(
            "data-livecell-update=\"field:$list.people.selected\" data-livecell-update-value=\"[]\""
        ),
        "{all}"
    );
}

#[test]
fn numeric_list_names_get_an_underscore_so_the_store_root_stays_an_object() {
    let state = ListState::new("2024", people(1));
    assert_eq!(state.name(), "_2024");
    assert_eq!(state.selected_path(), "$list._2024.selected");
}
