//! 发货单详情页内嵌的物流事件子表：只读，每页 10 条，第 1 号发货单的 14 条事件用来验收子表分页。

use kxed::plugins::livecell::fly::{
    ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    cell_text, record_loader, MemoryRecords, PageLanguage, RecordSource, Schema,
    SharedRecordSource, Table, TableQuery, TableState, TextColumn, Viewer,
};
use kxed::serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub struct ShipmentEvents {
    pub(super) shipment: u64,
    pub(super) rows: Arc<Vec<Value>>,
}

impl ResourceContract for ShipmentEvents {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/shipment-events")
    }

    fn label() -> String {
        "Tracking event".to_string()
    }

    fn plural_label() -> String {
        "Tracking events".to_string()
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("event"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .column(TextColumn::make("occurred_at").label("Time").nowrap())
            .column(TextColumn::make("event").label("Event"))
            .column(TextColumn::make("location").label("Location"))
            .column(TextColumn::make("detail").label("Detail"))
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_per_page(10)
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::none().allow(ResourceOperation::List))
    }

    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        let shipment = self.shipment;
        let rows: Vec<Value> = self
            .rows
            .iter()
            .filter(|row| row["shipment"] == shipment)
            .cloned()
            .collect();
        record_loader(move |query: TableQuery| {
            let rows = rows.clone();
            async move { MemoryRecords::new(rows).load(&query).await }
        })
    }

    async fn find(&self, _viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.rows
            .iter()
            .find(|row| Self::record_id(row) == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("Event not found"))
    }
}
