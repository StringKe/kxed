//! 高级分析图谱（桑基图、箱线图、二维散点/气泡图、自定义 ECharts 选项与深合并补丁）单元测试。

use super::{attribute, island_payload};
use crate::sdui::widgets::{
    BoxplotGroup, ChartKind, ChartSeries, ChartWidget, SankeyLink, SankeyNode, ScatterPoint,
    ScatterSeries,
};
use crate::sdui::Color;
use serde_json::json;

#[test]
fn sankey_deduplicates_nodes_filters_invalid_links_and_maps_display_labels() {
    let chart = ChartWidget::sankey()
        .sankey_nodes([
            SankeyNode::new("home", "首页")
                .column(0)
                .color(Color::Primary),
            SankeyNode::new("home", "重复节点"),
            SankeyNode::new("checkout", "结账页").column(1),
        ])
        .sankey_links([
            SankeyLink::new("home", "checkout", 420.0),
            SankeyLink::new("checkout", "paid", 180.0),
            SankeyLink::new("home", "home", 99.0),
            SankeyLink::new("home", "drop", 0.0),
            SankeyLink::new("home", "nan", f64::NAN),
        ]);
    let markup = chart.render().into_string();
    assert_eq!(ChartWidget::sankey().kind(), ChartKind::Sankey);
    assert_eq!(
        attribute(&markup, "aria-label"),
        Some("Sankey chart: 首页, 重复节点, 结账页")
    );

    let payload = island_payload(&markup);
    assert_eq!(payload["meta"]["sankeyLabels"]["home"], "首页");
    assert_eq!(payload["meta"]["sankeyLabels"]["checkout"], "结账页");
    let series = &payload["option"]["series"][0];
    assert_eq!(series["type"], "sankey");
    assert_eq!(series["data"].as_array().unwrap().len(), 3);
    assert_eq!(series["data"][0]["depth"], 0);
    assert_eq!(
        series["data"][0]["itemStyle"]["color"],
        "var(--kxed-primary)"
    );
    assert_eq!(series["links"].as_array().unwrap().len(), 2);
}

#[test]
fn boxplot_computes_quartiles_and_iqr_outliers_from_raw_samples() {
    let group = BoxplotGroup::from_samples(
        "API",
        &[10.0, 12.0, 13.0, 14.0, 15.0, 16.0, 18.0, 120.0, f64::NAN],
    )
    .expect("valid sample group");
    let manual = BoxplotGroup::new("DB", 50.0, 10.0, 25.0, 35.0, 5.0).color(Color::Success);
    assert!(BoxplotGroup::from_samples("Empty", &[f64::NAN]).is_none());

    let chart = ChartWidget::boxplot()
        .y_axis_label("Latency (ms)")
        .boxplot_groups([group, manual]);
    let opt = chart.to_echarts_option().expect("boxplot option");
    assert_eq!(opt["xAxis"]["data"], json!(["API", "DB"]));
    assert_eq!(opt["series"][0]["type"], "boxplot");
    assert_eq!(
        opt["series"][0]["data"][1]["value"],
        json!([5.0, 10.0, 25.0, 35.0, 50.0])
    );
    assert_eq!(opt["series"][1]["type"], "scatter");
    assert_eq!(opt["series"][1]["data"], json!([[0, 120.0]]));
}

#[test]
fn scatter_supports_inverse_y_intensity_visual_map_and_bubble_weight() {
    let chart = ChartWidget::scatter()
        .x_axis_label("X px")
        .y_axis_label("Y px")
        .inverse_y()
        .intensity_color()
        .scatter_series(
            ScatterSeries::new(
                "Clicks",
                [
                    ScatterPoint::new(120.0, 80.0).weight(40.0).label("CTA"),
                    ScatterPoint::new(300.0, 220.0).weight(10.0),
                    ScatterPoint::new(f64::NAN, 10.0),
                ],
            )
            .color(Color::Primary),
        );
    let payload = island_payload(&chart.render().into_string());
    assert_eq!(payload["meta"]["scatterBubbleMax"], 40.0);
    let opt = &payload["option"];
    assert_eq!(opt["xAxis"]["position"], "top");
    assert_eq!(opt["yAxis"]["inverse"], true);
    assert_eq!(opt["visualMap"]["max"], 40.0);
    assert_eq!(opt["series"][0]["data"].as_array().unwrap().len(), 2);
    assert_eq!(opt["series"][0]["data"][0]["name"], "CTA");
    assert_eq!(
        opt["series"][0]["data"][0]["value"],
        json!([120.0, 80.0, 40.0])
    );
}

#[test]
fn raw_echarts_escape_hatch_and_option_patch_deep_merge() {
    let raw = ChartWidget::echarts(json!({
        "radar": { "indicator": [{ "name": "Speed", "max": 100 }] },
        "series": [{ "type": "radar", "data": [{ "value": [85] }] }]
    }))
    .option_patch(json!({ "tooltip": { "trigger": "item" } }));
    let opt = raw.to_echarts_option().expect("raw option");
    assert_eq!(opt["series"][0]["type"], "radar");
    assert_eq!(opt["tooltip"]["trigger"], "item");

    let patched = ChartWidget::make(ChartKind::Line)
        .labels(["D1", "D2"])
        .series(ChartSeries::new("Orders", [10.0, 25.0]))
        .option_patch(json!({
            "grid": { "top": 40 },
            "dataZoom": [{ "type": "inside" }]
        }));
    let patched_opt = patched.to_echarts_option().expect("patched option");
    assert_eq!(patched_opt["grid"]["top"], 40);
    assert_eq!(patched_opt["grid"]["containLabel"], true);
    assert_eq!(patched_opt["dataZoom"][0]["type"], "inside");

    let invalid_raw = ChartWidget::echarts(json!(["not-an-object"]));
    assert!(invalid_raw.to_echarts_option().is_none());
}
