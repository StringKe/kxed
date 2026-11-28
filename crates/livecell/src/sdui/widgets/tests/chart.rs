//! 图表：四种图形的坐标、坐标轴、图例、空态与非有限取值。

use crate::sdui::widgets::{ChartKind, ChartSeries, ChartWidget};
use crate::sdui::Color;

fn render(chart: ChartWidget) -> String {
    chart.render().into_string()
}

fn one(kind: ChartKind, points: [f64; 2]) -> String {
    render(ChartWidget::make(kind).series(ChartSeries::new("Revenue", points)))
}

#[test]
fn bars_grow_from_the_baseline_on_both_sides() {
    let markup = one(ChartKind::Bar, [3.0, -2.0]);

    assert!(markup.contains(
        "<g class=\"kxed-chart-series\" data-series=\"0\" style=\"fill:currentcolor;stroke:none\">"
    ));
    assert!(markup.contains("<rect height=\"117.6\" width=\"209.52\" x=\"86.74\" y=\"14\">"));
    assert!(markup.contains("<rect height=\"78.4\" width=\"209.52\" x=\"377.74\" y=\"131.6\">"));
    assert!(markup.contains("<line x1=\"46\" x2=\"628\" y1=\"131.6\" y2=\"131.6\">"));
}

#[test]
fn a_line_series_becomes_one_polyline_over_the_shared_x_axis() {
    let markup = render(
        ChartWidget::make(ChartKind::Line).series(ChartSeries::new("Revenue", [1.0, 2.0, 3.0])),
    );

    assert!(markup.contains(
        "<polyline class=\"kxed-chart-series\" data-series=\"0\" points=\"46,210 337,112 628,14\">"
    ));
    assert!(!markup.contains("<path"));
}

#[test]
fn an_area_series_closes_its_path_down_to_the_baseline() {
    let markup = one(ChartKind::Area, [1.0, 3.0]);

    assert!(markup.contains("<path d=\"M 46 144.67 L 628 14 L 628 210 L 46 210 Z\" style=\"fill-opacity:0.18;stroke:none\">"));
    assert!(markup.contains("<polyline points=\"46,144.67 628,14\" style=\"fill:none\">"));
    assert!(markup.contains("style=\"fill:currentcolor\""));
}

#[test]
fn a_single_point_series_draws_a_marker_because_one_point_has_no_segment() {
    let markup =
        render(ChartWidget::make(ChartKind::Line).series(ChartSeries::new("Revenue", [5.0])));

    assert!(markup.contains("<circle class=\"kxed-chart-series\" cx=\"337\" cy=\"112\" data-series=\"0\" r=\"3\" style=\"fill:currentcolor;stroke:none\">"));
    assert!(!markup.contains("<polyline"));
}

#[test]
fn doughnut_slices_split_the_ring_by_share() {
    let markup = render(
        ChartWidget::make(ChartKind::Doughnut)
            .series(ChartSeries::new("Paid", [3.0]))
            .series(ChartSeries::new("Free", [1.0])),
    );

    assert!(markup.contains("<g transform=\"rotate(-90 320 120)\">"));
    assert!(markup.contains("stroke-dasharray=\"361.91 120.64\" stroke-dashoffset=\"0\""));
    assert!(markup.contains("stroke-dasharray=\"120.64 361.91\" stroke-dashoffset=\"120.64\""));
    assert!(markup.contains("style=\"stroke-width:26;stroke-linecap:butt\""));
    assert!(markup.contains("cx=\"320\" cy=\"120\" data-series=\"1\" r=\"76.8\""));
}

#[test]
fn the_top_tick_carries_a_dashed_grid_line_under_the_baseline() {
    let markup = one(ChartKind::Line, [1.0, 3.0]);

    let grid = markup
        .find("<line class=\"kxed-chart-grid\" x1=\"46\" x2=\"628\" y1=\"14\" y2=\"14\">")
        .expect("grid line at the top tick");
    let baseline = markup.find("<line x1=\"46\"").expect("baseline");
    assert!(grid < baseline);
}

