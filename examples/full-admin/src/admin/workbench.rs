//! 工作台：店铺公告、常用入口、待处理、今日数据、库存预警与最新订单。待处理的数字可点，落到已筛好的列表。

use super::orders::status_color;
use super::page::PageCtx;
use super::{icons, place, quick_edit, settings};
use crate::shop::stats::Todo;
use crate::shop::stock::LowStock;
use crate::shop::CURRENCY;
use kxed::plugins::livecell::fly::{
    DashboardContract, DashboardWidget, DashboardWidgets, ResourceError, WidgetData,
};
use kxed::plugins::livecell::sdui::{
    push_style, ClosureCtx, Color, Grid, Link, PageLanguage, PreEscaped, Progress, RenderSink,
    RichTextDoc, RichTextRules, RouteSkeleton, Schema, SchemaComponent, SchemaComponentExt,
    SchemaNode, Stat, Timeline, TimelineItem, Viewer, Widget, WidgetChrome,
};
use kxed::plugins::livecell::style;
use kxed::serde_json::Value;
use kxed::view::view;

pub struct Workbench {
    ctx: PageCtx,
}

impl Workbench {
    pub fn new(ctx: PageCtx) -> Self {
        Self { ctx }
    }
}

impl DashboardContract for Workbench {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "工作台".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::svg("home"))
    }

    fn description(_page: &impl PageLanguage) -> Option<String> {
        Some("今天要处理的订单、库存与店铺公告。数字取自订单与库存表，打开页面时读取。".to_owned())
    }

    fn refresh_label(_page: &impl PageLanguage) -> Option<String> {
        Some("刷新".to_owned())
    }

    /// 五张卡按「三列排 3 加 2、两列排 2 加 2 加 1」的次序放：前四张各占一格，最后一张占两格；每张的正文都编到相近高度，同一行的卡片因此在两列与三列下底边都对齐。
    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new()
            .widget(Pending(self.ctx.clone()))
            .widget(Today(self.ctx.clone()))
            .widget(Notice(self.ctx.clone()))
            .widget(Alerts(self.ctx.clone()))
            .widget(Recent(self.ctx.clone()))
    }
}

/// 自己组装正文的卡片：正文在 `build` 里按已取回的数据声明，渲染时直写共享 `RenderSink`。
pub struct Block {
    chrome: WidgetChrome,
    body: SchemaNode,
}

impl Block {
    pub fn new(chrome: WidgetChrome, body: impl SchemaComponent) -> Self {
        Self {
            chrome,
            body: SchemaNode::component(body),
        }
    }
}

impl Widget for Block {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.body.render(ctx, sink);
    }
}

fn titled(heading: &str, description: &str, body: impl SchemaComponent) -> Block {
    let mut chrome = WidgetChrome::new().heading(heading);
    if !description.is_empty() {
        chrome = chrome.description(description);
    }
    Block::new(chrome, body)
}

fn titled_with(heading: &str, description: &str, more: Link, body: impl SchemaComponent) -> Block {
    let block = titled(heading, description, body);
    Block::new(block.chrome.extra(more), block.body)
}

fn ready<T>(value: T) -> Result<WidgetData<T>, ResourceError> {
    Ok(WidgetData::new(value))
}

struct Notice(PageCtx);

impl DashboardWidget for Notice {
    type Data = String;
    type Widget = Block;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<String>, ResourceError> {
        self.0.require(viewer).await?;
        ready(self.0.shop.settings().await?.notice)
    }

    fn build(&self, notice: Option<&String>) -> Block {
        // 公告没有图片与站内目标，两个地址解析函数都不给地址。
        let unresolved = |_: &str| -> Option<String> { None };
        let notice_html = notice
            .and_then(|notice| kxed::serde_json::from_str::<Value>(notice).ok())
            .and_then(|doc| RichTextDoc::parse(&doc, &RichTextRules::all()).ok())
            .map(|doc| doc.to_html(&unresolved, &unresolved))
            .unwrap_or_default();
        let links = [
            ("代客下单", place::PATH),
            ("新建商品", "/products/create"),
            ("入库出库", "/stock-moves/create"),
            ("上下架与预警", quick_edit::PATH),
        ];
        let schema = links.iter().fold(Schema::new(), |schema, (label, path)| {
            schema.component(
                Link::make(*label, self.0.url(path))
                    .button()
                    .variant_default(),
            )
        });
        struct NoticeBody {
            notice_html: String,
            shortcuts: Schema,
        }
        impl SchemaComponent for NoticeBody {
            fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
                let notice = PreEscaped(self.notice_html.as_str());
                sink.render(view! {
                    <div class="kxed-widget-group board-notice">
                        <p class="kxed-widget-group-label">"公告"</p>
                        {notice}
                    </div>
                    <div class="kxed-widget-group">
                        <p class="kxed-widget-group-label">"常用入口"</p>
                        <div class="kxed-widget-links">
                            {self.shortcuts.view_in(ctx)}
                        </div>
                    </div>
                });
                push_style(sink, style!(file: "assets/board.css"));
            }
        }
        let edit =
            Link::make("修改公告", self.0.url(settings::PATH)).skeleton(RouteSkeleton::TabbedForm);
        titled_with(
            "店铺公告与常用入口",
            "公告在店铺设置里维护",
            edit,
            NoticeBody {
                notice_html,
                shortcuts: schema,
            },
        )
    }
}

