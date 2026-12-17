use super::pages::runtime_for;
use super::support::Notes;
use crate::fly::resource::access::AUTHORIZE_CONCURRENCY;
use crate::fly::{
    EditPage, ListPage, ResourceAccess, ResourceOperation, ViewPage, ACTION_DELETE, ACTION_SAVE,
};
use crate::sdui::{modal_field, Effect, LivecellRuntime, ServerMessage, Viewer};
use serde_json::json;

fn rendered(response: &ServerMessage) -> String {
    response
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .collect()
}

fn denied_text(path: &str) -> &'static str {
    if path.ends_with("/create") {
        "permission to create these records"
    } else {
        "permission to view or change these records"
    }
}

#[tokio::test]
async fn denied_mounts_do_not_expose_records_or_run_form_side_effects() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::default());
    let runtime = runtime_for(&notes);
    for path in ["/notes", "/notes/create", "/notes/1", "/notes/1/edit"] {
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        page.assert_see(denied_text(path))
            .assert_dont_see("First note");
        let response = page.call(ACTION_DELETE, [json!(1)]).await.unwrap();
        assert!(!rendered(response).contains("First note"));
    }
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    assert_eq!(notes.drafts(), 0);
}

#[tokio::test]
async fn disabled_delete_actions_cannot_be_called_directly() {
    let notes = Notes::seed();
    let runtime = LivecellRuntime::default();
    let list = notes.clone();
    runtime
        .page("/notes", move || {
            ListPage::make(list.clone()).without_row_delete()
        })
        .unwrap();
    let view = notes.clone();
    runtime
        .page("/notes/{id}", move || {
            ViewPage::make(view.clone()).without_delete()
        })
        .unwrap();
    let edit = notes.clone();
    runtime
        .page("/notes/{id}/edit", move || {
            EditPage::make(edit.clone()).without_delete()
        })
        .unwrap();
    for path in ["/notes", "/notes/1", "/notes/1/edit"] {
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        let response = page.call(ACTION_DELETE, [json!(1)]).await.unwrap();
        assert_eq!(response.error, None);
        assert_eq!(notes.titles(), ["First note", "Second note"], "{path}");
    }
}

#[tokio::test]
async fn revoked_access_stops_each_page_before_updates_or_actions() {
    for path in ["/notes", "/notes/create", "/notes/1", "/notes/1/edit"] {
        let notes = Notes::seed();
        let runtime = runtime_for(&notes);
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        notes.set_access(ResourceAccess::none());
        page.set("field:title", "forged edit");
        let save_response = page.call(ACTION_SAVE, []).await.unwrap();
        let save_html = rendered(save_response);
        assert!(save_html.contains(denied_text(path)), "{path}: {save_html}");
        let _ = page.call(ACTION_DELETE, [json!(1)]).await.unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"], "{path}");
        let html = page.html();
        assert!(html.contains(denied_text(path)), "{path}: {html}");
        assert!(!html.contains("First note"), "{path}: {html}");
    }
}

#[tokio::test]
async fn read_only_access_hides_mutations_and_blocks_forged_calls() {
    let notes = Notes::seed();
    notes.set_access(
        ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::View),
    );
    let runtime = runtime_for(&notes);
    let mut list = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    list.assert_see("First note")
        .assert_dont_see("/notes/create")
        .assert_dont_see("/notes/1/edit")
        .assert_dont_see(ACTION_DELETE);
    list.call(ACTION_DELETE, [json!(1)]).await.unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let view = runtime.test("/notes/1", Viewer::anonymous()).await.unwrap();
    view.assert_see("First note")
        .assert_dont_see("/notes/1/edit");
}

#[tokio::test]
async fn record_permissions_are_distinct_and_rechecked_for_forged_ids() {
    let notes = Notes::seed();
    notes.set_record_access(2, ResourceAccess::none().allow(ResourceOperation::View));
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.assert_see("/notes/1/edit")
        .assert_dont_see("/notes/2/edit");
    page.call(ACTION_DELETE, [json!(2)]).await.unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    page.call(ACTION_DELETE, [json!(1)]).await.unwrap();
    assert_eq!(notes.titles(), ["Second note"]);
}

#[tokio::test]
async fn list_rows_are_authorized_concurrently_not_one_after_another() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let page = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(page.html.contains("/notes/2/edit"));
    assert_eq!(notes.access_peak(), 2);
}

#[tokio::test]
async fn a_full_page_keeps_row_and_action_authorization_within_the_concurrency_bound() {
    let notes = Notes::with_rows(25);
    let runtime = runtime_for(&notes);
    let page = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(page.html.contains("/notes/25/edit"));
    assert_eq!(notes.access_peak(), AUTHORIZE_CONCURRENCY);
    assert_eq!(notes.action_peak(), AUTHORIZE_CONCURRENCY);
}

#[tokio::test]
async fn bulk_action_authorizes_selected_records_within_the_concurrency_bound() {
    let notes = Notes::with_rows(12);
    (1..=12).for_each(|id| notes.allow_action("rename_selected", Some(id), true));
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    let keys: Vec<String> = (1..=12).map(|id| id.to_string()).collect();
    let title = modal_field("$resource.action.rename_selected", "title");
    page.set("field:$table.notes.selected", json!(keys))
        .set(format!("field:{title}"), "Renamed");
    let reply = page
        .submit("$resource.action.rename_selected")
        .await
        .unwrap();
    assert!(reply.error.is_none());
    assert_eq!(notes.titles(), vec!["Renamed"; 12]);
    assert_eq!(notes.action_peak_before_run(), Some(AUTHORIZE_CONCURRENCY));
}

#[tokio::test]
async fn trusted_viewer_reaches_data_operations_and_form_hooks() {
    let notes = Notes::seed();
    let viewer = Viewer::authenticated("member").with_tenant("alpha");
    notes.require_viewer(viewer.clone());
    let runtime = runtime_for(&notes);
    let mut create = runtime.test("/notes/create", viewer.clone()).await.unwrap();
    assert_eq!(notes.drafts(), 1);
    create
        .set("field:title", "Third note")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note", "Third note"]);
    let list = runtime.test("/notes", viewer.clone()).await.unwrap();
    list.assert_see("Third note");
    let view = runtime.test("/notes/3", viewer.clone()).await.unwrap();
    view.assert_see("Third note");
    let mut edit = runtime.test("/notes/3/edit", viewer.clone()).await.unwrap();
    edit.set("field:title", "Changed note")
        .submit(ACTION_SAVE)
        .await
        .unwrap();
    assert_eq!(
        notes.titles(),
        ["First note", "Second note", "Changed note"]
    );
    edit.call(ACTION_DELETE, []).await.unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let denied = runtime
        .test(
            "/notes",
            Viewer::authenticated("member").with_tenant("beta"),
        )
        .await
        .unwrap();
    denied
        .assert_dont_see("First note")
        .assert_see("Viewer scope mismatch");
}
