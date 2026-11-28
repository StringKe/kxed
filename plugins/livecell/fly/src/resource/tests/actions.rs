use super::pages::runtime_for;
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
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.assert_dont_see("$resource.action.rename");
    let reply = page
        .call("$resource.action.rename", [json!("1")])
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
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.assert_see("$resource.action.rename")
        .assert_see("$resource.delete");
    let rejected = page
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert!(rejected.effects.iter().any(|effect| matches!(effect, Effect::Validation { errors } if errors.get(rename_field("1").trim_start_matches("field:")).is_some())));
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let reply = page
        .set(rename_field("1"), "  Updated  ")
        .set(rename_field("2"), "Kept input")
        .set("field:title", "Forged page data")
        .call("$resource.action.rename", [json!("1")])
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
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    for params in [
        vec![json!("99")],
        vec![json!("01")],
        vec![json!(1)],
        vec![json!("1"), json!("2")],
    ] {
        page.set(rename_field("1"), "changed")
            .call("$resource.action.rename", params)
            .await
            .unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"]);
    }
    notes.allow_action("rename", Some(1), false);
    let reply = page
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert!(reply.effects.iter().any(|effect| matches!(effect, Effect::Morph { html, .. } if !html.contains("$resource.action.rename"))));
    assert_eq!(notes.titles(), ["First note", "Second note"]);
}

#[tokio::test]
async fn record_pages_bind_action_ids_and_refresh_data() {
    for path in ["/notes/1", "/notes/1/edit"] {
        let notes = Notes::seed();
        notes.allow_action("rename", Some(1), true);
        notes.allow_action("rename", Some(2), true);
        let runtime = runtime_for(&notes);
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        page.set(rename_field("2"), "forged")
            .call("$resource.action.rename", [json!("2")])
            .await
            .unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"]);
        let accepted = page
            .set(rename_field("1"), "New title")
            .call("$resource.action.rename", [json!("1")])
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
        let mut page = runtime.test(path, viewer).await.unwrap();
        let result = page
            .set(action_field("add_note"), "  Added  ")
            .submit("$resource.action.add_note")
            .await
            .unwrap();
        assert!(result.error.is_none());
        assert_eq!(notes.titles(), ["First note", "Second note", "Added"]);
        page.resend().await.unwrap();
        assert_eq!(notes.titles().len(), 3);
    }
}