#[test]
fn zero_values_still_ground_a_bar_instead_of_dividing_by_zero() {
    let markup = one(ChartKind::Bar, [0.0, 0.0]);

    assert_eq!(markup.matches("height=\"0\"").count(), 2);
    assert!(markup.contains("<line x1=\"46\" x2=\"628\" y1=\"112\" y2=\"112\">"));
}

#[test]
fn the_svg_shell_scales_with_the_card_and_names_itself_for_screen_readers() {
    let markup = one(ChartKind::Bar, [1.0, 2.0]);

    assert!(markup.contains("<svg class=\"kxed-chart-svg\" role=\"img\" aria-label=\"Bar chart: Revenue\" preserveAspectRatio=\"xMidYMid meet\" viewBox=\"0 0 640 240\""));
    assert!(!markup.contains("width=\"640\""));
    assert!(!markup.contains("height=\"240\""));
    assert_eq!(
        ChartKind::Doughnut.label(&crate::sdui::ClosureCtx::empty()),
        "Doughnut chart"
    );
    assert_eq!(ChartWidget::make(ChartKind::Area).kind(), ChartKind::Area);
}

#[test]
fn axis_ticks_are_thinned_out_and_escaped() {
    let points: Vec<f64> = (0..20).map(f64::from).collect();
    let labels: Vec<String> = (0..20).map(|index| format!("<w{index}>")).collect();
    let markup = render(
        ChartWidget::make(ChartKind::Line)
            .series(ChartSeries::new("Revenue", points))
            .labels(labels),
    );

    assert_eq!(markup.matches("text-anchor=\"middle\"").count(), 7);
    assert!(markup.contains(">&lt;w0&gt;</text>"));
    assert!(markup.contains(">&lt;w18&gt;</text>"));
    assert!(!markup.contains("<w0>"));
    assert!(markup.contains("<text text-anchor=\"end\" x=\"40\" y=\"18\">19</text>"));
    assert!(markup.contains("<text text-anchor=\"end\" x=\"40\" y=\"214\">0</text>"));
}

#[test]
fn empty_data_renders_a_message_rather_than_an_empty_svg() {
    let blank = render(ChartWidget::make(ChartKind::Bar).empty_message("Nothing yet"));
    let unusable = render(
        ChartWidget::make(ChartKind::Line)
            .series(ChartSeries::new("Revenue", [f64::NAN, f64::INFINITY])),
    );
    let hollow = render(
        ChartWidget::make(ChartKind::Doughnut).series(ChartSeries::new("Paid", [0.0, -4.0])),
    );

    assert!(blank.contains("<p class=\"kxed-chart-empty\">Nothing yet</p>"));
    assert!(!blank.contains("<svg"));
    assert!(unusable.contains("<p class=\"kxed-chart-empty\">No data</p>"));
    assert!(!unusable.contains("<svg"));
    assert!(hollow.contains("No data"));
    assert!(!hollow.contains("<circle"));
}

#[test]
fn series_colors_come_from_the_palette_index_or_a_whitelisted_value() {
    let markup = render(
        ChartWidget::make(ChartKind::Line).all_series((0..14).map(|index| {
            ChartSeries::new(
                format!("s{index}"),
                [f64::from(index), f64::from(index) + 1.0],
            )
        })),
    );
    let picked = render(
        ChartWidget::make(ChartKind::Line)
            .series(ChartSeries::new("Semantic", [1.0, 2.0]).color(Color::Danger))
            .series(ChartSeries::new("Custom", [2.0, 3.0]).css_color("#0f0"))
            .series(ChartSeries::new("Rejected", [3.0, 4.0]).css_color("red;position:fixed")),
    );

    assert!(markup.contains("data-series=\"11\""));
    assert!(!markup.contains("data-series=\"12\""));
    assert_eq!(markup.matches("data-series=\"0\"").count(), 4);
    assert!(picked.contains("style=\"color:var(--kxed-danger)\""));
    assert!(picked.contains("style=\"color:#0f0\""));
    assert!(!picked.contains("position:fixed"));
}

