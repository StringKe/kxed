//! 批量动作：按钮只发意图，执行对象是应用这次调用时表格的选中集合。

use super::derived::{field_errors, morphed};
use super::pages::runtime_for;
use super::support::Notes;
use crate::sdui::{LiveTest, Viewer, modal_field};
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
    let denied = page.submit(BULK).await.unwrap();
    assert!(morphed(
        denied,
        "You do not have permission to use this feature"
    ));
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    notes.allow_action("rename_selected", Some(2), true);
    for params in [json!(["1", "2"]), json!(["1", "1"]), json!("1")] {
        page.call(BULK, [params]).await.unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"]);
    }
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
    page.assert_dont_see("class=\"kxed-action-bar-count\"");
    page.set(SELECTED, json!(["1", "2"])).sync().await.unwrap();
    let html = page.html();
    let bar = html
        .find("class=\"kxed-action-bar-count\"")
        .expect("action bar");
    assert!(html[bar..].contains("aria-live=\"polite\""), "{html}");
    assert!(html[bar..].contains(BULK), "{html}");
    assert!(!html[..bar].contains(BULK), "{html}");
}

/// 动作区只剩渲染锚点注释时 `:empty` 才成立，样式靠它收起分隔线。
#[tokio::test]
async fn a_selection_without_permission_leaves_the_action_area_empty() {
    let notes = Notes::seed();
    notes.allow_action("rename_selected", Some(1), true);
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.set(SELECTED, json!(["1", "2"])).sync().await.unwrap();
    let html = page.html();
    let at = html
        .find("class=\"kxed-action-bar-actions\"")
        .expect("action area");
    let area = &html[at + html[at..].find('>').expect("tag end") + 1..];
    let mut rest = &area[..area.find("</div>").expect("closed")];
    while let Some(comment) = rest.strip_prefix("<!--") {
        rest = &comment[comment.find("-->").expect("comment end") + 3..];
    }
    assert_eq!(rest, "", "{html}");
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
    assert!(morphed(response, "Cannot change these notes"));
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let open = format!("field:{}", crate::sdui::actions::modal_open_field(BULK));
    page.set(SELECTED, json!(["1", "2"]))
        .set(open, true)
        .sync()
        .await
        .unwrap();
    page.assert_see("value=\"Attempt\"");
}

#[tokio::test]
async fn bulk_form_validation_allows_resubmit_without_reselection() {
    let notes = Notes::seed();
    notes.allow_action("rename_selected", Some(1), true);
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.set(SELECTED, json!(["1"]));
    title(&mut page, "");
    let rejected = page.submit(BULK).await.unwrap();
    assert_eq!(field_errors(rejected), [modal_field(BULK, "title")]);
    assert_eq!(notes.titles(), ["First note", "Second note"]);

    title(&mut page, "Corrected");
    page.submit(BULK).await.unwrap();
    assert_eq!(notes.titles(), ["Corrected", "Second note"]);
}

#[tokio::test]
async fn bulk_partial_failure_reloads_the_list_and_requires_reselection() {
    for (removed, deleted, survivor_id, survivor) in [
        (1, "First note", "2", "Second note"),
        (2, "Second note", "1", "First note"),
    ] {
        let notes = Notes::seed();
        for id in [1, 2] {
            notes.allow_action("rename_selected", Some(id), true);
        }
        notes.remove_before_bulk_failure(removed);
        let runtime = runtime_for(&notes);
        runtime.set_recovery_enabled(true);
        let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
        page.assert_see("First note").assert_see("Second note");
        page.set(SELECTED, json!(["1", "2"]));
        title(&mut page, "Attempt");
        let failed = page.submit(BULK).await.unwrap();
        assert!(failed.error.is_none());
        assert!(morphed(failed, "Later note conflicts"));
        assert_eq!(notes.titles(), [survivor]);
        page.assert_dont_see(deleted)
            .assert_see(survivor)
            .assert_dont_see("class=\"kxed-action-bar-count\"")
            .assert_see("\"selected\":[]");

        let replay = page.submit(BULK).await.unwrap();
        assert!(morphed(replay, "Select the records again to retry."));
        assert_eq!(notes.titles(), [survivor]);
        page.set(SELECTED, json!([survivor_id]));
        title(&mut page, "Reselected");
        page.submit(BULK).await.unwrap();
        assert_eq!(notes.titles(), ["Reselected"]);
        page.assert_see("Reselected")
            .assert_dont_see(survivor)
            .assert_see("\"selected\":[]");

        let (_, store) = page.html().split_once(" data-livecell-store ").unwrap();
        let (_, store) = store.split_once('>').unwrap();
        let (store, _) = store.split_once("</script>").unwrap();
        let snapshot: serde_json::Value = serde_json::from_str(store).unwrap();
        page.set(SELECTED, snapshot["$table"]["notes"]["selected"].clone());
        let replacement = runtime_for(&notes);
        replacement.set_recovery_enabled(true);
        let mut restored = page.remount_on(&replacement, "/notes").await.unwrap();
        restored.assert_dont_see("class=\"kxed-action-bar-count\"");
        title(&mut restored, "Should not run");
        let replay = restored.submit(BULK).await.unwrap();
        assert!(morphed(replay, "Select the records again to retry."));
        assert_eq!(notes.titles(), ["Reselected"]);
    }
}

/// 选择列由声明过的 Bulk 动作决定，结果为空时也保留，空表与有数据时各列位置一致。
#[tokio::test]
async fn an_empty_result_keeps_the_select_column_of_bulk_tables() {
    let notes = Notes::seed();
    for id in [1, 2] {
        notes.allow_action("rename_selected", Some(id), true);
    }
    let runtime = runtime_for(&notes);
    let populated = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    populated.assert_see("kxed-table-select-all");
    for length in [1, 3, 8, 32] {
        let search = format!("/notes?notes_s_title={}", "z".repeat(length));
        let empty = runtime.test(&search, Viewer::anonymous()).await.unwrap();
        empty.assert_see("data-state=\"empty\"");
        empty.assert_see("kxed-table-select-all");
    }
}
