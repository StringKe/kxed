use super::pages::runtime_for;
use super::support::Notes;
use crate::fly::{ACTION_DELETE, ACTION_SAVE, ActionScope, ResourceAction};
use crate::sdui::table::TableQuery;
use crate::sdui::{Effect, Viewer, modal_field};
use serde_json::json;

struct InspectEdit(crate::fly::EditPage<Notes>);

impl crate::sdui::LiveComponent for InspectEdit {
    async fn mount(&mut self, ctx: &mut crate::sdui::MountCtx<'_>) -> crate::sdui::LiveResult {
        self.0.mount(ctx).await?;
        assert_eq!(self.0.schema_state(), json!({}));
        assert!(self.0.record().is_null());
        Ok(())
    }

    async fn event(
        &mut self,
        event: crate::sdui::ComponentEvent,
        ctx: &mut crate::sdui::EventCtx<'_>,
    ) -> crate::sdui::LiveResult {
        self.0.event(event, ctx).await
    }

    fn render<'a>(&'a self, ctx: crate::sdui::RenderCtx<'a>) -> impl crate::sdui::RenderSsr + 'a {
        self.0.render(ctx)
    }
}

#[tokio::test]
async fn action_permission_failure_clears_a_loaded_record_and_form_state() {
    let notes = Notes::seed();
    notes.fail_next_action_authorization(crate::fly::ResourceError::denied(
        "Action permissions unavailable",
    ));
    let runtime = crate::sdui::LivecellRuntime::default();
    runtime
        .page("/notes/{id}/edit", move || {
            InspectEdit(crate::fly::EditPage::make(notes.clone()))
        })
        .unwrap();
    let mounted = runtime
        .mount("/notes/1/edit", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(mounted.html.contains("Action permissions unavailable"));
    assert!(!mounted.html.contains("First note"));
}

#[tokio::test]
async fn recovered_modal_input_can_be_submitted_without_replaying_a_mutation() {
    for path in ["/notes", "/notes/1", "/notes/1/edit"] {
        let notes = Notes::seed();
        notes.allow_action("rename", Some(1), true);
        let viewer = Viewer::anonymous();
        let runtime = runtime_for(&notes);
        runtime.set_recovery_enabled(true);
        let mut page = runtime.test(path, viewer).await.unwrap();
        let key = ResourceAction::new("rename", ActionScope::Record).key(Some("1"));
        let field = format!("field:{}", modal_field(&key, "title"));
        let mut restored = page
            .set(&field, "  Restored title  ")
            .remount_on(&runtime, path)
            .await
            .unwrap();
        assert_eq!(restored.restored(), 1);
        assert_eq!(notes.titles(), ["First note", "Second note"]);
        restored.assert_see("Restored title");
        let submitted = restored
            .call("$resource.action.rename", [json!("1")])
            .await
            .unwrap();
        assert!(submitted.error.is_none());
        assert_eq!(notes.titles(), ["Restored title", "Second note"]);
    }
}

/// 动作成功后的重载遇到可重试失败只通知，详情页不固定成错误态，下一个事件照常执行。
#[tokio::test]
async fn a_retryable_reload_failure_after_a_view_action_keeps_the_page_usable() {
    let notes = Notes::seed();
    notes.allow_action("rename", Some(1), true);
    let viewer = Viewer::anonymous();
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes/1", viewer).await.unwrap();
    let field = format!(
        "field:{}",
        modal_field(
            &ResourceAction::new("rename", ActionScope::Record).key(Some("1")),
            "title"
        )
    );
    notes.fail_access_after_action(1);
    let renamed = page
        .set(&field, "Renamed")
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["Renamed", "Second note"]);
    let effects = serde_json::to_string(&renamed.effects).unwrap();
    assert!(effects.contains("Permissions unavailable"), "{effects}");
    let again = page
        .set(&field, "Again")
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert_eq!(again.error, None);
    assert_eq!(notes.titles(), ["Again", "Second note"]);
    assert!(
        serde_json::to_string(&again.effects)
            .unwrap()
            .contains("Again")
    );
}

/// 表格快照里的一行被并发删除后，该行的 NotFound 只收回这一行，其余行的 modal 输入与动作照常可用。
#[tokio::test]
async fn a_row_deleted_behind_the_list_snapshot_only_withholds_that_row() {
    let notes = Notes::seed();
    for id in [1, 2] {
        notes.allow_action("rename", Some(id), true);
    }
    let viewer = Viewer::anonymous();
    let runtime = runtime_for(&notes);
    let mut page = runtime.test("/notes", viewer).await.unwrap();
    notes.vanish(2);
    let key = ResourceAction::new("rename", ActionScope::Record).key(Some("1"));
    let field = format!("field:{}", modal_field(&key, "title"));
    let typed = page.set(field, "Kept").sync().await.unwrap();
    assert_eq!(typed.error, None);
    let effects = serde_json::to_string(&typed.effects).unwrap();
    assert!(!effects.contains("Note not found"), "{effects}");
    let renamed = page
        .call("$resource.action.rename", [json!("1")])
        .await
        .unwrap();
    assert_eq!(renamed.error, None);
    assert_eq!(notes.titles(), ["Kept"]);
}

/// 权限查询暂时失败只拒绝那一次事件，页面不固定成拒绝态，恢复后同一页面照常写入。
#[tokio::test]
async fn a_retryable_access_failure_skips_one_event_and_keeps_the_page_usable() {
    for (path, method, params, expected) in [
        (
            "/notes/2/edit",
            ACTION_SAVE,
            vec![],
            vec!["First note", "Retried"],
        ),
        (
            "/notes/create",
            ACTION_SAVE,
            vec![],
            vec!["First note", "Second note", "Retried"],
        ),
        (
            "/notes",
            ACTION_DELETE,
            vec![json!("1")],
            vec!["Second note"],
        ),
    ] {
        let notes = Notes::seed();
        let viewer = Viewer::anonymous();
        let runtime = runtime_for(&notes);
        let mut page = runtime.test(path, viewer).await.unwrap();
        notes.fail_access(1);
        let blocked = page.call(method, params.clone()).await.unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"], "{path}");
        let effects = serde_json::to_string(&blocked.effects).unwrap();
        assert!(
            effects.contains("Permissions unavailable"),
            "{path}: {effects}"
        );
        if method == ACTION_SAVE {
            page.set("field:title", "Retried");
        }
        let retried = page.call(method, params).await.unwrap();
        assert_eq!(retried.error, None, "{path}");
        assert_eq!(notes.titles(), expected, "{path}");
    }
}

#[tokio::test]
async fn an_invalid_cursor_is_a_table_error_the_page_can_recover_from() {
    let notes = Notes::seed();
    let runtime = crate::sdui::LivecellRuntime::default();
    runtime
        .page("/notes", move || {
            crate::fly::ListPage::make(notes.clone())
                .defaults(TableQuery::default().cursor_pagination())
        })
        .unwrap();
    let mut page = runtime
        .test("/notes?notes_cursor=forged", Viewer::anonymous())
        .await
        .unwrap();
    page.assert_see("The page link no longer applies; go back to the first page");
    let reset = page
        .set("field:$table.notes.cursor", "")
        .sync()
        .await
        .unwrap();
    assert_eq!(reset.error, None);
    let html: String = reset
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .collect();
    assert!(html.contains("First note"), "{html}");
}
