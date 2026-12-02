//! 乐观锁：编辑页把 mount 时读到的版本带进 `update`，两人先后保存时后到的看到冲突提示且表单保留已填内容。

use crate::fly::resource::ACTION_SAVE;
use crate::fly::{
    EditPage, ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceRoutes,
};
use crate::sdui::layouts::{Step, Wizard};
use crate::sdui::schema::Schema;
use crate::sdui::{LivecellRuntime, TextInput, Viewer};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Clone, Serialize, Deserialize)]
struct Ticket {
    id: u64,
    title: String,
    version: i64,
    secret: String,
}

#[derive(Clone)]
struct Tickets {
    rows: Arc<Mutex<[Ticket; 2]>>,
    concurrent_title: Arc<Mutex<Option<String>>>,
}

impl Tickets {
    fn new() -> Self {
        let first = Ticket {
            id: 1,
            title: "Original".to_string(),
            version: 0,
            secret: "server-only".to_string(),
        };
        let second = Ticket {
            id: 2,
            title: "Another record".to_string(),
            ..first.clone()
        };
        Self {
            rows: Arc::new(Mutex::new([first, second])),
            concurrent_title: Arc::new(Mutex::new(None)),
        }
    }

    fn row(&self) -> Ticket {
        self.rows.lock().unwrap()[0].clone()
    }

    fn assert_row(&self, title: &str, version: i64) {
        let row = self.row();
        assert_eq!((row.title.as_str(), row.version), (title, version));
    }

    fn runtime(&self) -> LivecellRuntime {
        self.runtime_with_keys(vec![[1; 32]])
    }

    fn runtime_with_keys(&self, keys: Vec<[u8; 32]>) -> LivecellRuntime {
        let runtime = LivecellRuntime::default();
        runtime.set_recovery_keys(keys).unwrap();
        runtime.set_recovery_enabled(true);
        let tickets = self.clone();
        runtime
            .page("/tickets/{id}/edit", move || {
                EditPage::make(tickets.clone())
            })
            .unwrap();
        runtime
    }
}

impl ResourceContract for Tickets {
    type Record = Ticket;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/tickets")
    }

    fn label() -> String {
        "Ticket".to_string()
    }

    fn version_field() -> Option<&'static str> {
        Some("version")
    }

    fn form() -> Schema {
        Schema::new().component(
            Wizard::make("flow").steps([
                Step::make("Title")
                    .schema(Schema::new().component(TextInput::make("title").required())),
                Step::make("Review"),
            ]),
        )
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Ticket, ResourceError> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .find(|row| &row.id == id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("Ticket"))
    }

    async fn update(&self, _: &Viewer, id: &u64, data: &Value) -> Result<(), ResourceError> {
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|row| &row.id == id)
            .ok_or_else(|| ResourceError::not_found("Ticket"))?;
        if data["version"] != json!(row.version) {
            return Err(ResourceError::version_conflict());
        }
        row.title = data["title"].as_str().unwrap_or_default().to_string();
        row.version += 1;
        if let Some(title) = self.concurrent_title.lock().unwrap().take() {
            row.title = title;
            row.version += 1;
        }
        Ok(())
    }
}

#[test]
fn the_default_projection_carries_the_version_but_no_other_column() {
    let record = Tickets::new().row();
    assert_eq!(
        Tickets::record_value(&record),
        json!({"title": "Original", "id": 1, "version": 0})
    );
}

