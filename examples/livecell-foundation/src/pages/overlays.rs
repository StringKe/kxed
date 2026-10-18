//! 容器里的浮层：卡片底部的动作菜单、带边框 Infolist 首行的 Tooltip、区域滚动表格的行内菜单
//! 与 Drawer 底部的建议浮层。浏览器回归逐个展开，核对浮层伸出所在容器后四角仍是浮层本身。

use kxed::plugins::livecell::elements::{HtmlH1, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    record_loader, Action, ActionGroup, Autocomplete, AutocompleteOption, Button, Card, Closure,
    ComponentEvent, Drawer, EventCtx, Html, Infolist, LiveComponent, LiveError, LiveResult,
    MemoryRecords, MountCtx, OverlaySize, RecordSource, Records, RenderCtx, Schema, SchemaRender,
    Table, TableEvent, TableQuery, TableState, TextColumn, TextEntry, TextInput,
};
use kxed::serde_json::{json, Value};

const CARRIERS: &[&str] = &["DHL", "FedEx", "UPS", "Royal Mail", "SF Express", "Aramex"];

pub struct OverlaysPage {
    table: TableState,
}

impl Default for OverlaysPage {
    fn default() -> Self {
        let table = TableState::new("shipments", shipments())
            .with_defaults(TableQuery::new().with_per_page(10));
        let capabilities = shipments_table(&table).capabilities();
        Self {
            table: table.declare(capabilities),
        }
    }
}

fn shipments() -> Records {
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

fn shipment_facts() -> Infolist {
    Infolist::make(json!({"reference": "SHP-2041", "carrier": "DHL", "weight": "4.2 kg"}))
        .bordered()
        .entry(
            TextEntry::make("reference")
                .label("Reference")
                .tooltip("Carrier tracking reference"),
        )
        .entry(TextEntry::make("carrier").label("Carrier"))
        .entry(TextEntry::make("weight").label("Weight"))
}

/// 字段总高超过 800px 视口里的面板，面板出现滚动；建议字段排在正文末尾，浮层只能伸出正文区。
fn shipment_drawer() -> Drawer {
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
            schema.component(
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
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.table.handle(&event, ctx).await {
            TableEvent::Reload => {
                self.table.sync_url(ctx);
                Ok(())
            }
            TableEvent::Unchanged => Ok(()),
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
            .child(ctx.render(shipment_facts()))
            .child(ctx.render(shipments_table(&self.table)))
            .child(ctx.render(shipment_drawer()))
            .to_html()
    }
}
