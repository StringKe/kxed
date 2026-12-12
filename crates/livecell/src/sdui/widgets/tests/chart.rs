//! 图表卡片：ECharts 选项编译、按需资产、空态、颜色白名单、非有限值清洗与交互事件。

use crate::sdui::widgets::{
    ChartKind, ChartRenderer, ChartSeries, ChartTheme, ChartWidget, StatWidget,
};
use crate::sdui::{render_with_assets, Color, ViewAsset};
use serde_json::{json, Value};

fn render(chart: ChartWidget) -> String {
    super::strip_kx_anchors(&chart.render_to_string())
}

fn has_asset(assets: &crate::sdui::kxed_view::Assets, suffix: &str) -> bool {
    assets.items().iter().any(|asset| match asset {
        ViewAsset::StyleSheet { href, .. } => href.ends_with(suffix),
        ViewAsset::Script { src, .. } => src.ends_with(suffix),
        _ => false,
    })
}

fn payload_of(chart: &ChartWidget) -> Value {
    let html = chart.render_to_string();
    let tag_pos = html
        .find("data-livecell-island-payload=\"\"")
        .expect("island payload script");
    let start = html[tag_pos..].find('>').expect("opening tag close") + tag_pos + 1;
    let end = html[start..].find("</script>").expect("closing script");
    serde_json::from_str(&html[start..start + end]).expect("valid island json payload")
}

#[test]
fn cartesian_charts_compile_standard_echarts_options_and_keep_series_flags() {
    let bar = ChartWidget::make(ChartKind::Bar)
        .labels(["Jan", "Feb"])
        .x_axis_label("Month")
        .y_axis_label("USD")
        .series(ChartSeries::new("Revenue", [3.0, -2.0]).stack("total"));
    let opt = bar.to_echarts_option().expect("bar option");
    assert_eq!(opt["series"][0]["type"], "bar");
    assert_eq!(opt["series"][0]["name"], "Revenue");
    assert_eq!(opt["series"][0]["stack"], "total");
    assert_eq!(opt["series"][0]["data"], json!([3.0, -2.0]));
    assert_eq!(opt["xAxis"]["data"], json!(["Jan", "Feb"]));
    assert_eq!(opt["xAxis"]["name"], "Month");
    assert_eq!(opt["yAxis"]["name"], "USD");

    let line = ChartWidget::make(ChartKind::Line).series(
        ChartSeries::new("Trend", [1.0, f64::NAN, 3.0])
            .smooth()
            .connect_nulls(),
    );
    let line_opt = line.to_echarts_option().expect("line option");
    assert_eq!(line_opt["series"][0]["type"], "line");
    assert_eq!(line_opt["series"][0]["smooth"], true);
    assert_eq!(line_opt["series"][0]["connectNulls"], true);
    assert_eq!(line_opt["series"][0]["data"], json!([1.0, null, 3.0]));
    assert!(line_opt["series"][0].get("areaStyle").is_none());

    let area = ChartWidget::make(ChartKind::Area).series(ChartSeries::new("Traffic", [1.0, 3.0]));
    let area_opt = area.to_echarts_option().expect("area option");
    assert_eq!(area_opt["series"][0]["type"], "line");
    assert!(area_opt["series"][0]["areaStyle"].is_object());
}

#[test]
fn doughnut_chart_uses_ring_radius_and_splits_by_positive_total() {
    let chart = ChartWidget::make(ChartKind::Doughnut)
        .series(ChartSeries::new("Paid", [3.0]))
        .series(ChartSeries::new("Free", [1.0]));
    let opt = chart.to_echarts_option().expect("doughnut option");
    assert_eq!(opt["series"][0]["type"], "pie");
    assert_eq!(opt["series"][0]["radius"], json!(["44%", "70%"]));
    assert_eq!(opt["series"][0]["data"][0]["name"], "Paid");
    assert_eq!(opt["series"][0]["data"][0]["value"], 3.0);
    assert_eq!(opt["series"][0]["data"][1]["name"], "Free");
    assert_eq!(opt["series"][0]["data"][1]["value"], 1.0);
    assert_eq!(
        ChartKind::Doughnut.label(&crate::sdui::ClosureCtx::empty()),
        "Doughnut chart"
    );
    assert_eq!(ChartWidget::make(ChartKind::Area).kind(), ChartKind::Area);
}

#[test]
fn charts_attach_echarts_assets_on_demand_and_stat_widgets_do_not() {
    let chart = ChartWidget::make(ChartKind::Bar)
        .series(ChartSeries::new("Revenue", [1.0, 2.0]));
    let (_, chart_assets) = render_with_assets(|sink| chart.render(sink));
    assert!(has_asset(&chart_assets, "vendor/echarts.min.js"));
    assert!(has_asset(&chart_assets, "echarts-driver.js"));
    assert!(has_asset(&chart_assets, "chart.css"));
    assert!(has_asset(&chart_assets, "island.css"));

    let stat = StatWidget::make();
    let (_, stat_assets) = render_with_assets(|sink| stat.render(sink));
    assert!(!has_asset(&stat_assets, "vendor/echarts.min.js"));
    assert!(!has_asset(&stat_assets, "echarts-driver.js"));
}