#[tokio::test]
async fn the_second_of_two_editors_sees_a_conflict_and_keeps_the_typed_input() {
    let tickets = Tickets::new();
    let runtime = tickets.runtime();
    let viewer = Viewer::anonymous();
    let mut first = runtime
        .test("/tickets/1/edit", viewer.clone())
        .await
        .unwrap();
    let mut second = runtime
        .test("/tickets/1/edit", viewer.clone())
        .await
        .unwrap();

    first.set("field:title", "First edit");
    first.call(ACTION_SAVE, []).await.unwrap();
    first.assert_no_errors();
    tickets.assert_row("First edit", 1);

    second.set("field:title", "Second edit");
    second.call(ACTION_SAVE, []).await.unwrap();
    second.assert_see("changed or deleted by someone else");
    second.assert_see("Second edit");
    tickets.assert_row("First edit", 1);

    // 冲突后页面持有的基准版本号不变：未刷新再次保存仍返回冲突。
    second.call(ACTION_SAVE, []).await.unwrap();
    second.assert_see("changed or deleted by someone else");
    assert_eq!(tickets.row().title, "First edit");

    // 第一人保存成功后页面已取到新版本，可以继续保存而不与自己冲突。
    first.set("field:title", "First again");
    first.call(ACTION_SAVE, []).await.unwrap();
    first
        .assert_no_errors()
        .assert_dont_see("changed or deleted");
    tickets.assert_row("First again", 2);

    // 第二人刷新（重新 mount）后带上新版本，保存成功。
    let mut refreshed = runtime.test("/tickets/1/edit", viewer).await.unwrap();
    refreshed.set("field:title", "Second after reload");
    refreshed.call(ACTION_SAVE, []).await.unwrap();
    refreshed.assert_no_errors();
    assert_eq!(tickets.row().version, 3);
}

#[tokio::test]
async fn a_remounted_editor_keeps_the_version_its_draft_started_from() {
    let tickets = Tickets::new();
    let original = tickets.runtime();
    let replacement = tickets.runtime();
    let path = "/tickets/1/edit";
    let viewer = Viewer::anonymous();
    let mut offline = original.test(path, viewer.clone()).await.unwrap();
    let mut other = original.test(path, viewer).await.unwrap();

    offline.set("field:title", "Offline draft");
    other.set("field:title", "Already saved");
    other.call(ACTION_SAVE, []).await.unwrap();
    assert_eq!(tickets.row().version, 1);

    let mut remounted = offline.remount_on(&replacement, path).await.unwrap();
    remounted.assert_see("Offline draft");
    remounted.call(ACTION_SAVE, []).await.unwrap();
    remounted
        .assert_see("changed or deleted by someone else")
        .assert_see("Offline draft");
    tickets.assert_row("Already saved", 1);
    remounted.set("field:title", "Retried draft");
    let mut retired_again = remounted.remount_on(&original, path).await.unwrap();
    retired_again.call(ACTION_SAVE, []).await.unwrap();
    retired_again
        .assert_see("changed or deleted by someone else")
        .assert_see("Retried draft");
    assert_eq!(tickets.row().title, "Already saved");
}

#[tokio::test]
async fn a_draft_survives_key_rotation_and_uses_its_new_baseline_after_saving() {
    let tickets = Tickets::new();
    let original = tickets.runtime();
    let replacement = tickets.runtime_with_keys(vec![[2; 32], [1; 32]]);
    let newest = tickets.runtime_with_keys(vec![[2; 32]]);
    let path = "/tickets/1/edit";
    let mut first = original
        .test(path, Viewer::authenticated("editor"))
        .await
        .unwrap();
    first.set("field:title", "Before rotation");

    let mut second = first.remount_on(&replacement, path).await.unwrap();
    second.assert_see("Before rotation");
    second.call(ACTION_SAVE, []).await.unwrap();
    tickets.assert_row("Before rotation", 1);

    second.set("field:title", "Latest draft");
    let mut third = second.remount_on(&newest, path).await.unwrap();
    third.assert_see("Latest draft");
    third.call(ACTION_SAVE, []).await.unwrap();
    tickets.assert_row("Latest draft", 2);
}

