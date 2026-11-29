use super::attribute;
use crate::sdui::widgets::{ChartKind, ChartSeries, ChartWidget};
use crate::sdui::{ClosureCtx, Color, Locale, RenderCtx, SchemaComponent};

fn render(chart: ChartWidget) -> String {
    chart.render().into_string()
}

#[test]
fn heatmap_maps_matrix_intensity_with_labels_tooltips_and_scale_legend() {
    let html = ChartWidget::heatmap()
        .labels(["00h", "08h", "16h"])
        .series(ChartSeries::new("Mon", [0.0, 50.0, 100.0]))
        .series(ChartSeries::new("Tue", [25.0, 75.0, 50.0]))
        .render();
    let css = html.assets().file("chart.css").expect("chart stylesheet");
    let markup = html.into_string();

    assert_eq!(ChartWidget::heatmap().kind(), ChartKind::Heatmap);
    assert!(!ChartKind::Heatmap.starts_at_baseline());
    assert_eq!(
        attribute(&markup, "aria-label"),
        Some("Heatmap: Mon, Tue (0..100)")
    );
    assert_eq!(markup.matches("kxed-chart-heatmap-cell").count(), 6);
    assert!(markup.contains("<title>Mon / 00h: 0</title>"));
    assert!(markup.contains("<title>Mon / 16h: 100</title>"));
    assert!(markup.contains("<title>Tue / 08h: 75</title>"));
    assert!(markup.contains("data-level=\"0\""));
    assert!(markup.contains("data-level=\"5\""));
    assert!(markup.contains("class=\"kxed-chart-heatmap-scale\""));
    assert!(css.contains("var(--kxed-heatmap-color, var(--kxed-primary))"));
    assert!(!css.contains('#'));
}

#[test]
fn heatmap_handles_all_zero_and_uniform_matrices_without_division_by_zero() {
    let all_zero = render(
        ChartWidget::heatmap()
            .labels(["A", "B"])
            .series(ChartSeries::new("Row1", [0.0, 0.0]))
            .series(ChartSeries::new("Row2", [0.0, 0.0])),
    );
    assert_eq!(all_zero.matches("data-level=\"0\"").count(), 4);
    assert!(all_zero.contains("fill-opacity:0.08"));
    assert!(!all_zero.contains("NaN") && !all_zero.contains("inf"));

    let uniform = render(
        ChartWidget::heatmap()
            .labels(["A", "B"])
            .series(ChartSeries::new("Row1", [42.0, 42.0])),
    );
    assert_eq!(uniform.matches("data-level=\"3\"").count(), 2);
    assert!(uniform.contains("<title>Row1 / A: 42</title>"));
    assert!(!uniform.contains("NaN") && !uniform.contains("inf"));
}

#[test]
fn heatmap_renders_empty_state_for_empty_or_all_non_finite_matrices() {
    let empty = render(ChartWidget::heatmap().empty_message("No matrix"));
    let non_finite =
        render(ChartWidget::heatmap().series(ChartSeries::new("Row", [f64::NAN, f64::INFINITY])));

    assert!(empty.contains("<p class=\"kxed-chart-empty\">No matrix</p>"));
    assert!(!empty.contains("<svg"));
    assert!(non_finite.contains("<p class=\"kxed-chart-empty\">No data</p>"));
    assert!(!non_finite.contains("<svg"));
}

#[test]
fn heatmap_marks_missing_cells_and_handles_extreme_values_safely() {
    let markup = render(
        ChartWidget::heatmap()
            .labels(["C1", "C2", "C3"])
            .series(ChartSeries::new("R1", [f64::MIN, f64::NAN, f64::MAX]))
            .series(ChartSeries::new("R2", [1.0])),
    );

    assert_eq!(markup.matches("kxed-chart-heatmap-missing").count(), 3);
    assert!(markup.contains("<title>R1 / C2: -</title>"));
    assert!(markup.contains("<title>R2 / C3: -</title>"));
    assert!(!markup.contains("NaN") && !markup.contains("inf"));
}

#[test]
fn heatmap_hides_scale_when_legend_disabled_and_escapes_labels() {
    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh, None);
    let ctx = ClosureCtx::empty().with_page_language(page);
    let markup = ChartWidget::heatmap()
        .labels(["<col>"])
        .series(ChartSeries::new("<row>", [10.0]).color(Color::Warning))
        .without_legend()
        .render_schema(&ctx)
        .into_string();

    assert!(markup.contains("aria-label=\"热力图: &lt;row&gt; (10..10)\""));
    assert!(markup.contains("<title>&lt;row&gt; / &lt;col&gt;: 10</title>"));
    assert!(markup.contains("style=\"color:var(--kxed-warning)\""));
    assert!(!markup.contains("kxed-chart-heatmap-scale"));
    assert!(!markup.contains("<row>") && !markup.contains("<col>"));
}
