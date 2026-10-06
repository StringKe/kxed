use kxed_livecell_fly::sdui::{
    Infolist, LivecellRuntime, MemoryRecords, RecordSource, ResourcePage, Schema, Table,
    TableState, TextColumn, TextEntry, Viewer,
};
use kxed_livecell_fly::{
    ListPage, RecordTarget, ResourceAccess, ResourceContract, ResourceError, ResourceFuture,
    ResourceOperation, ResourceRoutes, ViewPage,
};
use serde_json::{json, Value};
use std::sync::Arc;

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

    fn access<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _id: Option<&'a u64>,
    ) -> ResourceFuture<'a, ResourceAccess> {
        Box::pin(async {
            Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::View))
        })
    }

    fn records(&self, _viewer: &Viewer) -> Arc<dyn RecordSource> {
        Arc::new(MemoryRecords::new(vec![item()]))
    }

    fn find<'a>(&'a self, _viewer: &'a Viewer, id: &'a u64) -> ResourceFuture<'a, Value> {
        Box::pin(async move {
            if *id == 7 {
                Ok(item())
            } else {
                Err(ResourceError::not_found("No item"))
            }
        })
    }

    fn create<'a>(&'a self, _viewer: &'a Viewer, _data: &'a Value) -> ResourceFuture<'a, u64> {
        Box::pin(async { Err(ResourceError::denied("Read-only catalog")) })
    }

    fn update<'a>(
        &'a self,
        _viewer: &'a Viewer,
        _id: &'a u64,
        _data: &'a Value,
    ) -> ResourceFuture<'a, ()> {
        Box::pin(async { Err(ResourceError::denied("Read-only catalog")) })
    }

    fn delete<'a>(&'a self, _viewer: &'a Viewer, _id: &'a u64) -> ResourceFuture<'a, ()> {
        Box::pin(async { Err(ResourceError::denied("Read-only catalog")) })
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
            ListPage::new(Catalog)
                .page(ResourcePage::new("Catalog").title("Catalog"))
                .record_target(RecordTarget::View)
                .without_row_delete()
        })
        .expect("list route");
    runtime
        .page("/catalog/{id}", || ViewPage::new(Catalog).without_edit())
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
