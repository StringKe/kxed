//! 统计卡片：语义色、图标与 sparkline 的边界取值。

use crate::sdui::widgets::{Stat, StatWidget};
use crate::sdui::{Color, PreEscaped};

fn markup(stat: Stat) -> String {
    super::strip_kx_anchors(&StatWidget::make().stat(stat).render_to_string())
}

#[test]
fn stat_renders_label_value_description_icon_and_semantic_color() {
    let rendered = markup(
        Stat::make("Signups", "1,204")
            .description("+12% vs last week")
            .icon(PreEscaped("<svg></svg>".to_string()))
            .color(Color::Success),
    );

    assert!(rendered.contains("class=\"kxed-stat-grid\""));
    assert!(rendered.contains(
        "style=\"color:var(--kxed-success-text);--kxed-stat-accent:var(--kxed-success-text)\""
    ));
    assert!(rendered.contains("<span class=\"kxed-stat-label\" title=\"Signups\">Signups</span>"));
    assert!(rendered.contains("<span class=\"kxed-stat-value\">1,204</span>"));
    assert!(rendered.contains("<span class=\"kxed-stat-description\">+12% vs last week</span>"));
    // 图标块紧跟指标名，读屏跳过。
    let icon = rendered
        .find("class=\"kxed-stat-icon\" aria-hidden=\"true\"")
        .expect("icon");
    assert!(icon < rendered.find("kxed-stat-value").expect("value"));
}

#[test]
fn the_sparkline_sits_below_the_value_and_the_description() {
    let rendered = markup(
        Stat::make("Signups", "3")
            .description("vs last week")
            .chart([1.0, 2.0]),
    );

    let value = rendered.find("kxed-stat-value").expect("value");
    let chart = rendered.find("kxed-stat-chart").expect("chart");
    let note = rendered.find("kxed-stat-description").expect("note");
    assert!(value < note && note < chart);
}

#[test]
fn a_drill_down_url_links_the_label_and_unsafe_urls_stay_plain_text() {
    let linked = markup(Stat::make("Orders", "12").url("/orders?status=open"));
    let rejected = markup(Stat::make("Orders", "12").url("javascript:alert(1)"));

    assert!(
        linked.contains(
            "<span class=\"kxed-stat-label\" title=\"Orders\"><a class=\"kxed-stat-link\""
        )
    );
    assert!(linked.contains("href=\"/orders?status=open\""));
    assert!(linked.contains("data-livecell-navigate"));
    // 下钻箭头是链接后面的装饰图标，不进链接的可访问名。
    assert!(
        linked.contains(">Orders</a><span class=\"kxed-stat-link-icon\" aria-hidden=\"true\"><svg")
    );
    assert!(rejected.contains("<span class=\"kxed-stat-label\" title=\"Orders\">Orders</span>"));
    assert!(!rejected.contains("javascript:"));
}

#[test]
fn a_stat_without_a_color_leaves_the_card_style_alone() {
    let rendered = markup(Stat::make("Signups", "0"));

    assert!(rendered.contains("<div class=\"kxed-stat\">"), "{rendered}");
    assert!(!rendered.contains("kxed-stat-chart"));
}

#[test]
fn sparkline_maps_points_onto_the_spark_view_box() {
    let rendered = markup(Stat::make("Signups", "3").chart([0.0, 4.0, 2.0]));

    assert!(rendered.contains("class=\"kxed-stat-chart\""));
    assert!(rendered.contains("viewBox=\"0 0 240 48\""));
    assert!(rendered.contains("preserveAspectRatio=\"none\""));
    assert!(rendered.contains("vector-effect=\"non-scaling-stroke\""));
    assert!(rendered.contains("points=\"2,44 120,4 238,24\""));
}

#[test]
fn a_single_point_sparkline_falls_back_to_a_marker() {
    let rendered = markup(Stat::make("Signups", "7").chart([7.0]));

    assert!(rendered.contains("d=\"M120 24h0\""), "{rendered}");
    assert!(!rendered.contains("<polyline"));
}

#[test]
fn an_all_zero_sparkline_draws_a_flat_line_instead_of_dividing_by_zero() {
    let rendered = markup(Stat::make("Signups", "0").chart([0.0, 0.0, 0.0]));

    assert!(rendered.contains("points=\"2,24 120,24 238,24\""));
}

