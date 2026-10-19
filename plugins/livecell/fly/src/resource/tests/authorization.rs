use super::pages::{call, message, runtime_for, update};
use super::support::Notes;
use crate::resource::access::AUTHORIZE_CONCURRENCY;
use crate::{
    EditPage, ListPage, ResourceAccess, ResourceOperation, ViewPage, ACTION_DELETE, ACTION_SAVE,
};
use kxed_livecell_sdui::{modal_field, Effect, LivecellRuntime, ServerMessage, Viewer};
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

#[tokio::test]
async fn denied_mounts_do_not_expose_records_or_run_form_side_effects() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::default());
    let runtime = runtime_for(&notes);
    for path in ["/notes", "/notes/create", "/notes/1", "/notes/1/edit"] {
        let page = runtime
            .mount(path, None, Viewer::anonymous())
            .await
            .unwrap();
        assert!(
            page.html
                .__rendered()
                .contains("permission to view or change these records"),
            "{path}"
        );
        assert!(!page.html.__rendered().contains("First note"), "{path}");
        let response = runtime
            .handle(
                message(
                    &page,
                    "forged",
                    page.revision,
                    vec![],
                    vec![call(ACTION_DELETE, vec![json!(1)])],
                ),
                &Viewer::anonymous(),
            )
            .await
            .unwrap();
        assert!(!rendered(&response).contains("First note"));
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
        let page = runtime
            .mount(path, None, Viewer::anonymous())
            .await
            .unwrap();
        let response = runtime
            .handle(
                message(
                    &page,
                    "hidden-delete",
                    page.revision,
                    vec![],
                    vec![call(ACTION_DELETE, vec![json!(1)])],
                ),
                &Viewer::anonymous(),
            )
            .await
            .unwrap();
        assert_eq!(response.error, None);
        assert_eq!(notes.titles(), ["First note", "Second note"], "{path}");
    }
}

#[tokio::test]
async fn revoked_access_stops_each_page_before_updates_or_actions() {
    for path in ["/notes", "/notes/create", "/notes/1", "/notes/1/edit"] {
        let notes = Notes::seed();
        let runtime = runtime_for(&notes);
        let page = runtime
            .mount(path, None, Viewer::anonymous())
            .await
            .unwrap();
        notes.set_access(ResourceAccess::none());
        let response = runtime
            .handle(
                message(
                    &page,
                    "revoked",
                    page.revision,
                    vec![update("field:title", json!("forged edit"))],
                    vec![
                        call(ACTION_SAVE, vec![]),
                        call(ACTION_DELETE, vec![json!(1)]),
                    ],
                ),
                &Viewer::anonymous(),
            )
            .await
            .unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"], "{path}");
        let html = rendered(&response);
        assert!(
            html.contains("permission to view or change these records"),
            "{path}: {html}"
        );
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
    let list = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    let html = list.html.__rendered();
    assert!(html.contains("First note"));
    assert!(!html.contains("/notes/create"));
    assert!(!html.contains("/notes/1/edit"));
    assert!(!html.contains(ACTION_DELETE));
    runtime
        .handle(
            message(
                &list,
                "readonly-delete",
                list.revision,
                vec![],
                vec![call(ACTION_DELETE, vec![json!(1)])],
            ),
            &Viewer::anonymous(),
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let view = runtime
        .mount("/notes/1", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(view.html.__rendered().contains("First note"));
    assert!(!view.html.__rendered().contains("/notes/1/edit"));
}

#[tokio::test]
async fn record_permissions_are_distinct_and_rechecked_for_forged_ids() {
    let notes = Notes::seed();
    notes.set_record_access(2, ResourceAccess::none().allow(ResourceOperation::View));
    let runtime = runtime_for(&notes);
    let page = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(page.html.__rendered().contains("/notes/1/edit"));
    assert!(!page.html.__rendered().contains("/notes/2/edit"));
    let denied = runtime
        .handle(
            message(
                &page,
                "other-record",
                page.revision,
                vec![],
                vec![call(ACTION_DELETE, vec![json!(2)])],
            ),
            &Viewer::anonymous(),
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    runtime
        .handle(
            message(
                &page,
                "allowed-record",
                denied.revision,
                vec![],
                vec![call(ACTION_DELETE, vec![json!(1)])],
            ),
            &Viewer::anonymous(),
        )
        .await
        .unwrap();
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
    assert!(page.html.__rendered().contains("/notes/2/edit"));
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
    assert!(page.html.__rendered().contains("/notes/25/edit"));
    assert_eq!(notes.access_peak(), AUTHORIZE_CONCURRENCY);
    assert_eq!(notes.action_peak(), AUTHORIZE_CONCURRENCY);
}

#[tokio::test]
async fn bulk_action_authorizes_selected_records_within_the_concurrency_bound() {
    let notes = Notes::with_rows(12);
    (1..=12).for_each(|id| notes.allow_action("rename_selected", Some(id), true));
    let runtime = runtime_for(&notes);
    let page = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    let keys: Vec<String> = (1..=12).map(|id| id.to_string()).collect();
    let title = modal_field("$resource.action.rename_selected", "title");
    let updates = vec![
        update("field:$table.notes.selected", json!(keys)),
        update(&format!("field:{title}"), json!("Renamed")),
    ];
    let calls = vec![call("$resource.action.rename_selected", Vec::new())];
    let reply = runtime
        .handle(
            message(&page, "bulk", page.revision, updates, calls),
            &Viewer::anonymous(),
        )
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
    let create = runtime
        .mount("/notes/create", None, viewer.clone())
        .await
        .unwrap();
    assert_eq!(notes.drafts(), 1);
    runtime
        .handle(
            message(
                &create,
                "create",
                create.revision,
                vec![update("field:title", json!("Third note"))],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note", "Third note"]);
    let list = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    assert!(list.html.__rendered().contains("Third note"));
    let view = runtime
        .mount("/notes/3", None, viewer.clone())
        .await
        .unwrap();
    assert!(view.html.__rendered().contains("Third note"));
    let edit = runtime
        .mount("/notes/3/edit", None, viewer.clone())
        .await
        .unwrap();
    let changed = runtime
        .handle(
            message(
                &edit,
                "save",
                edit.revision,
                vec![update("field:title", json!("Changed note"))],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(
        notes.titles(),
        ["First note", "Second note", "Changed note"]
    );
    runtime
        .handle(
            message(
                &edit,
                "delete",
                changed.revision,
                vec![],
                vec![call(ACTION_DELETE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let denied = runtime
        .mount(
            "/notes",
            None,
            Viewer::authenticated("member").with_tenant("beta"),
        )
        .await
        .unwrap();
    assert!(!denied.html.__rendered().contains("First note"));
    assert!(denied.html.__rendered().contains("Viewer scope mismatch"));
}
