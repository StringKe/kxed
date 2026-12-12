use super::{attribute, island_payload};
use crate::sdui::widgets::{ChartKind, ChartSeries, ChartWidget};
use crate::sdui::{ClosureCtx, Color, Locale, RenderCtx, SchemaComponentExt};

fn render(chart: ChartWidget) -> String {
    crate::sdui::widgets::tests::strip_kx_anchors(&chart.render_to_string())
}

#[test]
fn funnel_compiles_multi_series_stages_in_declared_order() {
    let markup = render(
        ChartWidget::funnel()
            .series(ChartSeries::new("Visit", [1000.0]))
            .series(ChartSeries::new("Signup", [400.0]))
            .series(ChartSeries::new("Paid", [100.0])),
    );

    assert_eq!(ChartWidget::funnel().kind(), ChartKind::Funnel);
    assert!(!ChartKind::Funnel.starts_at_baseline());
    assert_eq!(
        attribute(&markup, "aria-label"),
        Some("Funnel chart: Visit, Signup, Paid")
    );
    let opt = &island_payload(&markup)["option"];
    assert_eq!(opt["series"][0]["type"], "funnel");
    assert_eq!(opt["series"][0]["sort"], "none");
    let data = opt["series"][0]["data"].as_array().expect("stages");
    assert_eq!(data.len(), 3);
    assert_eq!(data[0]["name"], "Visit");
    assert_eq!(data[0]["value"], 1000.0);
    assert_eq!(data[1]["name"], "Signup");
    assert_eq!(data[1]["value"], 400.0);
    assert_eq!(data[2]["name"], "Paid");
    assert_eq!(data[2]["value"], 100.0);
}

#[test]
fn funnel_supports_single_series_with_stage_labels() {
    let markup = render(
        ChartWidget::make(ChartKind::Funnel)
            .series(ChartSeries::new("Conversion", [500.0, 250.0, 50.0]))
            .labels(["View", "Cart", "Order"]),
    );

    assert_eq!(
        attribute(&markup, "aria-label"),
        Some("Funnel chart: View, Cart, Order")
    );
    let data = island_payload(&markup)["option"]["series"][0]["data"]
        .as_array()
        .expect("stages")
        .clone();
    assert_eq!(data[0]["name"], "View");
    assert_eq!(data[1]["name"], "Cart");
    assert_eq!(data[2]["name"], "Order");
    assert_eq!(data[2]["value"], 50.0);
}

#[test]
fn funnel_keeps_zero_stages_and_renders_empty_state_for_invalid_data() {
    let zero_stages = ChartWidget::funnel()
        .series(ChartSeries::new("Step A", [0.0]))
        .series(ChartSeries::new("Step B", [0.0]));
    let opt = zero_stages.to_echarts_option().expect("zero funnel");
    assert_eq!(opt["series"][0]["data"].as_array().unwrap().len(), 2);

    let empty = render(ChartWidget::funnel().empty_message("No funnel events"));
    let invalid = render(
        ChartWidget::funnel().series(ChartSeries::new("Bad", [f64::NAN, f64::INFINITY, -10.0])),
    );
    assert!(empty.contains("<p class=\"kxed-chart-empty\">No funnel events</p>"));
    assert!(!empty.contains("kxed.echarts"));
    assert!(invalid.contains("<p class=\"kxed-chart-empty\">No data</p>"));
    assert!(!invalid.contains("kxed.echarts"));
}

#[test]
fn funnel_escapes_labels_respects_color_whitelist_and_chinese_locale() {
    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh, None);
    let ctx = ClosureCtx::empty().with_page_language(page);
    let markup = ChartWidget::funnel()
        .series(ChartSeries::new("<Visit>", [100.0]).color(Color::Success))
        .series(ChartSeries::new("Pay", [50.0]).css_color("red;position:fixed"))
        .render_schema_to_string(&ctx);

    assert!(markup.contains("aria-label=\"漏斗图: &lt;Visit&gt;, Pay\""));
    let opt = &island_payload(&markup)["option"];
    assert_eq!(
        opt["series"][0]["data"][0]["itemStyle"]["color"],
        "var(--kxed-success)"
    );
    assert!(opt["series"][0]["data"][1].get("itemStyle").is_none());
    assert!(!markup.contains("<Visit>"));
    assert!(!markup.contains("position:fixed"));
}
