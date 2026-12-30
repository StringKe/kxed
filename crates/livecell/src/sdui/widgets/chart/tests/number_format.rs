//! 图表数值格式：文本与浏览器驱动共用一份样例，参数只在声明了格式时写进载荷。

use super::{attribute, island_payload};
use crate::sdui::widgets::chart::number_format;
use crate::sdui::widgets::tests::strip_kx_anchors;
use crate::sdui::widgets::{
    BoxplotGroup, ChartKind, ChartNumberFormat, ChartSeries, ChartWidget, SankeyLink, ScatterPoint,
    ScatterSeries,
};
use kxed_utils::money::{Currency, format_summary_i128};
use serde_json::{Value, json};

const USD: Currency = Currency::from_static("USD");

fn render(chart: ChartWidget) -> String {
    strip_kx_anchors(&chart.render_to_string())
}

fn count() -> ChartNumberFormat {
    ChartNumberFormat::number().precision(0)
}

#[test]
fn text_and_wire_parameters_match_the_cases_shared_with_the_browser_driver() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../../../web/src/components/chart/__tests__/number-format-cases.json"
    ))
    .expect("cases");
    let formats = [
        ("number", ChartNumberFormat::number()),
        ("count", count()),
        ("decimals", ChartNumberFormat::number().precision(2)),
        ("percent", ChartNumberFormat::percent().precision(1)),
        ("usd", ChartNumberFormat::money(USD)),
        ("usd_major", ChartNumberFormat::money(USD).major_units()),
        (
            "usd_code",
            ChartNumberFormat::money(USD).with_code().precision(0),
        ),
        (
            "jpy",
            ChartNumberFormat::money(Currency::from_static("JPY")),
        ),
        (
            "usdt",
            ChartNumberFormat::money(Currency::from_static("USDT")),
        ),
    ];
    assert_eq!(cases.as_object().map(serde_json::Map::len), Some(9));
    for (name, format) in formats {
        let case = &cases[name];
        let chart = ChartWidget::make(ChartKind::Bar)
            .series(ChartSeries::new("s", [1.0]))
            .number_format(format);
        let option = chart.to_echarts_option().expect("option");
        let (_, meta) = number_format::resolve(&chart, &option);
        assert_eq!(
            meta.expect("meta")["series"][0]["format"],
            case["format"],
            "{name}"
        );
        for pair in case["cases"].as_array().expect("cases") {
            let value = pair[0].as_f64().expect("number");
            assert_eq!(
                Some(format.text(value).as_str()),
                pair[1].as_str(),
                "{name}"
            );
        }
    }
}

#[test]
fn money_text_equals_the_money_column_for_every_builtin_currency() {
    for currency in Currency::builtin().chain([Currency::from_static("ACME")]) {
        for (code, format) in [
            (false, ChartNumberFormat::money(currency)),
            (true, ChartNumberFormat::money(currency).with_code()),
        ] {
            for minor in [0_i32, 5, 1_234_567, -1_234_567] {
                assert_eq!(
                    format.text(f64::from(minor)),
                    format_summary_i128(i128::from(minor), currency, code, false)
                );
            }
        }
    }
}

#[test]
fn undeclared_format_keeps_the_payload_and_table_raw() {
    let html = render(
        ChartWidget::make(ChartKind::Bar)
            .labels(["Jan"])
            .series(ChartSeries::new("Orders", [1234.5])),
    );
    assert_eq!(island_payload(&html)["meta"], json!({}));
    assert!(html.contains("<td>1234.5</td>"), "{html}");

    let funnel = ChartWidget::funnel().series(ChartSeries::new("Visit", [1000.0]));
    let option = funnel.to_echarts_option().expect("option");
    assert_eq!(option["tooltip"]["formatter"], "{b}: {c}");
}

