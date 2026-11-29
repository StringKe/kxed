//! 只读详情与仪表盘：一条记录写成 Infolist，同一条记录的汇总画成统计卡与 Apache ECharts 交互图表。

use super::Demo;
use kxed::plugins::livecell::sdui::*;
use kxed::serde_json::json;

const FILE: &str = include_str!("sdui_detail.rs");

pub const DEMOS: &[Demo] = &[
    Demo::view("sdui/infolist", FILE, infolist),
    Demo::view("sdui/dashboard", FILE, dashboard),
    Demo::view("sdui/gauge", FILE, gauge),
];

// demo: sdui/infolist
fn infolist(ctx: RenderCtx<'_>) -> Html {
    let record = json!({
        "id": "ORD-4821",
        "customer": {"name": "Ada Lovelace", "email": "ada@example.com"},
        "note": null,
        "tags": ["加急", "礼品", "易碎", "补货"],
        "total": 1380
    });
    ctx.render(
        Infolist::make(record)
            .entry(TextEntry::make("id").label("订单").copyable())
            .entry(TextEntry::make("customer.name").label("客户"))
            .entry(TextEntry::make("customer.email").label("邮箱").copyable())
            .entry(TextEntry::make("note").label("备注").placeholder("无备注"))
            .entry(ListEntry::make("tags").label("标签").limit(3))
            .entry(NumberEntry::make("total").label("合计").currency("¥")),
    )
}
// end

// demo: sdui/dashboard
fn dashboard(ctx: RenderCtx<'_>) -> Html {
    let days = ["周一", "周二", "周三", "周四", "周五"].map(String::from);
    let revenue = vec![820.0, 940.0, 610.0, 1180.0, 1330.0];
    ctx.render(
        Widgets::make()
            .widget(
                StatWidget::make()
                    .heading("本周")
                    .stat(
                        Stat::number("收入", revenue.iter().sum::<f64>())
                            .currency("¥")
                            .color(Color::Success)
                            .chart(revenue.clone()),
                    )
                    .stat(Stat::number("订单", 64).color(Color::Primary)),
            )
            .widget(
                ChartWidget::make(ChartKind::Bar)
                    .heading("每日收入")
                    .labels(days.clone())
                    .series(ChartSeries::new("收入", revenue.clone()).color(Color::Primary)),
            )
            .widget(
                ChartWidget::make(ChartKind::Line)
                    .heading("趋势")
                    .labels(days)
                    .series(ChartSeries::new("收入", revenue).color(Color::Primary)),
            ),
    )
}
// end

// demo: sdui/gauge
fn gauge(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        GaugeChart::make(68.0)
            .range(0.0, 100.0)
            .unit("%")
            .threshold(0.0, Color::Success)
            .threshold(60.0, Color::Warning)
            .threshold(85.0, Color::Danger),
    )
}
// end