#[test]
fn the_legend_lists_named_series_and_can_be_switched_off() {
    let with_legend = render(
        ChartWidget::make(ChartKind::Bar)
            .series(ChartSeries::new("Paid", [1.0]).color(Color::Primary))
            .series(ChartSeries::new("Free", [2.0])),
    );
    let without = render(
        ChartWidget::make(ChartKind::Bar)
            .series(ChartSeries::new("Paid", [1.0]))
            .without_legend(),
    );
    let unnamed = render(ChartWidget::make(ChartKind::Bar).series(ChartSeries::new("", [1.0])));

    assert!(with_legend.contains("<ul class=\"kxed-chart-legend\">"));
    assert!(with_legend.contains("<li class=\"kxed-chart-legend-item\" data-series=\"0\" style=\"color:var(--kxed-primary)\"><span class=\"kxed-chart-legend-label\">Paid</span></li>"));
    assert!(with_legend.contains("<li class=\"kxed-chart-legend-item\" data-series=\"1\"><span class=\"kxed-chart-legend-label\">Free</span></li>"));
    assert!(!without.contains("kxed-chart-legend"));
    assert!(!unnamed.contains("kxed-chart-legend"));
}

#[test]
fn non_finite_and_extreme_points_never_reach_an_svg_attribute() {
    let extremes = [f64::NAN, f64::INFINITY, f64::MAX, f64::MIN, 1.0];
    for kind in [
        ChartKind::Bar,
        ChartKind::Line,
        ChartKind::Area,
        ChartKind::Doughnut,
    ] {
        let markup = render(ChartWidget::make(kind).series(ChartSeries::new("Revenue", extremes)));
        assert!(markup.contains("<svg"), "{kind:?} lost its figure");
        for token in ["NaN", "inf"] {
            assert!(!markup.contains(token), "{kind:?} leaked {token}");
        }
    }
    let ticks = render(ChartWidget::make(ChartKind::Bar).series(ChartSeries::new("R", extremes)));
    assert!(ticks.contains(">1.80e308</text>"));
    assert!(ticks.contains(">-1.80e308</text>"));
}

#[test]
fn every_chart_kind_draws_its_own_svg_element() {
    for (kind, element) in [
        (ChartKind::Bar, "<rect "),
        (ChartKind::Line, "<polyline "),
        (ChartKind::Area, "<path "),
        (ChartKind::Doughnut, "<circle "),
    ] {
        let markup = one(kind, [1.0, 3.0]);

        assert!(markup.contains("<svg "), "{kind:?} produced no figure");
        assert!(markup.contains(element), "{kind:?} is missing {element}");
        assert!(markup.contains(&format!(
            "aria-label=\"{}: Revenue\"",
            kind.label(&crate::sdui::ClosureCtx::empty())
        )));
    }
}

#[test]
fn the_legend_and_the_figure_label_carry_one_entry_per_named_series() {
    let markup = render(
        ChartWidget::make(ChartKind::Line).all_series((0..3).map(|index| {
            ChartSeries::new(
                format!("<s{index}>"),
                [f64::from(index), f64::from(index) + 1.0],
            )
        })),
    );

    assert_eq!(
        markup.matches("class=\"kxed-chart-legend-item\"").count(),
        3
    );
    assert_eq!(markup.matches("<polyline ").count(), 3);
    assert!(markup.contains("aria-label=\"Line chart: &lt;s0&gt;, &lt;s1&gt;, &lt;s2&gt;\""));
    assert!(markup.contains(">&lt;s0&gt;</span></li>"));
    assert!(!markup.contains("<s0>"));
}
