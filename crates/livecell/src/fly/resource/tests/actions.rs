use super::pages::runtime_for;
use super::support::Notes;
use crate::fly::{ActionScope, ResourceAction, ResourceError};
use crate::sdui::{Effect, Viewer, modal_field};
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

/// `record` 形如 `rename:1`，即行动作 modal 在页面 store 里的开合键。
fn open_modal(record: &str) -> String {
    let key = format!("$resource.action.{record}");
    format!("field:{}", crate::sdui::actions::modal_open_field(&key))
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
async fn retryable_page_checks_preserve_the_active_modal_on_every_resource_page() {
    for path in ["/notes", "/notes/1", "/notes/1/edit", "/notes/create"] {
        for page_permission in [true, false] {
            let notes = Notes::seed();
            notes.allow_action("add_note", None, true);
            let runtime = runtime_for(&notes);
            let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
            page.set(open_modal("add_note"), true)
                .set(action_field("add_note"), "Still here")
                .sync()
                .await
                .unwrap();
            if page_permission {
                notes.fail_access(1);
            } else {
                notes.fail_next_action_authorization(ResourceError::failed(
                    "Temporarily unavailable",
                ));
            }
            let blocked = page.submit("$resource.action.add_note").await.unwrap();
            assert!(
                blocked
                    .effects
                    .iter()
                    .any(|e| matches!(e, Effect::Validation { .. })),
                "{path} {page_permission}"
            );
            page.assert_has_errors().assert_see("Still here");
            assert_eq!(notes.titles(), ["First note", "Second note"]);
            page.submit("$resource.action.add_note").await.unwrap();
            assert_eq!(
                notes.titles(),
                ["First note", "Second note", "Still here"],
                "{path} {page_permission}"
            );
        }
    }
}

#[tokio::test]
async fn failed_modal_permission_check_keeps_the_draft_and_can_retry() {
    let notes = Notes::seed();
    notes.allow_action("rename", Some(1), true);
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    page.set(open_modal("rename:1"), true)
        .set(rename_field("1"), "Retry once")
        .sync()
        .await
        .unwrap();
    notes.fail_next_action_authorization(ResourceError::failed("Temporarily unavailable"));
    let rejected = page
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert!(
        rejected
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Validation { .. }))
    );
    page.assert_has_errors().assert_see("Retry once");
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    page.call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["Retry once", "Second note"]);

    notes.allow_action("rename", Some(1), false);
    page.set(open_modal("rename:1"), true)
        .set(rename_field("1"), "No permission")
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    page.assert_has_errors().assert_dont_see("No permission");
    assert_eq!(notes.titles(), ["Retry once", "Second note"]);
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
        .set(open_modal("rename:1"), "true")
        .set(open_modal("rename:2"), true)
        .set(rename_field("1"), "  Updated  ")
        .set(rename_field("2"), "Kept input")
        .set("field:title", "Forged page data")
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert!(reply.error.is_none());
    assert_eq!(notes.titles(), ["Updated", "Second note"]);
    assert!(reply.effects.iter().any(|effect| matches!(effect, Effect::Morph { html, .. } if html.contains("value=\"Kept input\""))));
    let name = rename_field("1");
    page.assert_dont_see(&format!("name=\"{}\"", name.trim_start_matches("field:")));
    page.set(open_modal("rename:1"), true)
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    page.assert_has_errors().assert_see("Kept input");
    assert_eq!(notes.titles(), ["Updated", "Second note"]);
}

