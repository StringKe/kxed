use super::attribute;
use crate::sdui::widgets::{ChartKind, ChartSeries, ChartWidget};
use crate::sdui::{ClosureCtx, Color, Locale, RenderCtx, SchemaComponent};

fn render(chart: ChartWidget) -> String {
    chart.render().into_string()
}

#[test]
fn funnel_draws_centered_trapezoids_with_step_and_overall_conversion() {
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
    assert_eq!(markup.matches("kxed-chart-funnel-stage").count(), 3);
    assert!(markup.contains("<title>Visit: 1000 (100%)</title>"));
    assert!(markup.contains("<title>Signup: 400 (step 40%, overall 40%)</title>"));
    assert!(markup.contains("<title>Paid: 100 (step 25%, overall 10%)</title>"));
    assert!(markup.contains(">1000 (100%)</text>"));
    assert!(markup.contains(">400 (40% / 40%)</text>"));
    assert!(markup.contains(">100 (25% / 10%)</text>"));
    assert!(markup.contains("d=\"M 158 16 L 466 16 L 373.6 82.67 L 250.4 82.67 Z\""));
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
    assert!(markup.contains(">View</text>"));
    assert!(markup.contains(">Cart</text>"));
    assert!(markup.contains(">Order</text>"));
    assert!(markup.contains("<title>Order: 50 (step 20%, overall 10%)</title>"));
}

#[test]
fn funnel_handles_zero_stages_and_all_zero_data_without_division_by_zero() {
    let trailing_zero = render(
        ChartWidget::funnel()
            .series(ChartSeries::new("Visit", [200.0]))
            .series(ChartSeries::new("Paid", [0.0]))
            .series(ChartSeries::new("Repeat", [0.0])),
    );
    assert!(trailing_zero.contains("<title>Paid: 0 (step 0%, overall 0%)</title>"));
    assert!(trailing_zero.contains("<title>Repeat: 0 (step 0%, overall 0%)</title>"));
    assert!(!trailing_zero.contains("NaN") && !trailing_zero.contains("inf"));

    let all_zero = render(
        ChartWidget::funnel()
            .series(ChartSeries::new("Step A", [0.0]))
            .series(ChartSeries::new("Step B", [0.0])),
    );
    assert!(all_zero.contains("<svg "));
    assert_eq!(all_zero.matches("kxed-chart-funnel-stage").count(), 2);
    assert!(all_zero.contains("<title>Step A: 0 (0%)</title>"));
    assert!(all_zero.contains("<title>Step B: 0 (step 0%, overall 0%)</title>"));
    assert!(!all_zero.contains("NaN") && !all_zero.contains("inf"));
}

#[test]
fn funnel_renders_empty_message_for_empty_negative_or_non_finite_data() {
    let empty = render(ChartWidget::funnel().empty_message("No funnel events"));
    let invalid = render(
        ChartWidget::funnel().series(ChartSeries::new("Bad", [f64::NAN, f64::INFINITY, -10.0])),
    );

    assert!(empty.contains("<p class=\"kxed-chart-empty\">No funnel events</p>"));
    assert!(!empty.contains("<svg"));
    assert!(invalid.contains("<p class=\"kxed-chart-empty\">No data</p>"));
    assert!(!invalid.contains("<svg"));
}

#[test]
fn funnel_escapes_labels_and_respects_color_whitelist_and_chinese_locale() {
    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh, None);
    let ctx = ClosureCtx::empty().with_page_language(page);
    let markup = ChartWidget::funnel()
        .series(ChartSeries::new("<Visit>", [100.0]).color(Color::Success))
        .series(ChartSeries::new("Pay", [50.0]).css_color("red;position:fixed"))
        .render_schema(&ctx)
        .into_string();

    assert!(markup.contains("aria-label=\"漏斗图: &lt;Visit&gt;, Pay\""));
    assert!(markup.contains("<title>&lt;Visit&gt;: 100 (100%)</title>"));
    assert!(markup.contains("style=\"fill:currentcolor;stroke:none;color:var(--kxed-success)\""));
    assert!(!markup.contains("<Visit>"));
    assert!(!markup.contains("position:fixed"));
}
