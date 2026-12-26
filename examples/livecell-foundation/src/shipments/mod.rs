//! 发货单 Fly 资源：进程内存储，用来复验 Query 筛选与高级筛选弹窗、宽表横向滚动与固定操作列、可折叠表单 Section、
//! 带页签的详情页与分页子表、带复制键的 infolist。

mod events;
mod filters;
mod form;
mod seed;
#[cfg(test)]
mod tests;

pub use events::ShipmentEvents;

use kxed::plugins::livecell::fly::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceRoutes, resource::EmbeddedRelation,
};
use kxed::plugins::livecell::sdui::{
    BadgeColumn, BooleanEntry, Color, Currency, DateColumn, Infolist, MemoryRecords, MoneyColumn,
    MoneyEntry, NumberColumn, PageLanguage, RecordSource, Schema, SharedRecordSource, Table,
    TableQuery, TableState, TextColumn, TextEntry, Viewer, cell_text, record_loader,
};
use kxed::serde_json::{Value, json};
use seed::{SEEDED, STATUSES};
use std::sync::{Arc, Mutex};

const USD: Currency = Currency::from_static("USD");

/// 匿名访客也能新建，条数设上限，满额淘汰最早的一条。
const MAX_SHIPMENTS: usize = 100;

fn status_color(status: &str) -> Color {
    match status {
        "pending" => Color::Gray,
        "in_transit" => Color::Info,
        "delivered" => Color::Success,
        "delayed" => Color::Warning,
        _ => Color::Danger,
    }
}

fn int(value: Option<&Value>) -> i64 {
    cell_text(value).trim().parse().unwrap_or(0)
}

#[derive(Default)]
struct Data {
    rows: Vec<Value>,
    next_id: u64,
}

#[derive(Clone)]
pub struct Shipments {
    data: Arc<Mutex<Data>>,
    events: Arc<Vec<Value>>,
}

impl Shipments {
    pub fn seed() -> Self {
        Self {
            data: Arc::new(Mutex::new(Data {
                rows: seed::shipments(),
                next_id: SEEDED + 1,
            })),
            events: Arc::new(seed::events()),
        }
    }

    fn data(&self) -> std::sync::MutexGuard<'_, Data> {
        self.data.lock().expect("shipments data")
    }
}

/// 表单字段写回记录；数字字段按整数落盘，运费与状态不在表单里，保持原值。
fn apply(row: &mut Value, data: &Value) {
    for key in [
        "reference",
        "customer",
        "destination",
        "carrier",
        "status",
        "notes",
    ] {
        row[key] = json!(cell_text(data.get(key)));
    }
    row["shipped_on"] = match cell_text(data.get("shipped_on")).as_str() {
        "" => Value::Null,
        date => json!(date),
    };
    for key in ["weight_kg", "declared_value"] {
        row[key] = json!(int(data.get(key)));
    }
    row["insured"] = json!(matches!(
        cell_text(data.get("insured")).as_str(),
        "true" | "on" | "1"
    ));
}

