//! 发货台：Panel 里的自定义 SDUI 页面。表格与订单资源页共用同一份 `OperationAction` 声明，
//! 行动作「发货」与批量「取消」均经 `FlyTable::actions` 统一授权投影、弹窗与派发；
//! `orders.feed` 推来变化时重新取数，别人的改动不用刷新就能看到。

mod procedures;

use super::CURRENCY;
use super::procedures::list_orders;
use crate::i18n::MESSAGES;
use kxed::plugins::livecell::Text;
use kxed::plugins::livecell::fly::{FlyTable, OperationAction};
use kxed::plugins::livecell::sdui::{
    ClosureCtx, Color, ComponentEvent, EventCtx, IconColumn, LiveComponent, LiveError, LiveResult,
    MemoryRecords, MountCtx, NumberColumn, PreEscaped, ProcedureRecordsExt, RenderCtx, RenderSsr,
    ResourcePage, SchemaRender, StreamItem, StreamSpec, Style, Table, TableEvent, TableState,
    TextColumn, Variant, escape_text_into,
};
use kxed::prelude::*;
use kxed::serde_json::json;
pub(super) use procedures::cancel_orders;
use procedures::{order_feed, ship_order};

pub const PATH: &str = "/board";
const FEED: &str = "orders.feed";

/// 订单资源页与发货台看板共用的批量取消动作：声明、确认、执行 procedure 与反馈只定义一次。
pub(super) fn cancel_orders_action() -> OperationAction<i64> {
    OperationAction::bulk("cancel_selected")
        .run(cancel_orders)
        .configure(|action| {
            action
                .label(MESSAGES.label("order-cancel-selected"))
                .variant(Variant::Filled)
                .color(Color::Danger)
                .requires_confirmation()
        })
        .success_notification(Text::msg("order-cancelled-notice"))
}

fn ship_order_action() -> OperationAction<i64> {
    OperationAction::record("ship")
        .run(ship_order)
        .configure(|action| action.label(MESSAGES.label("order-ship")))
        .success_notification(Text::msg("order-shipped-notice"))
}

/// 不带订单内容：收到的一方按自己的身份重新取数，推送本身不泄露哪一行变了。
#[event]
#[derive(ToSchema)]
pub struct OrderChanged {
    pub tenant: String,
}

pub(super) fn topic(tenant: &str) -> String {
    format!("orders.{tenant}")
}

/// 写入已经成功，广播尽力投递：没送到时发货台下次取数照样看到，不能让写入因此失败。
pub(super) async fn announce(ctx: &AppCtx, tenant: &str) {
    let changed = OrderChanged {
        tenant: tenant.to_owned(),
    };
    if let Err(error) = ctx.broadcast(&topic(tenant), changed).await {
        kxed::tracing::warn!(%error, "the order change was not announced to the boards");
    }
}

pub struct Board {
    orders: FlyTable,
}

impl Board {
    pub fn new() -> Self {
        Self {
            orders: FlyTable::new("orders", MemoryRecords::new([]), table)
                .without_url_sync()
                .actions(vec![
                    ship_order_action().into(),
                    cancel_orders_action().into(),
                ]),
        }
    }

    async fn reload(&mut self, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.orders.reload(ctx).await.map_err(LiveError::from)
    }
}

fn status(
    key: &'static str,
) -> impl Fn(&ClosureCtx<'_>) -> PreEscaped<String> + Send + Sync + 'static {
    move |ctx| {
        let mut out = String::new();
        escape_text_into(&mut out, &MESSAGES.text(ctx, key));
        PreEscaped(out)
    }
}

fn table(state: &TableState) -> Table {
    Table::make(state)
        .searchable()
        .search_placeholder(MESSAGES.label("order-search-placeholder"))
        .column(
            TextColumn::make("reference")
                .label(MESSAGES.label("order-reference"))
                .sortable()
                .nowrap(),
        )
        .column(TextColumn::make("title").label(MESSAGES.label("order-title")))
        .column(
            NumberColumn::make("amount")
                .label(MESSAGES.label("order-amount"))
                .currency(CURRENCY)
                .sortable(),
        )
        .column(
            IconColumn::make("shipped")
                .label(MESSAGES.label("order-shipping"))
                .boolean(status("order-shipped"), status("order-awaiting")),
        )
        .selectable()
}

impl LiveComponent for Board {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.orders.set_source(ctx.records(list_orders)?);
        self.orders.mount(ctx).await.map_err(LiveError::from)
    }

    fn streams(&self) -> Vec<StreamSpec> {
        vec![StreamSpec::procedure(FEED, order_feed, json!({}))]
    }

    async fn on_stream(&mut self, _item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.reload(ctx).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.orders.handle_event(&event, ctx).await {
            TableEvent::Reload | TableEvent::Unchanged => Ok(()),
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
        }
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let heading = MESSAGES.text(&ctx, "order-board");
        ResourcePage::make(&heading)
            .title(&heading)
            .subheading(MESSAGES.text(&ctx, "order-board-description"))
            .render(ctx, ctx.render(self.orders.table()))
    }
}
