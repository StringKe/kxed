//! 容器里的浮层：覆盖卡片底部动作菜单、卡片外观 Infolist 首行 Tooltip、区域滚动表格行内菜单、Drawer 内表格工具条与底部建议浮层，以及无标题删除确认与表单对话框。
//! 浏览器回归逐个展开，核对浮层伸出容器后不被裁切，且 lg Drawer 内工具条控件与页面工具条同高。

use kxed::plugins::livecell::sdui::{
    record_loader, Action, ActionGroup, ActionOutcome, ActionSet, Autocomplete, AutocompleteOption,
    Button, Card, Closure, ComponentEvent, DeleteAction, Drawer, EventCtx, FilterOption,
    FiltersLayout, Infolist, LiveComponent, LiveError, LiveResult, MemoryRecords, MountCtx,
    OverlayPlacement, OverlaySize, Popconfirm, RecordSource, RenderCtx, RenderSsr, Schema,
    SchemaRender, Select, SelectFilter, SelectOption, SharedRecordSource, Surface, Table,
    TableEvent, TableQuery, TableState, TextColumn, TextEntry, TextInput,
};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::view::view;

const CARRIERS: &[&str] = &["DHL", "FedEx", "UPS", "Royal Mail", "SF Express", "Aramex"];
const SERVICES: &[(&str, &str)] = &[("express", "Express"), ("economy", "Economy")];

pub struct OverlaysPage {
    table: TableState,
    rates: TableState,
    warehouses: TableState,
    dispatch: ActionSet,
    warehouse_actions: ActionSet,
}

#[derive(Debug, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    #[default]
    Csv,
    Xlsx,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct ExportShipments {
    #[serde(default)]
    #[garde(skip)]
    pub format: ExportFormat,
}

/// 把运单导出排进队列。
#[mutation(name = "shipments.export", public)]
pub(crate) async fn export_shipments(_ctx: &AppCtx, _input: ExportShipments) -> Result<(), AppErr> {
    Ok(())
}

/// 删除待发运的运单 SHP-2041。
#[mutation(name = "shipments.delete", public)]
pub(crate) async fn delete_shipment(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

/// 删除一个仓库节点。
#[mutation(name = "warehouses.delete", public)]
pub(crate) async fn delete_warehouse(_ctx: &AppCtx, _input: Id<u64>) -> Result<(), AppErr> {
    Ok(())
}

impl Default for OverlaysPage {
    fn default() -> Self {
        let warehouses = TableState::new("warehouses", warehouses())
            .with_defaults(TableQuery::new().with_tree("parent_id"));
        let warehouse_capabilities =
            warehouses_table(&warehouses, &warehouse_actions()).capabilities();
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
            dispatch: dispatch_actions(),
            warehouse_actions: warehouse_actions(),
        }
    }
}

/// 行末的删除确认：确认后经 ActionSet 按行 id 调用 `warehouses.delete`。
fn warehouse_actions() -> ActionSet {
    ActionSet::new().row(
        Popconfirm::make("delete_warehouse")
            .variant_default()
            .label("Delete warehouse")
            .placement(OverlayPlacement::Start)
            .run(delete_warehouse)
            .success("Warehouse deleted"),
    )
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
        Action::make("track").variant_default().label("Track"),
        Action::make("relabel")
            .variant_default()
            .label("Print label"),
        Action::make("hold").variant_default().label("Hold"),
    ])
    .variant_default()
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
fn warehouses_table(state: &TableState, actions: &ActionSet) -> Table {
    Table::make(state)
        .caption("Warehouses")
        .column(TextColumn::make("name").fixed_start())
        .column(TextColumn::make("id"))
        .row_actions(actions.row_actions())
        .fixed_actions("max-content")
}

/// 两个都不写标题的对话框：删除预设取缺省确认标题，表单对话框取按钮文字作标题；确认后各调一个 procedure。
fn dispatch_actions() -> ActionSet {
    let export = Action::make("export_shipments")
        .variant_default()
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

fn dispatch_card(actions: &ActionSet) -> Card {
    Card::make()
        .title("Dispatch")
        .schema(Schema::new().view("Shipment SHP-2041 is ready to dispatch."))
        .footer(actions.page_actions())
}

/// 横排时值与标签同在首行，值上的 Tooltip 才会伸出外框上沿，回归据此核对外框不裁切。
fn shipment_facts() -> Infolist {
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
        .footer(
            Schema::new().component(
                Button::make("Save shipment")
                    .variant_default()
                    .action("save_shipment"),
            ),
        )
}

impl LiveComponent for OverlaysPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.read_location(ctx.path(), ctx.query());
        self.table.load().await;
        self.rates.load().await;
        self.warehouses.load().await;
        let procedures = ctx.procedures()?;
        self.warehouse_actions
            .collect(&self.warehouses, procedures)
            .await?;
        self.dispatch.collect(&self.table, procedures).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let dispatched = self.dispatch.handle(&event, ctx, &self.table).await?;
        if dispatched != ActionOutcome::Ignored
            || self
                .warehouse_actions
                .handle(&event, ctx, &self.warehouses)
                .await?
                != ActionOutcome::Ignored
        {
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
            TableEvent::Reload | TableEvent::Unchanged => {
                self.warehouse_actions
                    .collect(&self.warehouses, ctx.procedures()?)
                    .await
            }
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! {
            <section>
                <h1>"Overlays"</h1>
                {(
                    ctx.render(summary_card()),
                    ctx.render(dispatch_card(&self.dispatch)),
                    ctx.render(shipment_facts()),
                    ctx.render(shipments_table(&self.table)),
                    ctx.render(warehouses_table(&self.warehouses, &self.warehouse_actions)),
                    ctx.render(shipment_drawer(&self.rates)),
                )}
            </section>
        }
    }
}