/// 返回 (弹框里登记了这条错误, 右上角通知里出现了这条错误)。
async fn failed_rename(error: ResourceError) -> (bool, bool) {
    let notes = Notes::seed();
    notes.allow_action("rename", Some(1), true);
    let text = error.message().to_string();
    notes.fail_actions_with(error);
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    let reply = page
        .set(open_modal("rename:1"), "true")
        .set(rename_field("1"), "Attempt")
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note"]);
    let in_modal = reply.effects.iter().any(|effect| {
        matches!(effect, Effect::Validation { errors } if errors.to_string().contains(&text))
    });
    let toasted = reply.effects.iter().any(|effect| {
        matches!(effect, Effect::Morph { target, html } if target == "livecell-notifications" && html.contains(&text))
    });
    page.assert_see("Attempt");
    (in_modal, toasted)
}

#[tokio::test]
async fn a_failed_modal_action_shows_its_error_once_inside_the_modal() {
    for message in ["Cannot change these notes", "Title is taken", "同名备注"] {
        for error in [
            ResourceError::conflict(message),
            ResourceError::validation("title", message),
        ] {
            assert_eq!(failed_rename(error).await, (true, false), "{message}");
        }
    }
}

#[tokio::test]
async fn a_failed_modal_action_still_notifies_when_its_field_is_not_in_the_modal() {
    for field in ["slug", "not_in_schema", "slug.other"] {
        let (_, toasted) = failed_rename(ResourceError::validation(field, "Slug is taken")).await;
        assert!(toasted, "{field}");
    }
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

#[tokio::test]
async fn record_action_modals_compute_options_from_their_own_record() {
    let notes = Notes::seed();
    notes.allow_action("duplicate", Some(1), true);
    notes.allow_action("duplicate", Some(2), true);
    let runtime = runtime_for(&notes);
    let mut list = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    list.set(open_modal("duplicate:1"), true)
        .set(open_modal("duplicate:2"), true)
        .sync()
        .await
        .unwrap();
    list.assert_see("copy of First note")
        .assert_see("copy of Second note");
    for path in ["/notes/2", "/notes/2/edit"] {
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        page.set(open_modal("duplicate:2"), true)
            .sync()
            .await
            .unwrap();
        page.assert_see("copy of Second note")
            .assert_dont_see("copy of First note");
    }
}

async fn check_duplicate_modal(path: &str, id: u64) {
    let notes = Notes::seed();
    notes.allow_action("duplicate", Some(id), true);
    let runtime = runtime_for(&notes);
    let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
    let key = format!("$resource.action.duplicate:{id}");
    let field = format!("field:{}", modal_field(&key, "title"));
    let titles = notes.titles();
    let index = usize::try_from(id - 1).unwrap();
    let own = format!("copy of {}", titles[index]);
    let other = format!("copy of {}", titles[1 - index]);
    for draft in ["Local draft", "另一个标题"] {
        page.set(open_modal(&format!("duplicate:{id}")), true);
        let reply = page.set(&field, draft).sync().await.unwrap();
        assert!(reply.error.is_none(), "{path}, id={id}");
        let html = page.html();
        assert!(
            html.contains(&format!("value=\"{draft}\"")),
            "{path}, id={id}, draft={draft}"
        );
        assert!(
            html.contains(&own),
            "{path}, id={id}, expected={own}, other={}, draft={}, options={}",
            html.contains(&other),
            html.contains(&format!("copy of {draft}")),
            html.matches("copy of ").count(),
        );
        assert!(!html.contains(&other));
        assert!(!html.contains(&format!("copy of {draft}")));
        assert_eq!(notes.titles(), titles);
    }
}

#[tokio::test]
async fn list_modal_options_stay_with_the_row_when_the_local_title_changes() {
    for id in 1..=2 {
        check_duplicate_modal("/notes", id).await;
    }
}

#[tokio::test]
async fn detail_modal_options_stay_with_the_record_when_the_local_title_changes() {
    for id in 1..=2 {
        check_duplicate_modal(&format!("/notes/{id}"), id).await;
    }
}

#[tokio::test]
async fn edit_modal_options_stay_with_the_record_when_the_local_title_changes() {
    for id in 1..=2 {
        check_duplicate_modal(&format!("/notes/{id}/edit"), id).await;
    }
}
