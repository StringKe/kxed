//! 批量动作：按钮只发意图，执行对象是应用这次调用时表格的选中集合。

use super::pages::{call, message, runtime_for, update};
use super::support::Notes;
use kxed_livecell_sdui::{
    modal_field, ComponentUpdate, Effect, LivecellRuntime, MountedPage, ServerMessage, Viewer,
};
use serde_json::{json, Value};

const BULK: &str = "$resource.action.rename_selected";
const SELECTED: &str = "field:$table.notes.selected";

fn title(value: &str) -> ComponentUpdate {
    update(
        &format!("field:{}", modal_field(BULK, "title")),
        json!(value),
    )
}

async fn send(
    runtime: &LivecellRuntime,
    page: &MountedPage,
    event_id: &str,
    revision: u64,
    updates: Vec<ComponentUpdate>,
    params: Vec<Value>,
) -> ServerMessage {
    runtime
        .handle(
            message(page, event_id, revision, updates, vec![call(BULK, params)]),
            &Viewer::anonymous(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn bulk_authorizes_every_record_before_service_and_rejects_keys_in_params() {
    let notes = Notes::seed();
    notes.allow_action("rename_selected", Some(1), true);
    let runtime = runtime_for(&notes);
    let page = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    let selected = update(SELECTED, json!(["1", "2"]));
    let form = title("  Renamed  ");
    let updates = vec![selected.clone(), form.clone()];
    let denied = send(&runtime, &page, "denied", page.revision, updates, vec![]).await;
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    notes.allow_action("rename_selected", Some(2), true);
    let mut revision = denied.revision;
    for (index, params) in [json!(["1", "2"]), json!(["1", "1"]), json!("1")]
        .into_iter()
        .enumerate()
    {
        let id = format!("forged-{index}");
        revision = send(&runtime, &page, &id, revision, vec![], vec![params])
            .await
            .revision;
        assert_eq!(notes.titles(), ["First note", "Second note"]);
    }
    let updates = vec![selected, form];
    let accepted = send(&runtime, &page, "accepted", revision, updates, vec![]).await;
    assert!(accepted.error.is_none());
    assert_eq!(notes.titles(), ["Renamed", "Renamed"]);
    let updates = vec![title("Stale")];
    let replay = send(&runtime, &page, "stale", accepted.revision, updates, vec![]).await;
    assert!(replay.error.is_none());
    assert_eq!(notes.titles(), ["Renamed", "Renamed"]);
}

/// 同一次渲染上先取消勾选再点批量按钮：渲染时按钮看到的是 1 和 2，动作只落在应用时仍选中的 1 上。
#[tokio::test]
async fn bulk_runs_on_the_selection_at_apply_time() {
    let notes = Notes::seed();
    for id in [1, 2] {
        notes.allow_action("rename_selected", Some(id), true);
    }
    let runtime = runtime_for(&notes);
    let page = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    let both = vec![update(SELECTED, json!(["1", "2"]))];
    let rendered = runtime
        .handle(
            message(&page, "select", page.revision, both, vec![]),
            &Viewer::anonymous(),
        )
        .await
        .unwrap();
    let updates = vec![update(SELECTED, json!(["1"])), title("Only first")];
    let reply = send(&runtime, &page, "bulk", rendered.revision, updates, vec![]).await;
    assert!(reply.error.is_none());
    assert_eq!(notes.titles(), ["Only first", "Second note"]);
}

#[tokio::test]
async fn selected_rows_show_bulk_actions_inside_the_action_bar() {
    let notes = Notes::seed();
    for id in [1, 2] {
        notes.allow_action("rename_selected", Some(id), true);
    }
    let runtime = runtime_for(&notes);
    let page = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(!page.html.__rendered().contains("role=\"toolbar\""));
    let selected = vec![update(SELECTED, json!(["1", "2"]))];
    let reply = runtime
        .handle(
            message(&page, "select", page.revision, selected, vec![]),
            &Viewer::anonymous(),
        )
        .await
        .unwrap();
    let html = reply
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect");
    let bar = html.find("role=\"toolbar\"").expect("action bar");
    assert!(html[bar..].contains("aria-live=\"polite\""), "{html}");
    assert!(html[bar..].contains(BULK), "{html}");
    assert!(!html[..bar].contains(BULK), "{html}");
}

#[tokio::test]
async fn bulk_business_failure_keeps_records_and_modal_input() {
    let notes = Notes::seed();
    for id in [1, 2] {
        notes.allow_action("rename_selected", Some(id), true);
    }
    notes.fail_actions();
    let runtime = runtime_for(&notes);
    let page = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    let updates = vec![update(SELECTED, json!(["1", "2"])), title("Attempt")];
    let response = send(&runtime, &page, "failure", page.revision, updates, vec![]).await;
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    assert!(response.effects.iter().any(
        |effect| matches!(effect, Effect::Morph { html, .. } if html.contains("value=\"Attempt\""))
    ));
}
