//! 订单仪表盘：统计卡与两种图表都由同一条记录在服务端算好，图形是 inline SVG，
//! 浏览器不参与绘制，也没有轮询定时器。

use kxed::plugins::livecell::sdui::{
    format_number, ChartKind, ChartSeries, ChartWidget, Color, Html, Stat, StatWidget, Widgets,
};
use kxed::serde_json::Value;

pub fn widgets(record: &Value) -> Widgets {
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
                    Stat::make("Revenue", usd(revenue))
                        .description(format!("{} lines", amounts.len()))
                        .color(Color::Success)
                        .chart(trend.clone()),
                )
                .stat(Stat::make("Items", items.to_string()).color(Color::Primary))
                .stat(Stat::make("Average line", usd(revenue / count)))
                .footer(Html::text("Amounts in USD")),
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
                .description(format!("Daily revenue, last {points} days"))
                .column_span(2u8)
                .labels(days)
                .series(ChartSeries::new("Revenue", trend).color(Color::Primary))
                .series(ChartSeries::new("Target", vec![target; points]).color(Color::Warning)),
        )
}

/// 统计卡的金额与详情的 `NumberEntry::currency` 同一个写法：货币前缀、千分位与两位小数。
fn usd(amount: f64) -> String {
    format!(
        "{}{}",
        super::CURRENCY,
        format_number(amount, Some(2), ",", ".")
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
