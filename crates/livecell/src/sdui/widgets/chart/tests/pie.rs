use crate::sdui::widgets::{ChartKind, ChartSeries, ChartWidget, SliceLabels};
use crate::sdui::Color;

fn render(chart: ChartWidget) -> String {
    chart.render().into_string()
}

fn paid_and_free(chart: ChartWidget) -> String {
    render(
        chart
            .series(ChartSeries::new("Paid", [3.0]))
            .series(ChartSeries::new("Free", [1.0])),
    )
}

#[test]
fn a_pie_fills_the_whole_radius_with_one_stroke_per_slice() {
    let markup = paid_and_free(ChartWidget::pie());

    assert!(markup.contains("aria-label=\"Pie chart: Paid, Free\""));
    assert!(markup.contains("<g transform=\"rotate(-90 320 120)\">"));
    assert!(markup.contains("r=\"44.9\""));
    assert!(markup.contains("style=\"stroke-width:89.8;stroke-linecap:butt\""));
    assert!(markup.contains("stroke-dasharray=\"211.59 70.53\" stroke-dashoffset=\"0\""));
    assert!(markup.contains("stroke-dasharray=\"70.53 211.59\" stroke-dashoffset=\"70.53\""));
    assert_eq!(
        ChartKind::Pie.label(&crate::sdui::ClosureCtx::empty()),
        "Pie chart"
    );
    assert!(!ChartKind::Pie.starts_at_baseline());
    assert_eq!(ChartWidget::pie().kind(), ChartKind::Pie);
}

#[test]
fn a_single_slice_closes_the_full_circle() {
    let markup = render(
        ChartWidget::pie()
            .series(ChartSeries::new("All", [5.0]))
            .slice_labels(SliceLabels::Percent),
    );

    assert!(markup.contains("stroke-dasharray=\"282.12 0\" stroke-dashoffset=\"0\""));
    assert!(markup.contains("<text text-anchor=\"middle\" x=\"320\" y=\"225.8\">100%</text>"));
}

#[test]
fn every_slice_carries_a_native_tooltip_with_value_and_share() {
    let pie = paid_and_free(ChartWidget::pie());
    let doughnut = paid_and_free(ChartWidget::make(ChartKind::Doughnut));

    for markup in [&pie, &doughnut] {
        assert!(markup.contains("<title>Paid: 3 (75%)</title>"));
        assert!(markup.contains("<title>Free: 1 (25%)</title>"));
    }
    let unnamed = render(ChartWidget::pie().series(ChartSeries::new("", [2.0])));
    assert!(unnamed.contains("<title>2 (100%)</title>"));
}

#[test]
fn slice_labels_sit_outside_the_rim_and_show_share_or_value() {
    let percent = paid_and_free(ChartWidget::pie().slice_labels(SliceLabels::Percent));
    let value =
        paid_and_free(ChartWidget::make(ChartKind::Doughnut).slice_labels(SliceLabels::Value));
    let hidden = paid_and_free(ChartWidget::pie());

    assert!(percent.contains("<g class=\"kxed-chart-axis\">"));
    assert!(percent.contains("<text text-anchor=\"start\" x=\"391.98\" y=\"195.98\">75%</text>"));
    assert!(percent.contains("<text text-anchor=\"end\" x=\"248.02\" y=\"52.02\">25%</text>"));
    assert!(value.contains("<text text-anchor=\"start\" x=\"391.98\" y=\"195.98\">3</text>"));
    assert!(value.contains("<text text-anchor=\"end\" x=\"248.02\" y=\"52.02\">1</text>"));
    assert!(!hidden.contains("<text"));
}

#[test]
fn narrow_slices_keep_their_arc_but_drop_the_label() {
    let markup = render(
        ChartWidget::pie()
            .series(ChartSeries::new("Most", [99.0]))
            .series(ChartSeries::new("Sliver", [1.0]))
            .slice_labels(SliceLabels::Percent),
    );

    assert_eq!(markup.matches("<circle ").count(), 2);
    assert_eq!(markup.matches("<text ").count(), 1);
    assert!(markup.contains(">99%</text>"));
    assert!(markup.contains("<title>Sliver: 1 (1%)</title>"));
}

#[test]
fn zero_and_negative_slices_take_no_room_and_all_zero_data_is_empty() {
    let partial = render(
        ChartWidget::pie()
            .series(ChartSeries::new("Paid", [5.0]))
            .series(ChartSeries::new("Refunded", [0.0, -3.0])),
    );
    let zero = render(
        ChartWidget::pie()
            .series(ChartSeries::new("Paid", [0.0]))
            .series(ChartSeries::new("Free", [-1.0]))
            .empty_message("Nothing sold"),
    );

    assert_eq!(partial.matches("<circle ").count(), 1);
    assert!(partial.contains("stroke-dasharray=\"282.12 0\""));
    assert!(!partial.contains("<title>Refunded"));
    assert!(zero.contains("<p class=\"kxed-chart-empty\">Nothing sold</p>"));
    assert!(!zero.contains("<svg"));
}

#[test]
fn non_finite_values_never_reach_an_attribute_or_a_label() {
    let extremes = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.0];
    for kind in [ChartKind::Pie, ChartKind::Doughnut] {
        for labels in [SliceLabels::Percent, SliceLabels::Value] {
            let markup = render(
                ChartWidget::make(kind)
                    .series(ChartSeries::new("A", extremes))
                    .series(ChartSeries::new("B", [f64::NAN]))
                    .slice_labels(labels),
            );
            assert!(markup.contains("<svg"), "{kind:?} lost its figure");
            assert!(
                !markup.contains("NaN") && !markup.contains("inf"),
                "{markup}"
            );
            assert!(markup.contains("(100%)</title>"));
        }
    }
    let overflow = render(
        ChartWidget::pie()
            .series(ChartSeries::new("A", [f64::MAX]))
            .series(ChartSeries::new("B", [f64::MAX])),
    );
    assert!(overflow.contains("No data"));
    assert!(!overflow.contains("<svg"));
}

#[test]
fn slice_colors_follow_the_palette_or_a_whitelisted_value_and_text_is_escaped() {
    let markup = render(
        ChartWidget::pie()
            .series(ChartSeries::new("<Paid>", [1.0]).color(Color::Danger))
            .series(ChartSeries::new("Free", [1.0]).css_color("red;position:fixed"))
            .slice_labels(SliceLabels::Percent),
    );

    assert!(
        markup.contains("style=\"stroke-width:89.8;stroke-linecap:butt;color:var(--kxed-danger)\"")
    );
    assert!(markup.contains("data-series=\"1\" r=\"44.9\""));
    assert!(!markup.contains("position:fixed"));
    assert!(markup.contains("<title>&lt;Paid&gt;: 1 (50%)</title>"));
    assert!(markup.contains("aria-label=\"Pie chart: &lt;Paid&gt;, Free\""));
    assert!(markup.contains("<span class=\"kxed-chart-legend-label\">&lt;Paid&gt;</span></li>"));
    assert!(!markup.contains("<Paid>"));
}
