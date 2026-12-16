use kxed::plugins::livecell::sdui::{
    record_loader, Action, ActionGroup, ActionSet, Autocomplete, AutocompleteOption, Button, Card,
    Closure, DeleteAction, Drawer, FilterOption, FiltersLayout, Infolist, MemoryRecords,
    OverlaySize, RecordSource, Schema, Select, SelectFilter, SelectOption, SharedRecordSource,
    Surface, Table, TableQuery, TableState, TextColumn, TextEntry, TextInput,
};
use kxed::serde_json::{json, Value};

use super::{delete_shipment, export_shipments};

const CARRIERS: &[&str] = &["DHL", "FedEx", "UPS", "Royal Mail", "SF Express", "Aramex"];
const SERVICES: &[(&str, &str)] = &[("express", "Express"), ("economy", "Economy")];

pub(super) fn rates() -> SharedRecordSource {
    record_loader(|query: TableQuery| async move {
        let rows = CARRIERS
            .iter()
            .enumerate()
            .flat_map(|(index, carrier)| {
                SERVICES.iter().map(move |(service, _)| {
                    json!({"id": format!("{index}-{service}"), "carrier": carrier, "service": service})
                })
            })
            .collect::<Vec<Value>>();
        MemoryRecords::new(rows).load(&query).await
    })
}

/// lg Drawer 里的表格工具条：搜索框、筛选面板与列设置要和页面上的工具条同高，不随 Drawer 的宽度档位变。
pub(super) fn rates_table(state: &TableState) -> Table {
    Table::make(state)
        .caption("Carrier rates")
        .column(TextColumn::make("carrier").searchable())
        .column(TextColumn::make("service").toggleable())
        .searchable()
        .search_placeholder("Search carrier")
        .filter(
            SelectFilter::make("service")
                .label("Service")
                .options(
                    SERVICES
                        .iter()
                        .map(|(value, label)| FilterOption::new(*value, *label)),
                )
                .placeholder("Any service"),
        )
        .filters_layout(FiltersLayout::Light)
        .columns_label("Visible columns")
}

pub(super) fn shipments() -> SharedRecordSource {
    record_loader(|query: TableQuery| async move {
        let rows = (1..=10u64)
            .map(|id| {
                json!({
                    "id": id,
                    "name": format!("Shipment {id:02}"),
                    "carrier": CARRIERS[(id as usize) % CARRIERS.len()],
                })
            })
            .collect::<Vec<Value>>();
        MemoryRecords::new(rows).load(&query).await
    })
}

fn row_menu() -> ActionGroup {
    ActionGroup::make([
        Action::make("track").label("Track"),
        Action::make("relabel").label("Print label"),
        Action::make("hold").label("Hold"),
    ])
    .label("Shipment actions")
    .key(Closure::new(|ctx| {
        ctx.get("id").map(Value::to_string).unwrap_or_default()
    }))
}

/// 区域只有三行高，第三行的行内菜单一定越过滚动区的下沿。
pub(super) fn shipments_table(state: &TableState) -> Table {
    Table::make(state)
        .caption("Shipments")
        .column(TextColumn::make("name"))
        .column(TextColumn::make("carrier"))
        .max_height("10rem")
        .row_actions(Schema::new().component(row_menu()))
}

pub(super) fn summary_card() -> Card {
    Card::make()
        .title("Pickup")
        .schema(Schema::new().component(TextInput::make("pickup_window").label("Pickup window")))
        .footer(
            Schema::new().component(
                ActionGroup::make([
                    Action::make("confirm_pickup")
                        .variant_default()
                        .label("Confirm pickup"),
                    Action::make("reschedule")
                        .variant_default()
                        .label("Reschedule"),
                    Action::make("cancel_pickup")
                        .variant_default()
                        .label("Cancel pickup"),
                ])
                .variant_default()
                .label("Pickup actions"),
            ),
        )
}

/// 两个都不写标题的对话框：删除预设取缺省确认标题，表单对话框取按钮文字作标题；确认后各调一个 procedure。
pub(super) fn dispatch_actions() -> ActionSet {
    let export = Action::make("export_shipments")
        .label("Export shipments")
        .modal_schema(
            Schema::new().component(
                Select::make("format")
                    .label("Format")
                    .options([
                        SelectOption::new("csv", "CSV"),
                        SelectOption::new("xlsx", "Excel"),
                    ])
                    .value("csv"),
            ),
        )
        .run(export_shipments)
        .success("Export queued");
    ActionSet::new().page(export).page(
        DeleteAction::make()
            .run(delete_shipment)
            .success("Shipment deleted"),
    )
}

pub(super) fn dispatch_card(actions: &ActionSet) -> Card {
    Card::make()
        .title("Dispatch")
        .schema(Schema::new().view("Shipment SHP-2041 is ready to dispatch."))
        .footer(actions.page_actions())
}

/// 横排时值与标签同在首行，值上的 Tooltip 才会伸出外框上沿，回归据此核对外框不裁切。
pub(super) fn shipment_facts() -> Infolist {
    Infolist::make(json!({"reference": "SHP-2041", "carrier": "DHL", "weight": "4.2 kg"}))
        .surface(Surface::Card)
        .horizontal()
        .entry(
            TextEntry::make("reference")
                .label("Reference")
                .tooltip("Carrier tracking reference"),
        )
        .entry(TextEntry::make("carrier").label("Carrier"))
        .entry(TextEntry::make("weight").label("Weight"))
}

/// 字段总高超过 800px 视口里的面板，面板出现滚动；建议字段排在正文末尾，浮层只能伸出正文区。
pub(super) fn shipment_drawer(rates: &TableState) -> Drawer {
    let mut schema = Schema::new();
    for (name, label) in [
        ("recipient", "Recipient"),
        ("company", "Company"),
        ("street", "Street"),
        ("city", "City"),
        ("postcode", "Postcode"),
        ("country", "Country"),
        ("phone", "Phone"),
        ("email", "Email"),
        ("reference", "Order reference"),
        ("instructions", "Delivery instructions"),
    ] {
        schema = schema.component(TextInput::make(name).label(label));
    }
    Drawer::make("shipment")
        .size(OverlaySize::Lg)
        .heading("Edit shipment")
        .trigger("Edit shipment")
        .schema(
            schema.component(rates_table(rates)).component(
                Autocomplete::make("drawer_carrier")
                    .label("Carrier")
                    .min_chars(0)
                    .limit(4)
                    .suggestions(CARRIERS.iter().map(|name| AutocompleteOption::new(*name))),
            ),
        )
        .footer(
            Schema::new().component(Button::make("Save shipment").action("save_shipment")),
        )
}
