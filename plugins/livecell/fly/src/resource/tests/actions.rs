use super::pages::{call, message, runtime_for, update};
use super::support::Notes;
use crate::{ActionScope, ResourceAction};
use kxed_livecell_sdui::{modal_field, Effect, Viewer};
use serde_json::json;

fn rename_field(id: &str) -> String {
    format!(
        "field:{}",
        modal_field(
            &ResourceAction::new("rename", ActionScope::Record).key(Some(id)),
            "title"
        )
    )
}

fn action_field(name: &str) -> String {
    format!(
        "field:{}",
        modal_field(&format!("$resource.action.{name}"), "title")
    )
}

#[tokio::test]
async fn ungranted_custom_actions_are_hidden_and_direct_calls_are_denied() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    assert!(!mounted.html.as_str().contains("$resource.action.rename"));
    let reply = runtime
        .handle(
            message(
                &mounted,
                "denied",
                mounted.revision,
                vec![],
                vec![call("$resource.action.rename", vec![json!("1")])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(reply.error.is_none());
    assert_eq!(notes.titles(), ["First note", "Second note"]);
}

#[tokio::test]
async fn row_action_validates_its_modal_and_preserves_other_action_values() {
    let notes = Notes::seed();
    notes.allow_action("rename", Some(1), true);
    notes.allow_action("rename", Some(2), true);
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    assert!(mounted.html.as_str().contains("$resource.action.rename"));
    assert!(mounted.html.as_str().contains("$resource.delete"));
    let rejected = runtime
        .handle(
            message(
                &mounted,
                "empty",
                mounted.revision,
                vec![],
                vec![call("$resource.action.rename", vec![json!("1")])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(rejected.effects.iter().any(|effect| matches!(effect, Effect::Validation { errors } if errors.get(rename_field("1").trim_start_matches("field:")).is_some())));
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let reply = runtime
        .handle(
            message(
                &mounted,
                "rename",
                rejected.revision,
                vec![
                    update(&rename_field("1"), json!("  Updated  ")),
                    update(&rename_field("2"), json!("Kept input")),
                    update("field:title", json!("Forged page data")),
                ],
                vec![call("$resource.action.rename", vec![json!("1")])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(reply.error.is_none());
    assert_eq!(notes.titles(), ["Updated", "Second note"]);
    assert!(reply.effects.iter().any(|effect| matches!(effect, Effect::Morph { html, .. } if html.contains("value=\"Kept input\""))));
}

#[tokio::test]
async fn record_action_rejects_unlisted_alias_duplicate_and_revoked_ids() {
    let notes = Notes::seed();
    notes.allow_action("rename", Some(1), true);
    notes.allow_action("rename", Some(99), true);
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    let mut revision = mounted.revision;
    for (index, params) in [
        vec![json!("99")],
        vec![json!("01")],
        vec![json!(1)],
        vec![json!("1"), json!("2")],
    ]
    .into_iter()
    .enumerate()
    {
        let reply = runtime
            .handle(
                message(
                    &mounted,
                    &format!("forged-{index}"),
                    revision,
                    vec![update(&rename_field("1"), json!("changed"))],
                    vec![call("$resource.action.rename", params)],
                ),
                &viewer,
            )
            .await
            .unwrap();
        revision = reply.revision;
        assert_eq!(notes.titles(), ["First note", "Second note"]);
    }
    notes.allow_action("rename", Some(1), false);
    let reply = runtime
        .handle(
            message(
                &mounted,
                "revoked",
                revision,
                vec![],
                vec![call("$resource.action.rename", vec![json!("1")])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(reply.effects.iter().any(|effect| matches!(effect, Effect::Morph { html, .. } if !html.contains("$resource.action.rename"))));
    assert_eq!(notes.titles(), ["First note", "Second note"]);
}

#[tokio::test]
async fn bulk_authorizes_every_record_before_service_and_rejects_duplicates() {
    let notes = Notes::seed();
    notes.allow_action("rename_selected", Some(1), true);
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    let selected = update("field:$table.notes.selected", json!(["1", "2"]));
    let form = update(&action_field("rename_selected"), json!("  Renamed  "));
    let rejected = runtime
        .handle(
            message(
                &mounted,
                "bulk-denied",
                mounted.revision,
                vec![selected.clone(), form.clone()],
                vec![call(
                    "$resource.action.rename_selected",
                    vec![json!(["1", "2"])],
                )],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    notes.allow_action("rename_selected", Some(2), true);
    let duplicate = runtime
        .handle(
            message(
                &mounted,
                "bulk-duplicate",
                rejected.revision,
                vec![],
                vec![call(
                    "$resource.action.rename_selected",
                    vec![json!(["1", "1"])],
                )],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let accepted = runtime
        .handle(
            message(
                &mounted,
                "bulk-accepted",
                duplicate.revision,
                vec![selected, form],
                vec![call(
                    "$resource.action.rename_selected",
                    vec![json!(["1", "2"])],
                )],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(accepted.error.is_none());
    assert_eq!(notes.titles(), ["Renamed", "Renamed"]);
    let replay = runtime
        .handle(
            message(
                &mounted,
                "bulk-stale",
                accepted.revision,
                vec![update(&action_field("rename_selected"), json!("Stale"))],
                vec![call(
                    "$resource.action.rename_selected",
                    vec![json!(["1", "2"])],
                )],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert!(replay.error.is_none());
    assert_eq!(notes.titles(), ["Renamed", "Renamed"]);
}

#[tokio::test]
async fn bulk_business_failure_keeps_records_and_modal_input() {
    let notes = Notes::seed();
    for id in [1, 2] {
        notes.allow_action("rename_selected", Some(id), true);
    }
    notes.fail_actions();
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    let response = runtime
        .handle(
            message(
                &mounted,
                "bulk-failure",
                mounted.revision,
                vec![
                    update("field:$table.notes.selected", json!(["1", "2"])),
                    update(&action_field("rename_selected"), json!("Attempt")),
                ],
                vec![call(
                    "$resource.action.rename_selected",
                    vec![json!(["1", "2"])],
                )],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    assert!(response.effects.iter().any(
        |effect| matches!(effect, Effect::Morph { html, .. } if html.contains("value=\"Attempt\""))
    ));
}

#[tokio::test]
async fn record_pages_bind_action_ids_and_refresh_data() {
    for path in ["/notes/1", "/notes/1/edit"] {
        let notes = Notes::seed();
        notes.allow_action("rename", Some(1), true);
        notes.allow_action("rename", Some(2), true);
        let runtime = runtime_for(&notes);
        let viewer = Viewer::anonymous();
        let mounted = runtime.mount(path, None, viewer.clone()).await.unwrap();
        let denied = runtime
            .handle(
                message(
                    &mounted,
                    "wrong-record",
                    mounted.revision,
                    vec![update(&rename_field("2"), json!("forged"))],
                    vec![call("$resource.action.rename", vec![json!("2")])],
                ),
                &viewer,
            )
            .await
            .unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"]);
        let accepted = runtime
            .handle(
                message(
                    &mounted,
                    "correct-record",
                    denied.revision,
                    vec![update(&rename_field("1"), json!("New title"))],
                    vec![call("$resource.action.rename", vec![json!("1")])],
                ),
                &viewer,
            )
            .await
            .unwrap();
        assert!(accepted.error.is_none());
        assert_eq!(notes.titles(), ["New title", "Second note"]);
        assert!(accepted.effects.iter().any(
            |effect| matches!(effect, Effect::Morph { html, .. } if html.contains("New title"))
        ));
    }
}

#[tokio::test]
async fn page_actions_run_with_trusted_viewer_and_same_event_replay_does_not_repeat() {
    for path in ["/notes", "/notes/create", "/notes/1", "/notes/1/edit"] {
        let notes = Notes::seed();
        notes.allow_action("add_note", None, true);
        let viewer = Viewer::authenticated("admin");
        notes.require_viewer(viewer.clone());
        let runtime = runtime_for(&notes);
        let mounted = runtime.mount(path, None, viewer.clone()).await.unwrap();
        let input = message(
            &mounted,
            "add",
            mounted.revision,
            vec![update(&action_field("add_note"), json!("  Added  "))],
            vec![call("$resource.action.add_note", vec![])],
        );
        let result = runtime.handle(input.clone(), &viewer).await.unwrap();
        assert!(result.error.is_none());
        assert_eq!(notes.titles(), ["First note", "Second note", "Added"]);
        let _ = runtime.handle(input, &viewer).await.unwrap();
        assert_eq!(notes.titles().len(), 3);
    }
}
