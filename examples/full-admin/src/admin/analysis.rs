//! 分析页：按近 7、30、90 天统计销售额、订单、客单价与新客户，和紧挨着的前一个同长窗口对比；销售趋势、订单状态分布、分类销售额与热销商品均由订单明细聚合，切换范围时重新查询。

use super::page::{PageCtx, query_param};
use super::workbench::Block;
use crate::shop::orders::status_label;
use crate::shop::stats::{Analysis as Reading, Period, RANGES, range_label};
use crate::shop::{CURRENCY, yuan};
use kxed::plugins::livecell::sdui::{
    ChartKind, ChartSeries, ChartWidget, ClosureCtx, Color, GaugeChart, Grid, Icon, Link,
    NumberColumn, PreEscaped, Record, RecordPage, RenderSink, RenderSsr, ResourcePage,
    RingProgress, RingSection, Schema, SchemaComponent, SchemaComponentExt, SchemaNode,
    SchemaRender, Section, SegmentedControl, SegmentedOption, SliceLabels, Stat, StatTrend,
    StatWidget, Table, TableState, TextColumn, Widget, WidgetChrome, Widgets, render_widget,
};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult, MountCtx, RenderCtx,
};
use kxed::serde_json::{Value, json};
use kxed::view::view;

pub const PATH: &str = "/analysis";
const RANGE_FIELD: &str = "range";

pub struct Analysis {
    ctx: PageCtx,
    days: u32,
    reading: Reading,
    top: TableState,
}

impl Analysis {
    pub fn new(ctx: PageCtx) -> Self {
        Self {
            ctx,
            days: 30,
            reading: Reading::empty(),
            top: TableState::preloaded("top", RecordPage::new([])),
        }
    }

    async fn load(&mut self) -> LiveResult {
        self.reading = self
            .ctx
            .shop
            .analysis(self.days)
            .await
            .map_err(|error| LiveError::unavailable(error.message().to_owned()))?;
        let rows = self.reading.top.iter().enumerate().map(|(index, (name, quantity, amount))| {
            Record::new(index.to_string(), json!({"rank": index + 1, "name": name, "quantity": quantity, "amount": yuan(*amount)}))
        });
        self.top = TableState::preloaded("top", RecordPage::new(rows.collect::<Vec<_>>()));
        Ok(())
    }

    fn compare(&self, current: i64, previous: i64) -> (StatTrend, String) {
        let label = format!("较前 {} 天", self.days);
        if previous == 0 {
            return (StatTrend::Flat, format!("{label}无可比数据"));
        }
        let change = (current - previous) as f64 * 100.0 / previous as f64;
        let trend = if change > 0.5 {
            StatTrend::Up
        } else if change < -0.5 {
            StatTrend::Down
        } else {
            StatTrend::Flat
        };
        (trend, format!("{label} {change:+.1}%"))
    }

    fn stats(&self) -> StatWidget {
        let (now, before): (&Period, &Period) = (&self.reading.current, &self.reading.previous);
        let stat = |stat: Stat, current: i64, previous: i64| {
            let (trend, label) = self.compare(current, previous);
            stat.trend(trend).trend_label(label)
        };
        let before_count = |count: u64| format!("前 {} 天 {count}", self.days);
        let before_amount =
            |cents: i64| format!("前 {} 天 {CURRENCY}{:.2}", self.days, yuan(cents));
        let reading = &self.reading;
        let daily = reading.daily.iter().map(|(_, amount)| yuan(*amount));
        let daily_average = reading
            .daily
            .iter()
            .zip(&reading.daily_orders)
            .map(|((_, amount), orders)| yuan(*amount) / (*orders).max(1) as f64);
        let counts = |values: &[u64]| values.iter().map(|count| *count as f64).collect::<Vec<_>>();
        let handled = now.orders + now.cancelled;
        let cancel_rate = if handled == 0 {
            0.0
        } else {
            now.cancelled as f64 * 100.0 / handled as f64
        };
        StatWidget::make()
            .heading(format!("{}核心指标", range_label(self.days)))
            .stat(stat(
                Stat::number("销售额", yuan(now.sales))
                    .currency(CURRENCY)
                    .area(daily)
                    .footer(before_amount(before.sales)),
                now.sales,
                before.sales,
            ))
            .stat(stat(
                Stat::number("成交订单", now.orders)
                    .bars(counts(&reading.daily_orders))
                    .footer(format!(
                        "取消 {} 单，取消率 {cancel_rate:.1}%",
                        now.cancelled
                    )),
                now.orders as i64,
                before.orders as i64,
            ))
            .stat(stat(
                Stat::number("客单价", yuan(now.average()))
                    .currency(CURRENCY)
                    .area(daily_average)
                    .footer(before_amount(before.average())),
                now.average(),
                before.average(),
            ))
            .stat(stat(
                Stat::number("新客户", now.new_customers)
                    .bars(counts(&reading.daily_customers))
                    .footer(before_count(before.new_customers)),
                now.new_customers as i64,
                before.new_customers as i64,
            ))
    }