#[test]
fn declared_format_reaches_the_axis_the_table_and_the_drill_name_but_not_the_drill_value() {
    let html = render(
        ChartWidget::make(ChartKind::Bar)
            .labels(["12-01", "12-02", "12-03"])
            .series(ChartSeries::new("Deposits", [123_456.0, f64::NAN, -50.0]))
            .number_format(ChartNumberFormat::money(USD))
            .on_click("drill"),
    );
    let meta = &island_payload(&html)["meta"]["numberFormats"];
    assert_eq!(meta["series"][0]["at"], 1);
    assert_eq!(meta["axes"][0]["axis"], "yAxis");
    assert_eq!(meta["axes"][0]["index"], 0);
    assert_eq!(meta["axes"][0]["format"], meta["series"][0]["format"]);

    assert!(html.contains("<td>$1,234.56</td>"), "{html}");
    assert!(html.contains("<td>-$0.50</td>"), "{html}");
    assert_eq!(html.matches("<th scope=\"row\">").count(), 2);
    assert!(html.contains("aria-label=\"12-01, Deposits, $1,234.56\""));
    assert!(
        html.contains("&quot;value&quot;:123456.0") || html.contains("&quot;value&quot;:123456"),
        "{html}"
    );
}

#[test]
fn each_value_axis_of_a_raw_option_uses_its_own_format() {
    let option = json!({
        "xAxis": { "type": "category", "data": ["12-01"] },
        "yAxis": [{ "type": "value" }, { "type": "value" }],
        "series": [
            { "type": "bar", "name": "Deposits", "data": [123_456] },
            { "type": "line", "name": "Players", "yAxisIndex": 1, "data": [4321] },
        ],
    });
    let html = render(
        ChartWidget::echarts(option.clone())
            .number_format(ChartNumberFormat::money(USD))
            .axis_number_format(1, count()),
    );
    assert!(html.contains("<td>$1,234.56</td>"), "{html}");
    assert!(html.contains("<td>4,321</td>"), "{html}");
    let axes = &island_payload(&html)["meta"]["numberFormats"]["axes"];
    assert_eq!(axes[1]["index"], 1);
    assert_eq!(axes[1]["format"]["prefix"], "");

    let only_second = render(ChartWidget::echarts(option).axis_number_format(1, count()));
    assert!(only_second.contains("<td>123456</td>"), "{only_second}");
    assert!(only_second.contains("<td>4,321</td>"), "{only_second}");
}

#[test]
fn array_values_format_the_measure_and_leave_coordinates_alone() {
    let usd = ChartNumberFormat::money(USD);
    let table = |chart: ChartWidget, cell: &str| {
        let html = render(chart.number_format(usd));
        assert!(html.contains(&format!("<td>{cell}</td>")), "{cell}: {html}");
        html
    };
    let point = || ScatterSeries::new("Campaigns", [ScatterPoint::new(1500.0, 250_000.0)]);
    table(
        ChartWidget::scatter().scatter_series(point()),
        "1500, $2,500.00",
    );
    table(
        ChartWidget::scatter()
            .intensity_color()
            .scatter_series(point()),
        "1500, $2,500.00, 1",
    );
    table(
        ChartWidget::sankey().sankey_links([SankeyLink::new("a", "b", 300.0)]),
        "$3.00",
    );
    let boxes = table(
        ChartWidget::boxplot().boxplot_group(
            BoxplotGroup::new("API", 100.0, 200.0, 300.0, 400.0, 500.0).outliers([950.0]),
        ),
        "$1.00, $2.00, $3.00, $4.00, $5.00",
    );
    assert!(boxes.contains("<td>$9.50</td>"), "{boxes}");
    let bars = json!({
        "xAxis": { "type": "value" },
        "yAxis": { "type": "category", "data": ["Ads"] },
        "series": { "type": "bar", "data": [700] },
    });
    let bars = table(ChartWidget::echarts(bars), "$7.00");
    let axes = &island_payload(&bars)["meta"]["numberFormats"]["axes"];
    assert_eq!(axes[0]["axis"], "xAxis");
}

#[test]
fn heatmap_description_and_funnel_tooltip_drop_the_raw_numbers() {
    let heatmap = render(
        ChartWidget::heatmap()
            .labels(["00h", "06h"])
            .series(ChartSeries::new("Mon", [0.0, 123_456.0]))
            .number_format(ChartNumberFormat::money(USD)),
    );
    assert_eq!(
        attribute(&heatmap, "aria-label"),
        Some("Heatmap: Mon ($0.00..$1,234.56)")
    );
    assert_eq!(
        island_payload(&heatmap)["meta"]["numberFormats"]["series"][0]["at"],
        2
    );

    let funnel = ChartWidget::funnel()
        .series(ChartSeries::new("Visit", [1000.0]))
        .number_format(count());
    let option = funnel.to_echarts_option().expect("option");
    assert_eq!(option["tooltip"], json!({ "trigger": "item" }));
}