impl ResourceContract for Shipments {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/shipments")
    }

    fn label() -> String {
        "Shipment".to_string()
    }

    fn plural_label() -> String {
        "Shipments".to_string()
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("reference"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .searchable()
            .refreshable()
            .search_placeholder("Reference, customer or tracking number")
            .filter_bar(filters::bar())
            .fixed_actions("9rem")
            .sticky_header()
            .column(
                TextColumn::make("reference")
                    .label("Reference")
                    .sortable()
                    .nowrap(),
            )
            .column(
                TextColumn::make("customer")
                    .label("Customer")
                    .min_width("10rem"),
            )
            .column(
                TextColumn::make("destination")
                    .label("Destination")
                    .min_width("16rem")
                    .limit(48),
            )
            .column(TextColumn::make("carrier").label("Carrier").nowrap())
            .column(STATUSES.iter().fold(
                BadgeColumn::make("status").label("Status"),
                |column, (key, label)| column.color_for(*label, status_color(key)),
            ))
            .column(
                MoneyColumn::make("declared_value")
                    .label("Declared value")
                    .currency(USD)
                    .sortable(),
            )
            .column(
                MoneyColumn::make("shipping_cost")
                    .label("Shipping cost")
                    .currency(USD)
                    .sortable(),
            )
            .column(
                NumberColumn::make("weight_kg")
                    .label("Weight (kg)")
                    .align_end(),
            )
            .column(
                DateColumn::make("shipped_on")
                    .label("Shipped on")
                    .sortable(),
            )
            .column(TextColumn::make("signed_by").label("Signed by"))
            .column(TextColumn::make("notes").label("Handling notes").limit(40))
    }

    fn form() -> Schema {
        form::schema()
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .entry(TextEntry::make("reference").label("Reference").copyable())
            .entry(TextEntry::make("customer").label("Customer"))
            .entry(
                TextEntry::make("tracking_no")
                    .label("Tracking number")
                    .copyable(),
            )
            .entry(TextEntry::make("carrier").label("Carrier"))
            .entry(TextEntry::make("status").label("Status").badge())
            .entry(BooleanEntry::make("insured").label("Insured"))
            .entry(
                MoneyEntry::make("declared_value")
                    .label("Declared value")
                    .currency(USD),
            )
            .entry(
                MoneyEntry::make("shipping_cost")
                    .label("Shipping cost")
                    .currency(USD),
            )
            .entry(TextEntry::make("destination").label("Destination"))
            .entry(
                TextEntry::make("signed_by")
                    .label("Signed by")
                    .placeholder("Not signed"),
            )
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn embedded_relations(&self) -> Vec<EmbeddedRelation<u64>> {
        let events = self.events.clone();
        vec![EmbeddedRelation::new(
            "tracking",
            "Tracking events",
            move |shipment| ShipmentEvents {
                shipment,
                rows: events.clone(),
            },
        )]
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _viewer: &Viewer) -> SharedRecordSource {
        let data = self.data.clone();
        record_loader(move |query: TableQuery| {
            let snapshot = data.lock().expect("shipments data").rows.clone();
            async move {
                MemoryRecords::new(snapshot)
                    .searchable(["reference", "customer", "tracking_no"])
                    .load(&query)
                    .await
            }
        })
    }

    async fn find(&self, _viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.data()
            .rows
            .iter()
            .find(|row| Self::record_id(row) == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("Shipment not found"))
    }

    async fn create(&self, _viewer: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let mut store = self.data();
        let id = store.next_id;
        store.next_id += 1;
        let mut row = json!({
            "id": id,
            "tracking_no": format!("TRK{:09}", 480_000_000 + id * 7919),
            "shipping_cost": 0,
            "signed_by": null,
        });
        apply(&mut row, data);
        if store.rows.len() >= MAX_SHIPMENTS {
            store.rows.remove(0);
        }
        store.rows.push(row);
        Ok(id)
    }

    async fn update(&self, _viewer: &Viewer, id: &u64, data: &Value) -> Result<(), ResourceError> {
        let mut store = self.data();
        let row = store
            .rows
            .iter_mut()
            .find(|row| Self::record_id(row) == *id)
            .ok_or_else(|| ResourceError::not_found("Shipment not found"))?;
        apply(row, data);
        Ok(())
    }

    async fn delete(&self, _viewer: &Viewer, id: &u64) -> Result<(), ResourceError> {
        let mut store = self.data();
        let before = store.rows.len();
        store.rows.retain(|row| Self::record_id(row) != *id);
        if store.rows.len() == before {
            return Err(ResourceError::not_found("Shipment not found"));
        }
        Ok(())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("deliver", ActionScope::Record).configure(|action| {
                action
                    .label("Mark delivered")
                    .color(Color::Success)
                    .requires_confirmation()
            }),
        ]
    }

    /// 已签收的发货单不再出现「Mark delivered」。
    async fn authorize_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        id: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        let store = self.data();
        Ok(action == "deliver"
            && store
                .rows
                .iter()
                .any(|row| Some(&Self::record_id(row)) == id && row["status"] != "delivered"))
    }

    async fn run_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
        target: &ActionTarget<u64>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        let ActionTarget::Record(id) = target else {
            return Err(ResourceError::invalid("A single shipment is required"));
        };
        let mut store = self.data();
        let row = store
            .rows
            .iter_mut()
            .find(|row| Self::record_id(row) == *id)
            .ok_or_else(|| ResourceError::not_found("Shipment not found"))?;
        row["status"] = json!("delivered");
        Ok(())
    }
}