    /// 两张图共用一个标题：分节自己是一个部件，图表各是其中一块白面板。
    fn sales(&self) -> Section {
        let reading = &self.reading;
        let trend = ChartWidget::make(ChartKind::Area)
            .heading("每日销售额")
            .description("按下单日期汇总已付款订单的实付金额（元）")
            .labels(reading.daily.iter().map(|(day, _)| day.clone()))
            .series(
                ChartSeries::new(
                    "销售额",
                    reading.daily.iter().map(|(_, amount)| yuan(*amount)),
                )
                .color(Color::Primary),
            )
            .without_legend();
        let categories = ChartWidget::make(ChartKind::Bar)
            .heading("分类销售额")
            .labels(reading.categories.iter().map(|(name, _)| name.clone()))
            .series(
                ChartSeries::new(
                    "销售额",
                    reading.categories.iter().map(|(_, amount)| yuan(*amount)),
                )
                .color(Color::Info),
            )
            .without_legend();
        Section::make("销售走势")
            .icon(Icon::TrendingUp)
            .header_actions(Link::make("查看订单", self.ctx.url("/orders")))
            .columns_md(2)
            .child(trend)
            .child(categories)
    }

    fn charts(&self) -> Vec<Box<dyn kxed::plugins::livecell::sdui::Widget>> {
        let reading = &self.reading;
        let statuses = ChartWidget::make(ChartKind::Doughnut)
            .heading("订单状态分布")
            .slice_labels(SliceLabels::Percent);
        let statuses = reading
            .statuses
            .iter()
            .fold(statuses, |chart, (status, count)| {
                let label = format!("{} {count}", status_label(status));
                chart.series(ChartSeries::new(label, [*count as f64]))
            });
        let count = |status: &str| reading.statuses.get(status).copied().unwrap_or(0) as f64;
        let paid = count("paid") + count("shipped") + count("completed");
        let fulfilled = if paid == 0.0 {
            0.0
        } else {
            (count("shipped") + count("completed")) * 100.0 / paid
        };
        let gauge = GaugeChart::make(fulfilled)
            .range(0.0, 100.0)
            .unit("%")
            .label("已付款订单中已发货的比例")
            .color(Color::Success);
        let total = reading.statuses.values().sum::<u64>().max(1) as f64;
        let ring = RingProgress::make([
            RingSection::new(paid * 100.0 / total, Color::Success, "已付款"),
            RingSection::new(count("pending") * 100.0 / total, Color::Warning, "待付款"),
            RingSection::new(count("cancelled") * 100.0 / total, Color::Gray, "已取消"),
        ])
        .label("支付转化")
        .center(PreEscaped(format!("{:.0}%", paid * 100.0 / total)));
        struct Captioned {
            caption: &'static str,
            body: SchemaNode,
        }
        impl SchemaComponent for Captioned {
            fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
                let caption = self.caption;
                sink.render(view! {
                    <div class="kxed-widget-figure">
                        <p class="kxed-widget-group-label">{caption}</p>
                        {self.body.view_in(ctx)}
                    </div>
                });
            }
        }
        struct GaugeBody(GaugeChart);
        impl SchemaComponent for GaugeBody {
            fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
                self.0.body(ctx, sink);
            }
        }
        let conversion = Grid::make(1u8).columns_sm(2u8).schema(
            Schema::new()
                .component(Captioned {
                    caption: "发货率",
                    body: SchemaNode::component(GaugeBody(gauge)),
                })
                .component(Captioned {
                    caption: "支付转化",
                    body: SchemaNode::component(ring),
                }),
        );
        let conversion = Block::new(
            WidgetChrome::new()
                .heading("履约与支付")
                .description("已付款订单中已发货的比例，与窗口内下单后完成付款的比例"),
            conversion,
        );
        vec![Box::new(statuses), Box::new(conversion)]
    }
}

