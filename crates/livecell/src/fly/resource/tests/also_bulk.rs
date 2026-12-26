//! `also_bulk` 的 Record 动作：批量栏对选中的每一行各调一次同名的单行授权与执行，回执汇总成功与失败。

use super::derived::morphed;
use crate::fly::resource::{
    ActionScope, ActionTarget, ListPage, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError, ResourceRoutes,
};
use crate::sdui::{
    LivecellRuntime, MemoryRecords, RecordPage, RecordSource, Schema, TableQuery, TextInput, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const CLOSE: &str = "$resource.action.close";
const SELECTED: &str = "field:$table.tickets.selected";

/// 每次授权调用的 `(动作名, 行 id)`，批量栏逐行授权时 id 为对应行。
type AuthorizationLog = Arc<Mutex<Vec<(String, Option<u64>)>>>;

#[derive(Clone, Default)]
struct Tickets {
    authorized: AuthorizationLog,
    ran: Arc<Mutex<Vec<String>>>,
}

impl ResourceContract for Tickets {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Ticket".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/tickets")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("close", ActionScope::Record)
                .configure(|action| action.label("Close"))
                .also_bulk(),
        ]
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        action: &str,
        id: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        self.authorized
            .lock()
            .unwrap()
            .push((action.to_owned(), id.copied()));
        Ok(true)
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = (1..=3).map(|id| json!({"id": id, "name": format!("T{id}")}));
        Ok(MemoryRecords::new(rows.collect::<Vec<_>>())
            .load(query)
            .await?)
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "name": format!("T{id}")}))
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(99)
    }

    async fn update(&self, _: &Viewer, _: &u64, _: &Value) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _: &Viewer, _: &u64) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn run_action(
        &self,
        _: &Viewer,
        action: &str,
        target: &ActionTarget<u64>,
        _: &Value,
    ) -> Result<(), ResourceError> {
        let ActionTarget::Record(id) = target else {
            panic!("also_bulk must call run_action once per row, got {target:?}");
        };
        self.ran.lock().unwrap().push(format!("{action}:{id}"));
        if *id == 2 {
            return Err(ResourceError::not_found("Locked"));
        }
        Ok(())
    }
}

#[tokio::test]
async fn also_bulk_runs_the_record_action_once_per_selected_row_and_counts_failures() {
    let tickets = Tickets::default();
    let runtime = LivecellRuntime::default();
    let page_tickets = tickets.clone();
    runtime
        .page(Tickets::routes().index_pattern(), move || {
            ListPage::make(page_tickets.clone())
        })
        .expect("list route");
    let mut page = runtime.test("/tickets", Viewer::anonymous()).await.unwrap();
    tickets.authorized.lock().unwrap().clear();

    let result = page
        .set(SELECTED, json!(["1", "2", "3"]))
        .submit(CLOSE)
        .await
        .unwrap();

    assert!(
        morphed(result, "2 succeeded, 1 failed (2: Locked)"),
        "{result:?}"
    );
    assert_eq!(
        *tickets.ran.lock().unwrap(),
        ["close:1", "close:2", "close:3"]
    );
    let authorized = tickets.authorized.lock().unwrap().clone();
    for id in 1..=3 {
        assert!(
            authorized.contains(&("close".to_owned(), Some(id))),
            "{authorized:?}"
        );
    }
}
