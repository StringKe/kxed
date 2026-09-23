use super::pages::{call, message, runtime_for, update};
use super::support::Notes;
use crate::{ActionScope, ResourceAction};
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
        .as_str()
        .contains("Action permissions unavailable"));
    assert!(!mounted.html.as_str().contains("First note"));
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
