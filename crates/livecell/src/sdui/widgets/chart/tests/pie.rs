use super::{attribute, island_payload};
use crate::sdui::widgets::{ChartKind, ChartSeries, ChartWidget, SliceLabels};
use crate::sdui::Color;
use serde_json::json;

fn render(chart: ChartWidget) -> String {
    crate::sdui::widgets::tests::strip_kx_anchors(&chart.render_to_string())
}

fn paid_and_free(chart: ChartWidget) -> String {
    render(
        chart
            .series(ChartSeries::new("Paid", [3.0]))
            .series(ChartSeries::new("Free", [1.0])),
    )
}

#[test]
fn pie_and_doughnut_compile_to_echarts_pie_series_with_distinct_radii() {
    let pie_markup = paid_and_free(ChartWidget::pie());
    let doughnut_markup = paid_and_free(ChartWidget::make(ChartKind::Doughnut));

    assert_eq!(
        attribute(&pie_markup, "aria-label"),
        Some("Pie chart: Paid, Free")
    );
    assert_eq!(ChartWidget::pie().kind(), ChartKind::Pie);
    assert!(!ChartKind::Pie.starts_at_baseline());

    let pie_opt = &island_payload(&pie_markup)["option"];
    let doughnut_opt = &island_payload(&doughnut_markup)["option"];
    assert_eq!(pie_opt["series"][0]["type"], "pie");
    assert_eq!(pie_opt["series"][0]["radius"], json!("68%"));
    assert_eq!(doughnut_opt["series"][0]["radius"], json!(["44%", "70%"]));
    assert_eq!(pie_opt["series"][0]["data"][0]["name"], "Paid");
    assert_eq!(pie_opt["series"][0]["data"][0]["value"], 3.0);
    assert_eq!(pie_opt["series"][0]["data"][1]["name"], "Free");
    assert_eq!(pie_opt["series"][0]["data"][1]["value"], 1.0);
}

#[test]
fn slice_labels_configure_echarts_label_formatter() {
    let hidden = island_payload(&paid_and_free(ChartWidget::pie()));
    let percent = island_payload(&paid_and_free(
        ChartWidget::pie().slice_labels(SliceLabels::Percent),
    ));
    let value = island_payload(&paid_and_free(
        ChartWidget::make(ChartKind::Doughnut).slice_labels(SliceLabels::Value),
    ));

    assert_eq!(hidden["option"]["series"][0]["label"]["show"], false);
    assert_eq!(percent["option"]["series"][0]["label"]["show"], true);
    assert_eq!(percent["option"]["series"][0]["radius"], json!("56%"));
    assert_eq!(
        percent["option"]["series"][0]["label"]["formatter"],
        "{b}: {d}%"
    );
    assert_eq!(
        percent["option"]["series"][0]["labelLayout"]["hideOverlap"],
        true
    );
    assert_eq!(value["option"]["series"][0]["label"]["show"], true);
    assert_eq!(
        value["option"]["series"][0]["radius"],
        json!(["38%", "56%"])
    );
    assert_eq!(
        value["option"]["series"][0]["label"]["formatter"],
        "{b}: {c}"
    );
}

#[test]
fn zero_negative_and_non_finite_slices_are_filtered_out() {
    let partial = ChartWidget::pie()
        .series(ChartSeries::new("Paid", [5.0]))
        .series(ChartSeries::new("Refunded", [0.0, -3.0]))
        .series(ChartSeries::new("Broken", [f64::NAN, f64::INFINITY]));
    let opt = partial.to_echarts_option().expect("option");
    let data = opt["series"][0]["data"].as_array().expect("data array");
    assert_eq!(data.len(), 1);
    assert_eq!(data[0]["name"], "Paid");

    let empty = render(
        ChartWidget::pie()
            .series(ChartSeries::new("Paid", [0.0]))
            .series(ChartSeries::new("Free", [-1.0]))
            .empty_message("Nothing sold"),
    );
    assert!(empty.contains("<p class=\"kxed-chart-empty\">Nothing sold</p>"));
    assert!(!empty.contains("data-livecell-island-kind=\"kxed.echarts\""));

    let overflow = ChartWidget::pie()
        .series(ChartSeries::new("A", [f64::MAX, f64::MAX]))
        .render_to_string();
    assert!(overflow.contains("No data"));
}

#[test]
fn slice_colors_and_escaped_names_are_preserved() {
    let markup = render(
        ChartWidget::pie()
            .series(ChartSeries::new("<Paid>", [1.0]).color(Color::Danger))
            .series(ChartSeries::new("Free", [1.0]).css_color("red;position:fixed")),
    );
    let opt = &island_payload(&markup)["option"];

    assert_eq!(
        opt["series"][0]["data"][0]["itemStyle"]["color"],
        "var(--kxed-danger)"
    );
    assert!(opt["series"][0]["data"][1].get("itemStyle").is_none());
    assert!(!markup.contains("position:fixed"));
    assert!(markup.contains("aria-label=\"Pie chart: &lt;Paid&gt;, Free\""));
    assert!(!markup.contains("<Paid>"));
}
