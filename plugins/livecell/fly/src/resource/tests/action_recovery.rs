use super::pages::{call, message, runtime_for, update};
use super::support::Notes;
use crate::{ActionScope, ResourceAction, ACTION_DELETE, ACTION_SAVE};
use kxed_livecell_sdui::table::TableQuery;
use kxed_livecell_sdui::{modal_field, ClientKind, Effect, Viewer};
use serde_json::json;

struct InspectEdit(crate::EditPage<Notes>);

impl kxed_livecell_sdui::LiveComponent for InspectEdit {
    fn mount<'a>(
        &'a mut self,
        context: &'a mut kxed_livecell_sdui::MountContext<'_>,
    ) -> kxed_livecell_sdui::ComponentFuture<'a> {
        Box::pin(async move {
            self.0.mount(context).await?;
            assert_eq!(self.0.schema_state(), json!({}));
            assert!(self.0.record().is_null());
            Ok(())
        })
    }

    fn event<'a>(
        &'a mut self,
        event: kxed_livecell_sdui::ComponentEvent,
        context: &'a mut kxed_livecell_sdui::EventContext<'_>,
    ) -> kxed_livecell_sdui::ComponentFuture<'a> {
        self.0.event(event, context)
    }

    fn render(&self, context: kxed_livecell_sdui::RenderContext<'_>) -> kxed_livecell_sdui::Html {
        self.0.render(context)
    }
}

#[tokio::test]
async fn action_permission_failure_clears_a_loaded_record_and_form_state() {
    let notes = Notes::seed();
    notes.fail_action_authorization();
    let runtime = kxed_livecell_sdui::LivecellRuntime::default();
    runtime
        .page("/notes/{id}/edit", move || {
            InspectEdit(crate::EditPage::new(notes.clone()))
        })
        .unwrap();
    let mounted = runtime
        .mount("/notes/1/edit", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(mounted
        .html
        .__rendered()
        .contains("Action permissions unavailable"));
    assert!(!mounted.html.__rendered().contains("First note"));
}

#[tokio::test]
async fn recovered_modal_input_can_be_submitted_without_replaying_a_mutation() {
    for path in ["/notes", "/notes/1", "/notes/1/edit"] {
        let notes = Notes::seed();
        notes.allow_action("rename", Some(1), true);
        let viewer = Viewer::anonymous();
        let runtime = runtime_for(&notes);
        runtime.recovery(true);
        let mounted = runtime.mount(path, None, viewer.clone()).await.unwrap();
        let key = ResourceAction::new("rename", ActionScope::Record).key(Some("1"));
        let field = format!("field:{}", modal_field(&key, "title"));
        let mut restore = message(
            &mounted,
            "recover-action",
            mounted.revision,
            vec![update(&field, json!("  Restored title  "))],
            vec![],
        );
        restore.kind = ClientKind::Remount;
        restore.target = path.to_string();
        let restored = runtime
            .remount(restore, &viewer, Some(&mounted.session))
            .await
            .unwrap();
        assert_eq!(restored.restored, 1);
        assert_eq!(notes.titles(), ["First note", "Second note"]);
        assert!(restored.response.effects.iter().any(
            |effect| matches!(effect, Effect::Morph { html, .. } if html.contains("Restored title"))
        ));
        let mut submit = message(
            &mounted,
            "submit-restored",
            restored.response.revision,
            vec![],
            vec![call("$resource.action.rename", vec![json!("1")])],
        );
        submit.page = restored.response.page;
        submit.connection = restored.response.connection.unwrap();
        submit.csrf = restored.response.csrf.unwrap();
        let result = runtime.handle(submit, &viewer).await.unwrap();
        assert!(result.error.is_none());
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
    let mounted = runtime
        .mount("/notes/1", None, viewer.clone())
        .await
        .unwrap();
    let field = format!(
        "field:{}",
        modal_field(
            &ResourceAction::new("rename", ActionScope::Record).key(Some("1")),
            "title"
        )
    );
    let rename = |event: &str, revision: u64, title: &str| {
        message(
            &mounted,
            event,
            revision,
            vec![update(&field, json!(title))],
            vec![call("$resource.action.rename", vec![json!("1")])],
        )
    };
    notes.fail_access_after_action(1);
    let renamed = runtime
        .handle(rename("renamed", mounted.revision, "Renamed"), &viewer)
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["Renamed", "Second note"]);
    let effects = serde_json::to_string(&renamed.effects).unwrap();
    assert!(effects.contains("Permissions unavailable"), "{effects}");
    let again = runtime
        .handle(rename("again", renamed.revision, "Again"), &viewer)
        .await
        .unwrap();
    assert_eq!(again.error, None);
    assert_eq!(notes.titles(), ["Again", "Second note"]);
    assert!(serde_json::to_string(&again.effects)
        .unwrap()
        .contains("Again"));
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
    let mounted = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    notes.vanish(2);
    let key = ResourceAction::new("rename", ActionScope::Record).key(Some("1"));
    let field = format!("field:{}", modal_field(&key, "title"));
    let typed = runtime
        .handle(
            message(
                &mounted,
                "typed",
                mounted.revision,
                vec![update(&field, json!("Kept"))],
                vec![],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(typed.error, None);
    let effects = serde_json::to_string(&typed.effects).unwrap();
    assert!(!effects.contains("Note not found"), "{effects}");
    let renamed = runtime
        .handle(
            message(
                &mounted,
                "renamed",
                typed.revision,
                vec![],
                vec![call("$resource.action.rename", vec![json!("1")])],
            ),
            &viewer,
        )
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
        let mounted = runtime.mount(path, None, viewer.clone()).await.unwrap();
        notes.fail_access(1);
        let blocked = runtime
            .handle(
                message(
                    &mounted,
                    "blocked",
                    mounted.revision,
                    vec![],
                    vec![call(method, params.clone())],
                ),
                &viewer,
            )
            .await
            .unwrap();
        assert_eq!(notes.titles(), ["First note", "Second note"], "{path}");
        let effects = serde_json::to_string(&blocked.effects).unwrap();
        assert!(
            effects.contains("Permissions unavailable"),
            "{path}: {effects}"
        );
        let updates = match method {
            ACTION_SAVE => vec![update("field:title", json!("Retried"))],
            _ => vec![],
        };
        let retried = runtime
            .handle(
                message(
                    &mounted,
                    "retried",
                    blocked.revision,
                    updates,
                    vec![call(method, params)],
                ),
                &viewer,
            )
            .await
            .unwrap();
        assert_eq!(retried.error, None, "{path}");
        assert_eq!(notes.titles(), expected, "{path}");
    }
}

#[tokio::test]
async fn an_invalid_cursor_is_a_table_error_the_page_can_recover_from() {
    let notes = Notes::seed();
    let runtime = kxed_livecell_sdui::LivecellRuntime::default();
    runtime
        .page("/notes", move || {
            crate::ListPage::new(notes.clone()).defaults(TableQuery::default().cursor_pagination())
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes", Some("notes_cursor=forged"), viewer.clone())
        .await
        .unwrap();
    assert!(mounted
        .html
        .__rendered()
        .contains("Invalid cursor for this query"));
    let reset = runtime
        .handle(
            message(
                &mounted,
                "reset-cursor",
                mounted.revision,
                vec![update("field:$table.notes.cursor", json!(""))],
                Vec::new(),
            ),
            &viewer,
        )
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
