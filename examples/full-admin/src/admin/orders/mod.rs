//! 订单列表：查询区按状态与下单日期筛选，每行有发货、确认收货与取消三个按状态出现的动作，导出全部订单。
//! 订单只经代客下单产生，列表不提供新建与编辑；行链接进入带明细、物流与操作记录的订单详情页。

pub mod detail;

use super::icons;
use super::page::{field, memory_list, memory_search, text, PageCtx};
use crate::shop::orders::{CARRIERS, STATUSES};
use crate::shop::CURRENCY;
use kxed::plugins::livecell::fly::{
    ActionScope, ActionTarget, ExportAction, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError, ResourceOperation, ResourceRoutes,
};
use kxed::plugins::livecell::sdui::{
    BadgeColumn, Color, DateColumn, DateRangeFilter, FilterBar, FilterBuilder, FilterField,
    FilterOption, Infolist, Link, Modal, NumberColumn, NumberEntry, NumberRangeFilter,
    PageLanguage, PreEscaped, RecordPage, RouteSkeleton, Schema, SearchQuery, Section, Select,
    SelectFilter, SelectOption, Surface, Table, TableQuery, TableState, TextColumn, TextEntry,
    TextFilter, TextInput, Textarea, Viewer,
};
use kxed::serde_json::Value;

pub use detail::{detail_path, DETAIL};

const OPERATIONS: &[ResourceOperation] = &[ResourceOperation::List, ResourceOperation::View];

pub fn status_color(status: &str) -> Color {
    match status {
        "pending" => Color::Warning,
        "paid" => Color::Primary,
        "shipped" => Color::Info,
        "completed" => Color::Success,
        _ => Color::Gray,
    }
}

/// 动作名到它要求的订单状态。
fn requires(action: &str) -> &'static [&'static str] {
    match action {
        "ship" => &["paid"],
        "complete" => &["shipped"],
        "cancel" => &["pending", "paid"],
        _ => &[],
    }
}

#[derive(Clone)]
pub struct Orders {
    ctx: PageCtx,
}

impl Orders {
    pub fn new(ctx: PageCtx) -> Self {
        Self { ctx }
    }
}

