//! 订单详情：基本信息、商品明细表、物流时间线与操作记录。发货在抽屉里填快递与运单号，确认收货经气泡确认，取消订单收在「更多操作」菜单里并要求填写原因；动作按当前状态出现。

mod sections;

use super::status_color;
use crate::admin::page::{text, PageCtx};
use crate::shop::CURRENCY;
use kxed::plugins::livecell::sdui::{
    Badge, Drawer, DrawerToggle, FormState, Grid, NumberColumn, Record, RecordPage, ResourcePage,
    Schema, SchemaRender, Section, Table, TableState, TextColumn,
};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, Lazy, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx,
    RenderSink,
};
use kxed::serde_json::Value;

pub const DETAIL: &str = "/orders/{id}/detail";
pub(super) const SHIP: &str = "ship";
pub(super) const CANCEL: &str = "cancel";

pub fn detail_path(id: i64) -> String {
    format!("/orders/{id}/detail")
}

pub struct OrderDetail {
    ctx: PageCtx,
    id: i64,
    pub(super) order: Value,
    lines: TableState,
    form: FormState,
}

impl OrderDetail {
    pub fn new(ctx: PageCtx) -> Self {
        Self {
            ctx,
            id: 0,
            order: Value::Null,
            lines: TableState::preloaded("lines", RecordPage::new([])),
            form: FormState::new(),
        }
    }

    pub(super) fn status(&self) -> &str {
        self.order["status"].as_str().unwrap_or_default()
    }

    async fn reload(&mut self) -> LiveResult {
        let order = self
            .ctx
            .shop
            .order(self.id)
            .await
            .map_err(|error| LiveError::unavailable(error.message().to_owned()))?;
        self.order = order.ok_or_else(|| LiveError::not_found("订单不存在"))?;
        let lines = self.order["lines"].as_array().cloned().unwrap_or_default();
        let records = lines
            .into_iter()
            .map(|line| Record::new(line["id"].to_string(), line));
        self.lines = TableState::preloaded("lines", RecordPage::new(records));
        Ok(())
    }
}

impl LiveComponent for OrderDetail {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        self.id = ctx
            .param("id")
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| LiveError::not_found("订单不存在"))?;
        self.reload().await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        if DrawerToggle::from_event(&event).is_some()
            || self.form.apply(&event)
            || event.target.starts_with("field:")
        {
            return Ok(());
        }
        let actor = self.ctx.members.actor(ctx.viewer()).await;
        let data = self.form.current(ctx.fields());
        let shop = self.ctx.shop.clone();
        let outcome = match event.target.as_str() {
            "open_cancel" => {
                Drawer::open_in(ctx, CANCEL);
                return Ok(());
            }
            SHIP => shop
                .ship(
                    self.id,
                    &text(&data, "carrier"),
                    &text(&data, "tracking_no"),
                    &actor,
                )
                .await
                .map(|()| "已发货"),
            "complete" => shop.complete(self.id, &actor).await.map(|()| "订单已完成"),
            CANCEL => shop
                .cancel(self.id, &text(&data, "reason"), &actor)
                .await
                .map(|()| "订单已取消"),
            target => return Err(LiveError::not_found(format!("unknown event {target}"))),
        };
        match outcome {
            Ok(notice) => {
                Drawer::close_in(ctx, SHIP);
                Drawer::close_in(ctx, CANCEL);
                ctx.notify("success", notice);
                self.reload().await
            }
            Err(error) => match error.field() {
                Some(field) => {
                    ctx.add_error(field.to_owned(), error.message().to_owned());
                    Ok(())
                }
                None => {
                    ctx.notify("danger", error.message().to_owned());
                    Ok(())
                }
            },
        }
    }

    fn title(&self) -> Option<String> {
        Some(format!("订单 {}", text(&self.order, "number")))
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let status = Badge::make(text(&self.order, "status_label"))
            .color(status_color(self.status()));
        let lines = Table::make(&self.lines)
            .stacked_on_narrow()
            .column(TextColumn::make("product_name").label("商品"))
            .column(TextColumn::make("spec").label("规格"))
            .column(
                NumberColumn::make("unit_price")
                    .label("单价")
                    .currency(CURRENCY)
                    .align_end(),
            )
            .column(NumberColumn::make("quantity").label("数量").align_end())
            .column(
                NumberColumn::make("subtotal")
                    .label("小计")
                    .currency(CURRENCY)
                    .align_end(),
            );
        let logistics = Section::make("物流轨迹")
            .schema(Schema::new().component(self.timeline("logistics", "订单还没有发货")));
        let operations = Section::make("操作记录")
            .schema(Schema::new().component(self.timeline("operations", "还没有操作记录")));
        let body = Schema::new()
            .component(Section::make("订单进度").schema(Schema::new().component(self.flow())))
            .component(Section::make("订单信息").schema(Schema::new().component(self.summary())))
            .component(Section::make("商品明细").schema(Schema::new().component(lines)))
            .component(
                Grid::make(1u8)
                    .columns_md(2u8)
                    .schema(Schema::new().component(logistics).component(operations)),
            );
        let actions = self.actions();
        ResourcePage::make(format!("订单 {}", text(&self.order, "number")))
            .status(status)
            .action(actions)
            .render(
                &ctx,
                Lazy::new(|sink: &mut RenderSink<'_>| ctx.render_ref(&body, sink)),
                sink,
            );
    }
}
