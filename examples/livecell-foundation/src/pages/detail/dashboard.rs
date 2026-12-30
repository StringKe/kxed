//! 订单仪表盘：同一条记录驱动统计卡（含行内 Sparkline）与 Apache ECharts 交互图表。

use kxed::money::Currency;
use kxed::plugins::livecell::sdui::{
    ChartKind, ChartNumberFormat, ChartSeries, ChartWidget, Color, SchemaNode, Stat, StatWidget,
    Widgets,
};
use kxed::serde_json::Value;

pub fn widgets(record: &Value) -> Widgets {
    let usd = ChartNumberFormat::money(Currency::from_static("USD")).major_units();
    let amounts = amounts(record);
    let revenue: f64 = amounts.iter().sum();
    let count = amounts.len().max(1) as f64;
    let items: i64 = lines(record)
        .iter()
        .filter_map(|line| line["qty"].as_i64())
        .sum();
    let (days, trend) = daily_revenue(record);
    let points = trend.len();
    let target = record["daily_target"].as_f64().unwrap_or(0.0);
    Widgets::make()
        .widget(
            StatWidget::make()
                .heading("Order summary")
                .description(format!("Totals of {} order lines", amounts.len()))
                .column_span(2u8)
                .stat(
                    Stat::number("Revenue", revenue)
                        .currency(super::CURRENCY)
                        .description(format!("{} lines", amounts.len()))
                        .color(Color::Success)
                        .chart(trend.clone()),
                )
                .stat(Stat::number("Items", items).color(Color::Primary))
                .stat(Stat::number("Average line", revenue / count).currency(super::CURRENCY))
                .footer(SchemaNode::view("Amounts in USD")),
        )
        .widget(
            ChartWidget::make(ChartKind::Bar)
                .heading("Revenue by line")
                .labels(skus(record))
                .number_format(usd)
                .series(ChartSeries::new("Amount", amounts).color(Color::Primary)),
        )
        .widget(
            ChartWidget::make(ChartKind::Line)
                .heading("Revenue trend")
                .description(format!("Daily revenue, last {points} days"))
                .column_span(2u8)
                .labels(days)
                .number_format(usd)
                .series(ChartSeries::new("Revenue", trend).color(Color::Primary))
                .series(ChartSeries::new("Target", vec![target; points]).color(Color::Warning)),
        )
}

fn lines(record: &Value) -> &[Value] {
    record["lines"].as_array().map_or(&[], Vec::as_slice)
}

fn amounts(record: &Value) -> Vec<f64> {
    lines(record)
        .iter()
        .filter_map(|line| line["amount"].as_f64())
        .collect()
}

/// 记录里按天存的美元营收，拆成横轴标签与取值。
fn daily_revenue(record: &Value) -> (Vec<String>, Vec<f64>) {
    record["daily_revenue"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|day| Some((day["day"].as_str()?.to_string(), day["amount"].as_f64()?)))
        .unzip()
}

fn skus(record: &Value) -> Vec<String> {
    lines(record)
        .iter()
        .filter_map(|line| line["sku"].as_str().map(str::to_string))
        .collect()
}
