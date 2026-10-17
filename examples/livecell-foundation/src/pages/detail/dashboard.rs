//! 订单仪表盘：统计卡与两种图表都由同一条记录在服务端算好，图形是 inline SVG，
//! 浏览器不参与绘制，也没有轮询定时器。

use kxed::plugins::livecell::sdui::{
    ChartKind, ChartSeries, ChartWidget, Color, Html, Stat, StatWidget, Widgets,
};
use kxed::serde_json::Value;

/// 近七天的营收走势，单位是元。刷新动作把它左移一位，图表因此换一段真实取值。
pub const TREND: [f64; 7] = [820.0, 940.0, 610.0, 1180.0, 1330.0, 1010.0, 1380.0];

pub fn widgets(record: &Value, trend: &[f64]) -> Widgets {
    let amounts = amounts(record);
    let revenue: f64 = amounts.iter().sum();
    let count = amounts.len().max(1) as f64;
    let items: i64 = lines(record)
        .iter()
        .filter_map(|line| line["qty"].as_i64())
        .sum();
    Widgets::make()
        .widget(
            StatWidget::make()
                .heading("Order summary")
                .description("Computed from the record on the server")
                .column_span(2u8)
                .stat(
                    Stat::make("Revenue", format!("$ {revenue:.2}"))
                        .description(format!("{} lines", amounts.len()))
                        .color(Color::Success)
                        .chart(trend.to_vec()),
                )
                .stat(Stat::make("Items", items.to_string()).color(Color::Primary))
                .stat(Stat::make(
                    "Average line",
                    format!("$ {:.2}", revenue / count),
                ))
                .footer(Html::text("Refresh moves the trend window")),
        )
        .widget(
            ChartWidget::make(ChartKind::Bar)
                .heading("Revenue by line")
                .labels(skus(record))
                .series(ChartSeries::new("Amount", amounts).color(Color::Primary)),
        )
        .widget(
            ChartWidget::make(ChartKind::Line)
                .heading("Revenue trend")
                .description("Last seven days")
                .column_span(2u8)
                .labels(["D1", "D2", "D3", "D4", "D5", "D6", "D7"])
                .series(ChartSeries::new("Revenue", trend.to_vec()).color(Color::Primary))
                .series(
                    ChartSeries::new("Target", vec![1000.0; trend.len()]).color(Color::Warning),
                ),
        )
}

fn lines(record: &Value) -> &[Value] {
    record["lines"].as_array().map_or(&[], Vec::as_slice)
}

fn amounts(record: &Value) -> Vec<f64> {
    lines(record)
        .iter()
        .filter_map(|line| line["amount"].as_f64().map(|amount| amount / 100.0))
        .collect()
}

fn skus(record: &Value) -> Vec<String> {
    lines(record)
        .iter()
        .filter_map(|line| line["sku"].as_str().map(str::to_string))
        .collect()
}
