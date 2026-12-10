use super::*;
use crate::fly::resource::{ResourceAccess, ResourceError};
use crate::sdui::table::{Record, RecordPage, TableQuery, TableState};
use crate::sdui::{Schema, Table, TextColumn};
use serde_json::json;
use std::sync::Mutex;

struct TzCapturingResource {
    seen_tzs: Arc<Mutex<Vec<String>>>,
}

impl ResourceContract for TzCapturingResource {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Event".into()
    }

    fn plural_label() -> String {
        "Events".into()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/events")
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("id").label("ID"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        _query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        self.seen_tzs
            .lock()
            .unwrap()
            .push(ViewerTimezone::current().as_str().to_owned());
        Ok(RecordPage::new(vec![Record::new("1", json!({"id": 1}))]))
    }

    async fn find(&self, _viewer: &Viewer, _id: &Self::Id) -> Result<Value, ResourceError> {
        Ok(json!({"id": 1}))
    }

    async fn create(&self, _viewer: &Viewer, _data: &Value) -> Result<Self::Id, ResourceError> {
        Ok(1)
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &Self::Id,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _viewer: &Viewer, _id: &Self::Id) -> Result<(), ResourceError> {
        Ok(())
    }
}

#[tokio::test]
async fn export_load_runs_resource_list_inside_export_timezone_scope() {
    let seen_tzs = Arc::new(Mutex::new(Vec::new()));
    let resource = TzCapturingResource {
        seen_tzs: seen_tzs.clone(),
    };
    let tz = ViewerTimezone::new("Asia/Shanghai").unwrap();
    let query = TableQuery::default();
    let page = load(&resource, &Viewer::anonymous(), &query, &tz)
        .await
        .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(seen_tzs.lock().unwrap().as_slice(), &["Asia/Shanghai"]);
}
