use kxed::plugins::livecell::fly::sdui::{
    cell_text, FilterOption, MemoryRecords, RecordSource, Schema, SelectFilter, Table, TableState,
    TextColumn, TextInput, Viewer,
};
use kxed::plugins::livecell::fly::{
    PanelAccess, PanelFuture, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use kxed::serde_json::{json, Value};
use std::sync::Arc;

pub(super) const ROWS: u64 = 600;
pub(super) const STATUSES: [&str; 3] = ["open", "paid", "refunded"];
pub(super) const SORTABLE: [&str; 3] = ["amount", "customer", "reference"];
pub(super) const TABLE: &str = "orders";
pub(super) const LIST_PATH: &str = "/orders";

/// 管理面的公开演示权限：被测对象是表格事件本身，账户与租户查询不进入每事件成本。
pub(super) struct OpenPanel;

impl PanelAccess for OpenPanel {
    fn allows<'a>(
        &'a self,
        _panel: &'a str,
        _viewer: &'a Viewer,
        _path: &'a str,
    ) -> PanelFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }
}

/// 进程内只读订单表：数据源建一次后共享，每次事件只付排序、筛选、分页与渲染的成本，不付构表的成本。
#[derive(Clone)]
pub(super) struct Orders {
    source: Arc<MemoryRecords>,
}

impl Orders {
    pub(super) fn seed() -> Self {
        let rows = (1..=ROWS).map(|id| {
            json!({
                "id": id,
                "reference": format!("ORD-{id:05}"),
                "customer": format!("Customer {:03}", (id * 37) % 211),
                "status": STATUSES[(id % 3) as usize],
                "amount": (id * 7919) % 100_000,
                "created": format!("2026-{:02}-{:02}", id % 12 + 1, id % 28 + 1),
            })
        });
        Self {
            source: Arc::new(MemoryRecords::new(rows)),
        }
    }
}

impl ResourceContract for Orders {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new(LIST_PATH)
    }

    fn label() -> String {
        "Order".to_string()
    }

    fn plural_label() -> String {
        "Orders".to_string()
    }

    fn record_label(record: &Value) -> String {
        cell_text(record.get("reference"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("reference").label("Reference").sortable())
            .column(TextColumn::make("customer").label("Customer").sortable())
            .column(TextColumn::make("status").label("Status"))
            .column(TextColumn::make("amount").label("Amount").sortable())
            .column(TextColumn::make("created").label("Created"))
            .filter(
                SelectFilter::make("status")
                    .label("Status")
                    .options(STATUSES.map(FilterOption::plain)),
            )
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("customer").label("Customer"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _viewer: &Viewer) -> Arc<dyn RecordSource> {
        self.source.clone()
    }

    async fn find(&self, _viewer: &Viewer, _id: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("read-only benchmark table"))
    }

    async fn create(&self, _viewer: &Viewer, _data: &Value) -> Result<u64, ResourceError> {
        Err(ResourceError::denied("read-only benchmark table"))
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &u64,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Err(ResourceError::denied("read-only benchmark table"))
    }

    async fn delete(&self, _viewer: &Viewer, _id: &u64) -> Result<(), ResourceError> {
        Err(ResourceError::denied("read-only benchmark table"))
    }
}