impl LiveComponent for Analysis {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        let days = query_param(ctx.query(), "days").and_then(|days| days.parse::<u32>().ok());
        self.days = days
            .filter(|days| RANGES.iter().any(|(value, _)| value == days))
            .unwrap_or(30);
        self.load().await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.ctx.admit(ctx.viewer()).await?;
        if event.target != format!("field:{RANGE_FIELD}") {
            return Ok(());
        }
        let value = ctx
            .field_store()
            .get(RANGE_FIELD)
            .cloned()
            .unwrap_or(Value::Null);
        let days = value
            .as_str()
            .and_then(|days| days.parse::<u32>().ok())
            .or_else(|| value.as_u64().map(|days| days as u32));
        if let Some(days) = days.filter(|days| RANGES.iter().any(|(value, _)| value == days)) {
            self.days = days;
            self.load().await?;
        }
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some("分析页".to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn schema_state(&self) -> Value {
        json!({ RANGE_FIELD: self.days.to_string() })
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let range = SegmentedControl::make(RANGE_FIELD)
            .label("统计范围")
            .hidden_label()
            .options(
                RANGES
                    .iter()
                    .map(|(days, label)| SegmentedOption::new(days.to_string(), *label)),
            )
            .live();
        let top = Table::make(&self.top)
            .empty_heading("这段时间没有成交")
            .stacked_on_narrow()
            .column(
                NumberColumn::make("rank")
                    .label("排名")
                    .width("4rem")
                    .hidden_on_narrow(),
            )
            .column(TextColumn::make("name").label("商品").grow())
            .column(NumberColumn::make("quantity").label("销量").align_end())
            .column(
                NumberColumn::make("amount")
                    .label("销售额")
                    .currency(CURRENCY)
                    .align_end(),
            );
        let top = Block::new(
            WidgetChrome::new()
                .heading("热销商品")
                .description("按销售额排序的前 5 名"),
            top,
        );
        let headline = Widgets::make()
            .widget(self.stats().column_span(6u8))
            .widget(self.sales());
        // 宽屏固定两列：同行卡片由栅格拉至等高，热销商品独占一行，间距统一取栅格间距。
        struct WidgetCard(Box<dyn Widget>);
        impl SchemaComponent for WidgetCard {
            fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
                render_widget(&*self.0, ctx, sink);
            }
        }
        let charts_schema = self
            .charts()
            .into_iter()
            .fold(Schema::new(), |schema, chart| {
                schema.component(WidgetCard(chart))
            })
            .component(
                Grid::make(1u8)
                    .column_span_lg(2u16)
                    .schema(Schema::new().component(WidgetCard(Box::new(top)))),
            );
        let charts = Grid::make(1u8).columns_lg(2u8).schema(charts_schema);
        let body = Grid::make(1u8).schema(Schema::new().component(headline).component(charts));
        ResourcePage::make("分析页")
            .subheading(format!(
                "{}，与前一个同长时段对比；只统计已付款及之后状态的订单，切换范围后指标、图表与排行一起重新计算",
                range_label(self.days)
            ))
            .action(Schema::new().component(range))
            .render(ctx, ctx.render(body))
    }
}
