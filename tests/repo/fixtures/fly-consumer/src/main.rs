use kxed_livecell::fly::sdui::{
    Infolist, LivecellRuntime, MemoryRecords, ResourcePage, Schema, SharedRecordSource, Table,
    TableState, TextColumn, TextEntry, Viewer,
};
use kxed_livecell::fly::{
    ListPage, RecordTarget, ResourceAccess, ResourceContract, ResourceError, ResourceOperation,
    ResourceRoutes, ViewPage,
};
use serde_json::{json, Value};

struct Catalog;

impl ResourceContract for Catalog {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/catalog")
    }

    fn label() -> String {
        "Catalog".into()
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("title"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().expect("catalog id")
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::View))
    }

    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        SharedRecordSource::new(MemoryRecords::new(vec![item()]))
    }

    async fn find(&self, _viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        if *id == 7 {
            Ok(item())
        } else {
            Err(ResourceError::not_found("No item"))
        }
    }

    async fn create(&self, _viewer: &Viewer, _data: &Value) -> Result<u64, ResourceError> {
        Err(ResourceError::denied("Read-only catalog"))
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &u64,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Err(ResourceError::denied("Read-only catalog"))
    }

    async fn delete(&self, _viewer: &Viewer, _id: &u64) -> Result<(), ResourceError> {
        Err(ResourceError::denied("Read-only catalog"))
    }
}

fn item() -> Value {
    json!({"id": 7, "title": "Published package"})
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/catalog", || {
            ListPage::make(Catalog)
                .page(ResourcePage::make("Catalog").title("Catalog"))
                .record_target(RecordTarget::View)
                .without_row_delete()
        })
        .expect("list route");
    runtime
        .page("/catalog/{id}", || ViewPage::make(Catalog).without_edit())
        .expect("view route");
    let list = runtime
        .mount("/catalog", None, Viewer::anonymous())
        .await
        .expect("list mount");
    assert!(list.html.to_string().contains("Published package"));
    assert!(list.html.to_string().contains("/catalog/7"));
    let view = runtime
        .mount(&Catalog::routes().view("7"), None, Viewer::anonymous())
        .await
        .expect("view mount");
    assert!(view.html.to_string().contains("Published package"));
    assert!(view.assets.file("assets/resource.css").is_some());
    println!("PASS: independent Fly package mounted service-backed list and detail pages");
}