fn stat_grid(stats: Vec<Stat>, columns: u8) -> Grid {
    let schema = stats
        .into_iter()
        .fold(Schema::new(), |schema, stat| schema.component(stat));
    Grid::make(columns).schema(schema)
}

struct Pending(PageCtx);

impl DashboardWidget for Pending {
    type Data = Todo;
    type Widget = Block;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Todo>, ResourceError> {
        self.0.require(viewer).await?;
        ready(self.0.shop.todo().await?)
    }

    fn build(&self, todo: Option<&Todo>) -> Block {
        let stats = todo.into_iter().flat_map(|todo| {
            [
                Stat::number("待发货", todo.to_ship)
                    .description("已付款，等待发货")
                    .url(self.0.filtered("/orders", "status", "paid"))
                    .color(Color::Primary),
                Stat::number("待付款", todo.to_pay)
                    .description("超时未付会自动取消")
                    .url(self.0.filtered("/orders", "status", "pending"))
                    .color(Color::Warning),
                Stat::number("已发货", todo.shipped)
                    .description("等待客户确认收货")
                    .url(self.0.filtered("/orders", "status", "shipped"))
                    .color(Color::Info),
                Stat::number("库存预警", todo.low_stock)
                    .description("规格低于预警线")
                    .url(self.0.filtered("/products", "low", "true"))
                    .color(Color::Danger),
            ]
        });
        titled(
            "待处理",
            "点数字进入已筛好的列表",
            stat_grid(stats.collect(), 2),
        )
    }
}

struct Today(PageCtx);

impl DashboardWidget for Today {
    type Data = Todo;
    type Widget = Block;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Todo>, ResourceError> {
        self.0.require(viewer).await?;
        ready(self.0.shop.todo().await?)
    }

    fn build(&self, todo: Option<&Todo>) -> Block {
        let stats = todo.into_iter().flat_map(|todo| {
            [
                Stat::number("今日订单", todo.today_orders).description("含已取消"),
                Stat::number("今日销售额", crate::shop::yuan(todo.today_sales))
                    .currency(CURRENCY)
                    .description("已付款及之后"),
                Stat::number("今日新客户", todo.today_customers).description("今日注册"),
                Stat::number("今日取消", todo.today_cancelled).description("含超时未付"),
            ]
        });
        titled("今日数据", "从零点起累计", stat_grid(stats.collect(), 2))
    }
}

struct Alerts(PageCtx);

impl DashboardWidget for Alerts {
    type Data = Vec<LowStock>;
    type Widget = Block;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Vec<LowStock>>, ResourceError> {
        self.0.require(viewer).await?;
        let rows = self.0.shop.low_stock().await?;
        if rows.is_empty() {
            return Ok(WidgetData::empty());
        }
        ready(rows)
    }

    fn build(&self, rows: Option<&Vec<LowStock>>) -> Block {
        struct AlertItem {
            caption: String,
            link: Link,
            bar: Progress,
        }
        impl SchemaComponent for AlertItem {
            fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
                let caption = self.caption.as_str();
                sink.render(view! {
                    <p>
                        {caption}
                        " "
                        {self.link.view_in(ctx)}
                    </p>
                });
                self.bar.render_schema(ctx, sink);
            }
        }
        let body = rows
            .into_iter()
            .flatten()
            .take(3)
            .fold(Schema::new(), |schema, row| {
                let percent = (row.stock as f64 * 100.0 / row.threshold.max(1) as f64).min(100.0);
                let color = if row.stock == 0 {
                    Color::Danger
                } else {
                    Color::Warning
                };
                let caption = format!(
                    "{} {}（{}）：库存 {} / 预警线 {}",
                    row.product, row.spec, row.code, row.stock, row.threshold
                );
                let bar = Progress::make(percent).label(caption.as_str()).color(color);
                let link = Link::make("入库", self.0.url(&format!("/products/{}", row.product_id)))
                    .skeleton(RouteSkeleton::Detail);
                schema.component(AlertItem { caption, link, bar })
            });
        let more = Link::make("全部预警商品", self.0.filtered("/products", "low", "true"))
            .skeleton(RouteSkeleton::List);
        titled_with(
            "库存预警",
            "库存低于预警线的规格，按库存从少到多",
            more,
            body,
        )
    }
}

struct Recent(PageCtx);

impl DashboardWidget for Recent {
    type Data = Vec<Value>;
    type Widget = Block;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Vec<Value>>, ResourceError> {
        self.0.require(viewer).await?;
        ready(
            self.0
                .shop
                .order_rows()
                .await?
                .into_iter()
                .take(3)
                .collect(),
        )
    }

    fn build(&self, orders: Option<&Vec<Value>>) -> Block {
        let items = orders.into_iter().flatten().map(|order| {
            let number = order["number"].as_str().unwrap_or_default();
            let summary = format!(
                "{} · {} 件 · ¥{:.2}",
                order["customer"].as_str().unwrap_or_default(),
                order["items"],
                order["total"].as_f64().unwrap_or_default()
            );
            TimelineItem::make(summary)
                .title(format!(
                    "{number} {}",
                    order["status_label"].as_str().unwrap_or_default()
                ))
                .datetime(order["placed_at"].as_str().unwrap_or_default())
                .viewer_time_zone()
                .color(status_color(order["status"].as_str().unwrap_or_default()))
        });
        let all = Link::make("全部订单", self.0.url("/orders")).skeleton(RouteSkeleton::List);
        let timeline = Timeline::make().items(items);
        let block = titled_with("最新订单", "", all, timeline);
        Block::new(block.chrome.column_span(2u8), block.body)
    }
}
