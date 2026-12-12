use super::{attribute, has_asset, island_payload};
use crate::sdui::widgets::{ChartKind, ChartSeries, ChartWidget};
use crate::sdui::{render_with_assets, ClosureCtx, Color, Locale, RenderCtx, SchemaComponentExt};
use serde_json::json;

fn render(chart: ChartWidget) -> String {
    crate::sdui::widgets::tests::strip_kx_anchors(&chart.render_to_string())
}

#[test]
fn heatmap_compiles_matrix_cells_visual_map_and_assets() {
    let chart = ChartWidget::heatmap()
        .labels(["00h", "08h", "16h"])
        .series(ChartSeries::new("Mon", [0.0, 50.0, 100.0]))
        .series(ChartSeries::new("Tue", [25.0, 75.0, 50.0]));
    let (markup, assets) = render_with_assets(|sink| chart.render(sink));
    assert!(has_asset(&assets, "chart.css"));
    assert!(has_asset(&assets, "vendor/echarts.min.js"));
    assert!(has_asset(&assets, "echarts-driver.js"));

    assert_eq!(ChartWidget::heatmap().kind(), ChartKind::Heatmap);
    assert!(!ChartKind::Heatmap.starts_at_baseline());
    assert_eq!(
        attribute(&markup, "aria-label"),
        Some("Heatmap: Mon, Tue (0..100)")
    );
    let opt = &island_payload(&markup)["option"];
    assert_eq!(opt["series"][0]["type"], "heatmap");
    assert_eq!(opt["xAxis"]["data"], json!(["00h", "08h", "16h"]));
    assert_eq!(opt["yAxis"]["data"], json!(["Mon", "Tue"]));
    assert_eq!(opt["visualMap"]["show"], true);
    assert_eq!(opt["visualMap"]["min"], 0.0);
    assert_eq!(opt["visualMap"]["max"], 100.0);
    assert_eq!(opt["series"][0]["data"].as_array().unwrap().len(), 6);
    assert_eq!(opt["series"][0]["data"][2], json!([2, 0, 100.0]));
}

#[test]
fn heatmap_handles_uniform_matrices_and_skips_non_finite_cells() {
    let uniform = ChartWidget::heatmap()
        .labels(["A", "B"])
        .series(ChartSeries::new("Row1", [42.0, 42.0]))
        .to_echarts_option()
        .expect("uniform option");
    assert_eq!(uniform["visualMap"]["min"], 42.0);
    assert_eq!(uniform["visualMap"]["max"], 43.0);

    let sparse = ChartWidget::heatmap()
        .labels(["C1", "C2", "C3"])
        .series(ChartSeries::new("R1", [1.0, f64::NAN, 9.0]))
        .series(ChartSeries::new("R2", [f64::INFINITY, 5.0]))
        .render_to_string();
    assert!(!sparse.contains("NaN") && !sparse.contains("Infinity"));
    let opt = &island_payload(&sparse)["option"];
    assert_eq!(opt["series"][0]["data"].as_array().unwrap().len(), 3);
}

#[test]
fn heatmap_renders_empty_state_when_no_finite_cells_exist() {
    let empty = render(ChartWidget::heatmap().empty_message("No matrix"));
    let non_finite =
        render(ChartWidget::heatmap().series(ChartSeries::new("Row", [f64::NAN, f64::INFINITY])));

    assert!(empty.contains("<p class=\"kxed-chart-empty\">No matrix</p>"));
    assert!(!empty.contains("kxed.echarts"));
    assert!(non_finite.contains("<p class=\"kxed-chart-empty\">No data</p>"));
    assert!(!non_finite.contains("kxed.echarts"));
}

#[test]
fn heatmap_hides_visual_map_when_legend_disabled_and_escapes_labels() {
    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh, None);
    let ctx = ClosureCtx::empty().with_page_language(page);
    let markup = ChartWidget::heatmap()
        .labels(["<col>"])
        .series(ChartSeries::new("<row>", [10.0]).color(Color::Warning))
        .without_legend()
        .render_schema_to_string(&ctx);

    assert!(markup.contains("aria-label=\"热力图: &lt;row&gt; (10..10)\""));
    let opt = &island_payload(&markup)["option"];
    assert_eq!(opt["visualMap"]["show"], false);
    assert_eq!(
        opt["visualMap"]["inRange"]["color"],
        json!(["var(--kxed-subtle)", "var(--kxed-warning)"])
    );
    assert!(!markup.contains("<row>") && !markup.contains("<col>"));
}