#[test]
fn non_finite_and_extreme_sparkline_points_never_reach_the_attributes() {
    let extreme = markup(Stat::make("Signups", "x").chart([
        f64::MIN,
        f64::MAX,
        f64::NAN,
        f64::INFINITY,
        1.0,
    ]));
    let missing = markup(Stat::make("Signups", "x").chart([f64::NAN, f64::NEG_INFINITY]));

    assert!(extreme.contains("<polyline"));
    for token in ["NaN", "inf", "-inf"] {
        assert!(!extreme.contains(token), "extreme sparkline leaked {token}");
    }
    assert!(!missing.contains("<svg"));
    assert!(missing.contains("kxed-stat-chart-empty"));
}

#[test]
fn bars_draw_one_column_per_value_from_the_zero_baseline() {
    let rendered = markup(Stat::make("Orders", "6").bars([0.0, 3.0, 6.0]));

    assert_eq!(rendered.matches("class=\"kxed-stat-bar\"").count(), 3);
    assert!(rendered.contains("kxed-stat-foot"));
    assert!(!rendered.contains("<polyline"));
}

#[test]
fn an_area_is_a_filled_outline_under_the_same_polyline() {
    let rendered = markup(Stat::make("Sales", "9").area([1.0, 4.0, 2.0]));

    assert!(rendered.contains("<path class=\"kxed-stat-area\""));
    assert!(rendered.contains("<polyline"));
}

#[test]
fn a_meter_is_a_rail_filled_to_the_clamped_percentage() {
    let half = markup(Stat::make("Cancelled", "5").meter(49.96));
    let over = markup(Stat::make("Cancelled", "5").meter(180.0));
    let broken = markup(Stat::make("Cancelled", "5").meter(f64::NAN));

    assert!(half.contains("inline-size:50.0%"));
    assert!(over.contains("inline-size:100.0%"));
    assert!(broken.contains("inline-size:0.0%"));
}

#[test]
fn the_footer_closes_the_card_after_the_visual() {
    let rendered = markup(
        Stat::make("Sales", "9")
            .chart([1.0, 2.0])
            .footer("Prev 30 days 8"),
    );

    let chart = rendered.find("kxed-stat-chart").expect("chart");
    let footer = rendered.find("kxed-stat-footer").expect("footer");
    assert!(chart < footer);
    assert!(rendered.contains("<span class=\"kxed-stat-footer\">Prev 30 days 8</span>"));
    let bare = markup(Stat::make("Sales", "9"));
    assert!(!bare.contains("kxed-stat-foot"));
}

#[test]
fn stats_stack_inside_one_card_and_keep_their_own_colors() {
    let rendered = StatWidget::make()
        .stats([
            Stat::make("Open", "3").color(Color::Warning),
            Stat::make("Closed", "9").color(Color::Danger),
        ])
        .render_to_string();

    assert_eq!(rendered.matches("class=\"kxed-stat\"").count(), 2);
    assert!(rendered.contains("--kxed-stat-accent:var(--kxed-warning-text)"));
    assert!(rendered.contains("--kxed-stat-accent:var(--kxed-danger-text)"));
}

#[test]
fn a_divided_group_marks_its_grid() {
    let rendered = StatWidget::make()
        .divided()
        .stat(Stat::make("Open", "3"))
        .render_to_string();

    assert!(rendered.contains("class=\"kxed-stat-grid kxed-stat-divided\""));
}

#[test]
fn negative_points_share_the_view_box_and_empty_data_draws_nothing() {
    let negative = markup(Stat::make("Delta", "-4").chart([-4.0, 0.0, -1.0]));
    let blank = markup(Stat::make("Delta", "0").chart([]));

    assert!(negative.contains("viewBox=\"0 0 240 48\""));
    assert!(negative.contains("points=\"2,44 120,4 238,14\""));
    for token in ["NaN", "inf"] {
        assert!(
            !negative.contains(token),
            "negative sparkline leaked {token}"
        );
    }
    assert!(!blank.contains("<svg"));
    assert!(blank.contains("kxed-stat-chart-empty"));
}
