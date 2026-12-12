//! 发货台：Panel 里的自定义 SDUI 页面。表格数据来自 `orders.list`，行动作「发货」与批量「取消」是 procedure，按钮只在 `admit_many` 放行的行上出现，点击时服务端再判一次；`orders.feed` 推来变化时重新取数，别人的改动不用刷新就能看到。

mod procedures;

use super::procedures::list_orders;
use super::CURRENCY;
use crate::i18n::MESSAGES;
use kxed::plugins::livecell::sdui::{
    escape_text_into, Action, ActionOutcome, ActionSet, ClosureCtx, Color, ComponentEvent,
    EventCtx, IconColumn, Language, Lazy, LiveComponent, LiveError, LiveResult, MountCtx,
    NumberColumn, PreEscaped, ProcedureRecordsExt, RecordPage, RenderCtx, RenderSink, ResourcePage,
    SchemaRender, StreamItem, StreamSpec, Style, Table, TableEvent, TableState, TextColumn,
};
use kxed::prelude::*;
use kxed::serde_json::json;
pub(super) use procedures::cancel_orders;
use procedures::{order_feed, ship_order};

pub const PATH: &str = "/board";
const FEED: &str = "orders.feed";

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
    orders: TableState,
    actions: ActionSet,
}

impl Board {
    pub fn new() -> Self {
        Self {
            orders: TableState::preloaded("orders", RecordPage::new(Vec::new())),
            actions: actions(&Language::default()),
        }
    }

    async fn reload(&mut self, ctx: &EventCtx<'_>) -> LiveResult {
        self.orders.load().await;
        self.actions.collect(&self.orders, ctx.procedures()?).await
    }
}

fn actions(language: &Language) -> ActionSet {
    ActionSet::new()
        .row(
            Action::make("ship")
                .label(MESSAGES.label("order-ship"))
                .run(ship_order)
                .success(MESSAGES.text(language, "order-shipped-notice")),
        )
        .bulk(
            Action::make("cancel_selected")
                .label(MESSAGES.label("order-cancel-selected"))
                .color(Color::Danger)
                .run(cancel_orders)
                .success(MESSAGES.text(language, "order-cancelled-notice")),
        )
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
        .stacked_on_narrow()
}

impl LiveComponent for Board {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.actions = actions(&ctx.language());
        let orders = TableState::new("orders", ctx.records(list_orders)?);
        let capabilities = table(&orders).capabilities();
        self.orders = orders.declare(capabilities);
        self.orders.load().await;
        self.actions.collect(&self.orders, ctx.procedures()?).await
    }

    fn streams(&self) -> Vec<StreamSpec> {
        vec![StreamSpec::procedure(FEED, order_feed, json!({}))]
    }

    async fn on_stream(&mut self, _item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.reload(ctx).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.actions.handle(&event, ctx, &self.orders).await? {
            ActionOutcome::Ignored => {}
            ActionOutcome::Failed => return Ok(()),
            _ => return self.reload(ctx).await,
        }
        match self.orders.handle(&event, ctx).await {
            TableEvent::Reload => self.actions.collect(&self.orders, ctx.procedures()?).await,
            TableEvent::Unchanged => Ok(()),
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
        }
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let table = table(&self.orders)
            .bulk_actions(self.actions.bulk_actions())
            .row_actions(self.actions.row_actions());
        let heading = MESSAGES.text(&ctx, "order-board");
        ResourcePage::make(&heading)
            .title(&heading)
            .subheading(MESSAGES.text(&ctx, "order-board-description"))
            .render(
                &ctx,
                Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render_ref(&table, sink);
                }),
                sink,
            );
    }
}
