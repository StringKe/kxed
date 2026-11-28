//! 乐观锁：编辑页把 mount 时读到的版本带进 `update`，两人先后保存时后到的看到冲突提示且表单保留已填内容。

use crate::resource::ACTION_SAVE;
use crate::{
    EditPage, ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceRoutes,
};
use kxed_livecell_sdui::schema::Schema;
use kxed_livecell_sdui::{LivecellRuntime, TextInput, Viewer};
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
struct Tickets(Arc<Mutex<Ticket>>);

impl Tickets {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Ticket {
            id: 1,
            title: "Original".to_string(),
            version: 0,
            secret: "server-only".to_string(),
        })))
    }

    fn row(&self) -> Ticket {
        self.0.lock().unwrap().clone()
    }

    fn runtime(&self) -> LivecellRuntime {
        let runtime = LivecellRuntime::default();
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
        Schema::new().component(TextInput::make("title").required())
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Ticket, ResourceError> {
        Ok(self.row())
    }

    async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
        let mut row = self.0.lock().unwrap();
        if data["version"] != json!(row.version) {
            return Err(ResourceError::version_conflict());
        }
        row.title = data["title"].as_str().unwrap_or_default().to_string();
        row.version += 1;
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
    assert_eq!(
        (tickets.row().title, tickets.row().version),
        ("First edit".into(), 1)
    );

    second.set("field:title", "Second edit");
    second.call(ACTION_SAVE, []).await.unwrap();
    second.assert_see("changed or deleted by someone else");
    second.assert_see("Second edit");
    assert_eq!(
        (tickets.row().title, tickets.row().version),
        ("First edit".into(), 1)
    );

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
    assert_eq!(
        (tickets.row().title, tickets.row().version),
        ("First again".into(), 2)
    );

    // 第二人刷新（重新 mount）后带上新版本，保存成功。
    let mut refreshed = runtime.test("/tickets/1/edit", viewer).await.unwrap();
    refreshed.set("field:title", "Second after reload");
    refreshed.call(ACTION_SAVE, []).await.unwrap();
    refreshed.assert_no_errors();
    assert_eq!(tickets.row().version, 3);
}

#[test]
fn a_version_conflict_is_a_conflict_with_a_localized_reload_hint() {
    let error = ResourceError::version_conflict();
    assert_eq!(error.kind(), ResourceErrorKind::Conflict);
    let zh = kxed_livecell_sdui::Language::parse("zh-CN").unwrap();
    assert!(error.localized_message(&zh).contains("刷新页面后再保存"));
}