#[tokio::test]
async fn remounting_only_wizard_state_loads_the_new_record_and_allows_saving() {
    let tickets = Tickets::new();
    let original = tickets.runtime();
    let replacement = tickets.runtime_with_keys(Vec::new());
    let path = "/tickets/1/edit";
    let viewer = Viewer::anonymous();
    let mut clean = original.test(path, viewer.clone()).await.unwrap();
    clean
        .call(crate::FIELD_NEXT, [json!("flow")])
        .await
        .unwrap();
    clean.assert_see("\"flow\":1");
    let mut other = original.test(path, viewer).await.unwrap();
    other.set("field:title", "Fresh record");
    other.call(ACTION_SAVE, []).await.unwrap();

    clean.set("field:flow", 1);
    clean.set("field:$editor.open", true);
    let mut remounted = clean.remount_on(&replacement, path).await.unwrap();
    assert_eq!(remounted.restored(), 2);
    remounted.assert_dont_see("changed or deleted by someone else");
    remounted.call(ACTION_SAVE, []).await.unwrap();
    remounted.assert_see("data-livecell-click=\"$field.prev\"");
    tickets.assert_row("Fresh record", 2);
    remounted
        .call(crate::FIELD_PREV, [json!("flow")])
        .await
        .unwrap();
    remounted.assert_see("Fresh record");
    remounted.set("field:title", "After reconnect");
    remounted.call(ACTION_SAVE, []).await.unwrap();
    tickets.assert_row("After reconnect", 3);
}

#[tokio::test]
async fn a_concurrent_write_before_refresh_updates_both_the_form_and_its_version() {
    let tickets = Tickets::new();
    let runtime = tickets.runtime();
    let path = "/tickets/1/edit";
    let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
    page.assert_see("data-livecell-key=\"resource-form-0\"");
    *tickets.concurrent_title.lock().unwrap() = Some("Newer concurrent title".into());
    page.set("field:title", "First saved title");
    page.call(ACTION_SAVE, []).await.unwrap();
    page.assert_see("Newer concurrent title")
        .assert_see("data-livecell-key=\"resource-form-1\"")
        .assert_dont_see("First saved title");
    assert_eq!(tickets.row().version, 2);

    page.call(ACTION_SAVE, []).await.unwrap();
    tickets.assert_row("Newer concurrent title", 3);
    page.assert_see("data-livecell-key=\"resource-form-1\"");
}

#[tokio::test]
async fn recovered_drafts_require_a_matching_proof_even_if_the_record_did_not_change() {
    let tickets = Tickets::new();
    let original = tickets.runtime();
    let replacement = tickets.runtime();
    let unconfigured = tickets.runtime_with_keys(Vec::new());
    let rotated_away = tickets.runtime_with_keys(vec![[9; 32]]);
    let path = "/tickets/1/edit";
    let viewer = Viewer::anonymous();

    original.set_recovery_enabled(false);
    let legacy = original.test(path, viewer.clone()).await.unwrap();
    original.set_recovery_enabled(true);
    let mut forged = original.test(path, viewer.clone()).await.unwrap();
    forged.replace_recovery_proof(&"0".repeat(64));
    let untrusted = original.test(path, viewer.clone()).await.unwrap();
    let expired_key = original.test(path, viewer.clone()).await.unwrap();
    let swapped = original.test(path, viewer).await.unwrap();

    for (mut source, target, destination) in [
        (legacy, &replacement, path),
        (forged, &replacement, path),
        (untrusted, &unconfigured, path),
        (expired_key, &rotated_away, path),
        (swapped, &replacement, "/tickets/2/edit"),
    ] {
        source.set("field:title", "Recovered draft");
        let mut page = source.remount_on(target, destination).await.unwrap();
        assert_eq!(page.restored(), 1);
        page.call(ACTION_SAVE, []).await.unwrap();
        page.assert_see("changed or deleted by someone else")
            .assert_see("Recovered draft");
    }
    tickets.assert_row("Original", 0);
    let second = tickets.find(&Viewer::anonymous(), &2).await.unwrap();
    assert_eq!((second.title, second.version), ("Another record".into(), 0));
}

#[test]
fn a_version_conflict_is_a_conflict_with_a_localized_reload_hint() {
    let error = ResourceError::version_conflict();
    assert_eq!(error.kind(), ResourceErrorKind::Conflict);
    let zh = crate::sdui::Language::parse("zh-CN").unwrap();
    assert!(error.localized_message(&zh).contains("刷新页面后再保存"));
}
