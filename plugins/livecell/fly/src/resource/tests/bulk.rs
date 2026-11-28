//! 批量动作：按钮只发意图，执行对象是应用这次调用时表格的选中集合。

use super::pages::runtime_for;
use super::support::Notes;
use kxed_livecell_sdui::{modal_field, Effect, LiveTest, Viewer};
use serde_json::json;

const BULK: &str = "$resource.action.rename_selected";
const SELECTED: &str = "field:$table.notes.selected";

fn title(page: &mut LiveTest<'_>, value: &str) {
    page.set(format!("field:{}", modal_field(BULK, "title")), value);
}

#[tokio::test]
async fn bulk_authorizes_every_record_before_service_and_rejects_keys_in_params() {
    let notes = Notes::seed();
    notes.allow_action("rename_selected", Some(1), true);
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.set(SELECTED, json!(["1", "2"]));
    title(&mut page, "  Renamed  ");
    page.submit(BULK).await.unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    notes.allow_action("rename_selected", Some(2), true);
    for params in [json!(["1", "2"]), json!(["1", "1"]), json!("1")] {
        page.call(BULK, [params]).await.unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"]);
    }
    page.set(SELECTED, json!(["1", "2"]));
    title(&mut page, "  Renamed  ");
    let accepted = page.submit(BULK).await.unwrap();
    assert!(accepted.error.is_none());
    assert_eq!(notes.titles(), ["Renamed", "Renamed"]);
    title(&mut page, "Stale");
    let replay = page.submit(BULK).await.unwrap();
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
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.set(SELECTED, json!(["1", "2"])).sync().await.unwrap();
    page.set(SELECTED, json!(["1"]));
    title(&mut page, "Only first");
    let reply = page.submit(BULK).await.unwrap();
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
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.assert_dont_see("role=\"toolbar\"");
    let reply = page.set(SELECTED, json!(["1", "2"])).sync().await.unwrap();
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
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.set(SELECTED, json!(["1", "2"]));
    title(&mut page, "Attempt");
    let response = page.submit(BULK).await.unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    assert!(response.effects.iter().any(
        |effect| matches!(effect, Effect::Morph { html, .. } if html.contains("value=\"Attempt\""))
    ));
}
