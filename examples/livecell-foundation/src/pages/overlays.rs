//! 容器里的浮层：卡片底部的动作菜单、带边框 Infolist 首行的 Tooltip、区域滚动表格的行内菜单、
//! Drawer 里带搜索与筛选的表格工具条与 Drawer 底部的建议浮层，以及不写标题的删除确认与表单对话框。
//! 浏览器回归逐个展开，核对浮层伸出所在容器后四角仍是浮层本身，lg Drawer 里的工具条控件与页面上的同高。

use kxed::plugins::livecell::elements::{HtmlH1, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    record_loader, Action, ActionGroup, Autocomplete, AutocompleteOption, Button, Card, Closure,
    ComponentEvent, DeleteAction, Drawer, EventCtx, FilterOption, FiltersLayout, Html, Infolist,
    LiveComponent, LiveError, LiveResult, MemoryRecords, MountCtx, OverlayPlacement, OverlaySize,
    Popconfirm, RecordSource, RenderCtx, Schema, SchemaRender, Select, SelectFilter, SelectOption,
    SharedRecordSource, Table, TableEvent, TableQuery, TableState, TextColumn, TextEntry,
    TextInput,
};
use kxed::serde_json::{json, Value};

const CARRIERS: &[&str] = &["DHL", "FedEx", "UPS", "Royal Mail", "SF Express", "Aramex"];
const SERVICES: &[(&str, &str)] = &[("express", "Express"), ("economy", "Economy")];
const EXPORT_SHIPMENTS: &str = "export_shipments";
const DELETE_WAREHOUSE: &str = "delete_warehouse";

pub struct OverlaysPage {
    table: TableState,
    rates: TableState,
    warehouses: TableState,
}

impl Default for OverlaysPage {
    fn default() -> Self {
        let warehouses = TableState::new("warehouses", warehouses())
            .with_defaults(TableQuery::new().with_tree("parent_id"));
        let warehouse_capabilities = warehouses_table(&warehouses).capabilities();
        let table = TableState::new("shipments", shipments())
            .with_defaults(TableQuery::new().with_per_page(10));
        let capabilities = shipments_table(&table).capabilities();
        let rates =
            TableState::new("rates", rates()).with_defaults(TableQuery::new().with_per_page(5));
        let rate_capabilities = rates_table(&rates).capabilities();
        Self {
            table: table.declare(capabilities),
            rates: rates.declare(rate_capabilities),
            warehouses: warehouses.declare(warehouse_capabilities),
        }
    }
}

fn rates() -> SharedRecordSource {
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
fn rates_table(state: &TableState) -> Table {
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

fn shipments() -> SharedRecordSource {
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
fn shipments_table(state: &TableState) -> Table {
    Table::make(state)
        .caption("Shipments")
        .column(TextColumn::make("name"))
        .column(TextColumn::make("carrier"))
        .max_height("10rem")
        .row_actions(Schema::new().component(row_menu()))
}

fn summary_card() -> Card {
    Card::make()
        .title("Pickup")
        .schema(Schema::new().component(TextInput::make("pickup_window").label("Pickup window")))
        .footer(
            Schema::new().component(
                ActionGroup::make([
                    Action::make("confirm_pickup").label("Confirm pickup"),
                    Action::make("reschedule").label("Reschedule"),
                    Action::make("cancel_pickup").label("Cancel pickup"),
                ])
                .label("Pickup actions"),
            ),
        )
}

fn warehouses() -> SharedRecordSource {
    let rows = vec![
        json!({"id": 1, "name": "North hub", "parent_id": null}),
        json!({"id": 2, "name": "South hub", "parent_id": null}),
        json!({"id": 11, "name": "Dock A", "parent_id": 1}),
        json!({"id": 12, "name": "Dock B", "parent_id": 1}),
    ];
    std::sync::Arc::new(MemoryRecords::new(rows)).into()
}

/// 树形表格的节点列固定在行首，删除确认在固定的行尾：展开过的节点格不抬到浮层层级，打开删除确认的格子才抬。
fn warehouses_table(state: &TableState) -> Table {
    Table::make(state)
        .caption("Warehouses")
        .column(TextColumn::make("name").fixed_start())
        .column(TextColumn::make("id"))
        .row_actions([Popconfirm::make(DELETE_WAREHOUSE)
            .label("Delete warehouse")
            .placement(OverlayPlacement::Start)
            .key(Closure::new(|ctx| {
                let id = ctx.get("id").map(Value::to_string).unwrap_or_default();
                format!("{DELETE_WAREHOUSE}-{id}")
            }))])
        .fixed_actions("max-content")
}

/// 两个都不写标题的对话框：删除预设取缺省确认标题，表单对话框取按钮文字作标题。
fn dispatch_card() -> Card {
    let export = Action::make(EXPORT_SHIPMENTS)
        .label("Export shipments")
        .modal_schema(
            Schema::new().component(Select::make("format").label("Format").options([
                SelectOption::new("csv", "CSV"),
                SelectOption::new("xlsx", "Excel"),
            ])),
        );
    Card::make()
        .title("Dispatch")
        .child(Html::text("Shipment SHP-2041 is ready to dispatch."))
        .footer(
            Schema::new()
                .component(export)
                .component(DeleteAction::make()),
        )
}

/// 横排时值与标签同在首行，值上的 Tooltip 才会伸出外框上沿，回归据此核对外框不裁切。
fn shipment_facts() -> Infolist {
    Infolist::make(json!({"reference": "SHP-2041", "carrier": "DHL", "weight": "4.2 kg"}))
        .bordered()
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
fn shipment_drawer(rates: &TableState) -> Drawer {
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
        .footer(Schema::new().component(Button::make("Save shipment").action("save_shipment")))
}

impl LiveComponent for OverlaysPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.read_location(ctx.path(), ctx.query());
        self.table.load().await;
        self.rates.load().await;
        self.warehouses.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let done = match event.target.as_str() {
            EXPORT_SHIPMENTS => Some("Export queued"),
            "delete" => Some("Shipment deleted"),
            DELETE_WAREHOUSE => Some("Warehouse deleted"),
            _ => None,
        };
        if let Some(message) = done {
            ctx.notify("success", message);
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Reload => {
                self.table.sync_url(ctx);
                return Ok(());
            }
            TableEvent::Unchanged => return Ok(()),
            TableEvent::Ignored => {}
        }
        // Drawer 里的表格只在面板内筛选，树形表格只展开节点，查询都不写回地址。
        if !matches!(self.rates.handle(&event, ctx).await, TableEvent::Ignored) {
            return Ok(());
        }
        match self.warehouses.handle(&event, ctx).await {
            TableEvent::Reload | TableEvent::Unchanged => Ok(()),
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Overlays")))
            .child(ctx.render(summary_card()))
            .child(ctx.render(dispatch_card()))
            .child(ctx.render(shipment_facts()))
            .child(ctx.render(shipments_table(&self.table)))
            .child(ctx.render(warehouses_table(&self.warehouses)))
            .child(ctx.render(shipment_drawer(&self.rates)))
            .to_html()
    }
}