impl ResourceContract for Orders {
    type Record = Value;
    type Id = i64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/orders")
    }

    fn label() -> String {
        "订单".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::svg("receipt"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        record["number"].as_str().unwrap_or_default().to_owned()
    }

    fn table(state: &TableState) -> Table {
        let status_options = || {
            STATUSES
                .iter()
                .map(|(value, label)| FilterOption::new(*value, *label))
        };
        let builder = FilterBuilder::new()
            .field(
                FilterField::text("number")
                    .label("订单号")
                    .placeholder("输入订单号"),
            )
            .field(
                FilterField::text("customer")
                    .label("客户")
                    .allow_contains()
                    .placeholder("输入客户姓名"),
            )
            .field(
                FilterField::select("status")
                    .label("状态")
                    .options(status_options()),
            )
            .field(FilterField::number("total").label("实付金额"))
            .field(FilterField::date("placed_at").label("下单日期"));
        let bar = FilterBar::new()
            .query()
            .basic(
                TextFilter::make("number")
                    .label("订单号")
                    .placeholder("订单号前缀")
                    .prefix(),
            )
            .basic(
                SelectFilter::make("status")
                    .label("状态")
                    .options(status_options())
                    .multiple(),
            )
            .basic(DateRangeFilter::make("placed_at").label("下单日期"))
            .advanced(
                NumberRangeFilter::make("total")
                    .label("实付金额")
                    .prefix("¥"),
            )
            .builder(builder);
        Table::make(state)
            .searchable()
            .search_placeholder("订单号、客户或收件人")
            .filter_bar(bar)
            .column(
                TextColumn::make("number")
                    .label("订单号")
                    .nowrap()
                    .url(field("detail_url"))
                    .skeleton(RouteSkeleton::Detail),
            )
            .column(TextColumn::make("customer").label("客户"))
            .column(STATUSES.iter().fold(
                BadgeColumn::make("status_label").label("状态"),
                |column, (key, label)| column.color_for(*label, status_color(key)),
            ))
            .column(NumberColumn::make("items").label("件数").align_end())
            .column(
                NumberColumn::make("total")
                    .label("实付")
                    .currency(CURRENCY)
                    .sortable()
                    .align_end()
                    .summarize(),
            )
            .column(
                TextColumn::make("receiver")
                    .label("收件人")
                    .toggleable_hidden(),
            )
            .column(
                DateColumn::make("placed_at")
                    .label("下单时间")
                    .sortable()
                    .viewer_time_zone(),
            )
    }

    fn form() -> Schema {
        Schema::new()
    }

    /// 「查看」与顶栏搜索命中的订单落在这一页：一屏读完收货与付款信息，物流、商品明细和操作记录在完整订单详情里。
    fn detail(record: &Value) -> Schema {
        let summary = Infolist::make(record.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .columns_md(3u8)
            .surface(Surface::Plain)
            .entry(TextEntry::make("number").label("订单号").copyable())
            .entry(TextEntry::make("customer").label("客户"))
            .entry(TextEntry::make("status_label").label("状态").badge())
            .entry(
                NumberEntry::make("total")
                    .label("实付金额")
                    .currency(CURRENCY),
            )
            .entry(NumberEntry::make("items").label("件数"))
            .entry(
                TextEntry::make("placed_at")
                    .label("下单时间")
                    .viewer_time_zone(),
            )
            .entry(TextEntry::make("receiver").label("收件人"))
            .entry(TextEntry::make("phone").label("联系电话"))
            .entry(TextEntry::make("address").label("收货地址"))
            .entry(
                TextEntry::make("carrier")
                    .label("快递公司")
                    .placeholder("未发货"),
            )
            .entry(
                TextEntry::make("tracking_no")
                    .label("运单号")
                    .placeholder("未发货")
                    .copyable(),
            );
        let full = Link::make("查看完整订单详情", field("detail_url"))
            .skeleton(RouteSkeleton::Detail)
            .button();
        Schema::new().component(
            Section::make("订单概览").schema(Schema::new().component(summary).component(full)),
        )
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&i64>,
    ) -> Result<ResourceAccess, ResourceError> {
        self.ctx.access(viewer, OPERATIONS).await
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        let mut rows = self.ctx.shop.order_rows().await?;
        for row in &mut rows {
            let id = row["id"].as_i64().unwrap_or_default();
            row["detail_url"] = Value::String(self.ctx.url(&detail_path(id)));
        }
        memory_list(rows, query, &["number", "customer", "receiver"]).await
    }

    fn has_global_search() -> bool {
        true
    }

    async fn global_search(
        &self,
        _viewer: &Viewer,
        query: &SearchQuery,
    ) -> Result<Option<Vec<Value>>, ResourceError> {
        memory_search(
            self.ctx.shop.order_rows().await?,
            query,
            &["number", "customer", "receiver"],
        )
    }

    async fn find(&self, _viewer: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        let mut order = self
            .ctx
            .shop
            .order(*id)
            .await?
            .ok_or_else(|| ResourceError::not_found("订单不存在"))?;
        order["detail_url"] = Value::String(self.ctx.url(&detail_path(*id)));
        Ok(order)
    }

    fn actions() -> Vec<ResourceAction> {
        let carriers = CARRIERS
            .iter()
            .map(|carrier| SelectOption::new(*carrier, *carrier));
        let ship = Modal::make("ship").heading("发货").schema(
            Schema::new()
                .component(
                    Select::make("carrier")
                        .label("快递公司")
                        .options(carriers)
                        .required(),
                )
                .component(TextInput::make("tracking_no").label("运单号").required()),
        );
        let cancel = Modal::make("cancel")
            .heading("取消订单")
            .description("已付款的订单取消后，扣减的库存会退回。")
            .schema(
                Schema::new().component(
                    Textarea::make("reason")
                        .label("取消原因")
                        .rows(3u16)
                        .required(),
                ),
            );
        vec![
            ExportAction::make(),
            ResourceAction::new("ship", ActionScope::Record)
                .configure(|action| action.label("发货").modal(ship))
                .success_notification("已发货"),
            ResourceAction::new("complete", ActionScope::Record)
                .configure(|action| action.label("确认收货").requires_confirmation())
                .success_notification("订单已完成"),
            ResourceAction::new("cancel", ActionScope::Record)
                .configure(|action| action.label("取消").modal(cancel))
                .success_notification("订单已取消"),
        ]
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&i64>,
    ) -> Result<bool, ResourceError> {
        if !self.ctx.members.admits(viewer).await? {
            return Ok(false);
        }
        let Some(id) = id else {
            return Ok(action == "export");
        };
        let Some(order) = self.ctx.shop.order(*id).await? else {
            return Ok(false);
        };
        Ok(requires(action).contains(&order["status"].as_str().unwrap_or_default()))
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<i64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        let ActionTarget::Record(id) = target else {
            return Err(ResourceError::invalid("请选择一笔订单"));
        };
        let actor = self.ctx.members.actor(viewer).await;
        let shop = &self.ctx.shop;
        match action {
            "ship" => {
                shop.ship(
                    *id,
                    &text(data, "carrier"),
                    &text(data, "tracking_no"),
                    &actor,
                )
                .await
            }
            "complete" => shop.complete(*id, &actor).await,
            "cancel" => shop.cancel(*id, &text(data, "reason"), &actor).await,
            _ => Err(ResourceError::invalid("未知的订单操作")),
        }
    }
}