#[test]
fn empty_data_renders_message_without_mounting_echarts_island() {
    let blank = ChartWidget::make(ChartKind::Bar).empty_message("Nothing yet");
    let unusable = ChartWidget::make(ChartKind::Line)
        .series(ChartSeries::new("Revenue", [f64::NAN, f64::INFINITY]));
    let hollow =
        ChartWidget::make(ChartKind::Doughnut).series(ChartSeries::new("Paid", [0.0, -4.0]));

    for (chart, expected) in [
        (blank, "Nothing yet"),
        (unusable, "No data"),
        (hollow, "No data"),
    ] {
        let (markup, assets) = render_with_assets(|sink| chart.render(sink));
        let markup = super::strip_kx_anchors(&markup);
        assert!(!has_asset(&assets, "vendor/echarts.min.js"));
        assert!(markup.contains(&format!("<p class=\"kxed-chart-empty\">{expected}</p>")));
        assert!(!markup.contains("data-livecell-island-kind=\"kxed.echarts\""));
    }
}

#[test]
fn series_colors_follow_semantic_token_or_whitelist_and_reject_injection() {
    let chart = ChartWidget::make(ChartKind::Line)
        .series(ChartSeries::new("Semantic", [1.0, 2.0]).color(Color::Danger))
        .series(ChartSeries::new("Custom", [2.0, 3.0]).css_color("#0f0"))
        .series(ChartSeries::new("Rejected", [3.0, 4.0]).css_color("red;position:fixed"));
    let opt = chart.to_echarts_option().expect("option");
    assert_eq!(opt["series"][0]["itemStyle"]["color"], "var(--kxed-danger)");
    assert_eq!(opt["series"][1]["itemStyle"]["color"], "#0f0");
    assert!(opt["series"][2].get("itemStyle").is_none());
    assert!(!chart.render_to_string().contains("position:fixed"));
}

#[test]
fn legend_events_renderer_theme_and_stable_id_flow_into_island() {
    let chart = ChartWidget::make(ChartKind::Bar)
        .id("rev-chart")
        .renderer(ChartRenderer::Svg)
        .theme(ChartTheme::Dark)
        .height("360px")
        .min_height("240px")
        .without_legend()
        .on_click("drill_down")
        .on_legend_change("toggle_series")
        .series(ChartSeries::new("Paid", [10.0, 20.0]));

    let markup = render(chart);
    assert!(markup.contains("data-livecell-key=\"island:rev-chart\""));
    assert!(markup.contains("data-livecell-island-kind=\"kxed.echarts\""));
    assert!(markup.contains(
        "data-livecell-island-events=\"[&quot;drill_down&quot;,&quot;toggle_series&quot;]\""
    ));
    assert!(markup.contains("--kxed-island-height:360px;--kxed-island-min-height:240px"));
    assert!(markup.contains("role=\"img\""));
    assert!(markup.contains("aria-label=\"Bar chart: Paid\""));

    let payload = payload_of(
        &ChartWidget::make(ChartKind::Bar)
            .id("rev-chart")
            .renderer(ChartRenderer::Svg)
            .theme(ChartTheme::Dark)
            .without_legend()
            .on_click("drill_down")
            .on_legend_change("toggle_series")
            .series(ChartSeries::new("Paid", [10.0, 20.0])),
    );
    assert_eq!(payload["renderer"], "svg");
    assert_eq!(payload["theme"], "dark");
    assert_eq!(payload["option"]["legend"]["show"], false);
    assert_eq!(payload["events"]["click"], "drill_down");
    assert_eq!(payload["events"]["legendChange"], "toggle_series");
}

#[test]
fn non_finite_points_and_xss_labels_are_safely_sanitized_for_all_basic_kinds() {
    let extremes = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.0];
    for kind in [
        ChartKind::Bar,
        ChartKind::Line,
        ChartKind::Area,
        ChartKind::Doughnut,
    ] {
        let chart = ChartWidget::make(kind)
            .labels(["<w0>", "</script><img onerror=alert(1)>"])
            .series(ChartSeries::new("<Rev>", extremes));
        let markup = render(chart);
        assert!(markup.contains("data-livecell-island-kind=\"kxed.echarts\""));
        assert!(!markup.contains("NaN") && !markup.contains("Infinity"));
        assert!(!markup.contains("</script><img"));
        assert!(markup.contains("aria-label=\""));
        assert!(markup.contains("&lt;Rev&gt;"));
    }
}
