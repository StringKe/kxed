use crate::fly::panel::{Panel, PanelAccess, PanelDefaults};
use crate::fly::resource::{
    ACTION_SAVE, ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourceRoutes,
};
use crate::sdui::table::{Record, RecordPage, TableQuery};
use crate::sdui::{Infolist, LivecellRuntime, Schema, TextEntry, TextInput, Viewer};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const DETAIL_ONLY: &str = "Detail only marker";

#[derive(Clone, Default)]
struct Widgets {
    names: Arc<Mutex<Vec<String>>>,
}

impl ResourceContract for Widgets {
    type Id = usize;
    type Record = Value;

    fn label() -> String {
        String::from("Widget")
    }

    fn plural_label() -> String {
        String::from("Widgets")
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/widgets")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").required())
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .entry(TextEntry::make("name"))
            .entry(TextEntry::make("note").label(DETAIL_ONLY))
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        let writer = ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::Create)
            .allow(ResourceOperation::Update);
        Ok(if viewer.subject() == Some("writer") {
            writer
        } else {
            writer.allow(ResourceOperation::View)
        })
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(Vec::<Record>::new()).with_total(0))
    }

    async fn find(&self, _: &Viewer, id: &usize) -> Result<Value, ResourceError> {
        let names = self.names.lock().unwrap();
        let name = names
            .get(*id)
            .ok_or_else(|| ResourceError::not_found("missing widget"))?;
        Ok(json!({ "name": name, "note": null }))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<usize, ResourceError> {
        let mut names = self.names.lock().unwrap();
        names.push(data["name"].as_str().unwrap_or_default().into());
        Ok(names.len() - 1)
    }

    async fn update(&self, _: &Viewer, id: &usize, data: &Value) -> Result<(), ResourceError> {
        self.names.lock().unwrap()[*id] = data["name"].as_str().unwrap_or_default().into();
        Ok(())
    }
}

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

fn runtime(defaults: PanelDefaults) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .defaults(defaults)
        .resource(Widgets::default())
        .register(&runtime)
        .expect("register panel");
    runtime
}

#[tokio::test]
async fn saving_opens_the_detail_page_with_the_stored_values() {
    let runtime = runtime(PanelDefaults::new().open_view_after_save().empty_text("-"));
    let mut page = runtime
        .test("/admin/widgets/create", Viewer::authenticated("owner"))
        .await
        .expect("mount create");
    page.set("field:name", "First")
        .submit(ACTION_SAVE)
        .await
        .expect("create");
    page.assert_see(DETAIL_ONLY)
        .assert_see("First")
        .assert_see(">-<")
        .assert_dont_see("\u{2014}");

    page.navigate("/admin/widgets/0/edit").await.expect("edit");
    page.assert_see("field:name").assert_dont_see(DETAIL_ONLY);
    page.set("field:name", "Second")
        .submit(ACTION_SAVE)
        .await
        .expect("update");
    page.assert_see(DETAIL_ONLY)
        .assert_see("Second")
        .assert_dont_see("First");
}

#[tokio::test]
async fn writers_without_view_access_stay_on_pages_they_can_open() {
    let runtime = runtime(PanelDefaults::new().open_view_after_save());
    let mut page = runtime
        .test("/admin/widgets/create", Viewer::authenticated("writer"))
        .await
        .expect("mount create");
    page.set("field:name", "First")
        .submit(ACTION_SAVE)
        .await
        .expect("create");
    page.assert_dont_see(DETAIL_ONLY)
        .assert_dont_see("field:name");

    page.navigate("/admin/widgets/0/edit").await.expect("edit");
    page.set("field:name", "Second")
        .submit(ACTION_SAVE)
        .await
        .expect("update");
    page.assert_see("field:name").assert_see("Second");
}

#[tokio::test]
async fn defaults_keep_the_list_and_edit_pages_and_the_dash_placeholder() {
    let runtime = runtime(PanelDefaults::new());
    let mut page = runtime
        .test("/admin/widgets/create", Viewer::authenticated("owner"))
        .await
        .expect("mount create");
    page.set("field:name", "First")
        .submit(ACTION_SAVE)
        .await
        .expect("create");
    page.assert_dont_see(DETAIL_ONLY)
        .assert_dont_see("field:name");

    page.navigate("/admin/widgets/0/edit").await.expect("edit");
    page.set("field:name", "Second")
        .submit(ACTION_SAVE)
        .await
        .expect("update");
    page.assert_see("field:name").assert_dont_see(DETAIL_ONLY);

    page.navigate("/admin/widgets/0").await.expect("view");
    page.assert_see(DETAIL_ONLY).assert_see("\u{2014}");
}
