//! 等价数据表：读屏语义、下钻按钮与行数上限。

use super::attribute;
use crate::RenderSsrExt;
use crate::sdui::widgets::tests::strip_kx_anchors;
use crate::sdui::widgets::{
    ChartKind, ChartSeries, ChartWidget, HeatmapOverlay, HeatmapPoint, SankeyLink, SankeyNode,
};

fn render(view: impl RenderSsrExt) -> String {
    strip_kx_anchors(&view.render_to_string())
}

fn rows(html: &str) -> usize {
    html.matches("<th scope=\"row\">").count()
}

#[test]
fn chart_names_its_container_and_lists_points_in_a_named_table_outside_the_image() {
    let html = render(
        ChartWidget::funnel()
            .series(ChartSeries::new("Visit", [1000.0]))
            .series(ChartSeries::new("Paid", [100.0])),
    );

    assert_eq!(
        attribute(&html, "aria-description"),
        Some("2 data points, listed in the table below the chart")
    );
    assert!(html.contains("<details class=\"kxed-chart-data\">"));
    assert!(
        html.contains("<caption class=\"kxed-sr-only\">Funnel chart: Visit, Paid</caption>"),
        "{html}"
    );
    assert!(html.contains("<th scope=\"col\">Item</th>"));
    assert!(html.contains("<td>1000</td>"));
    assert!(!html.contains("kxed-chart-drill"));
}

#[test]
fn drillable_points_are_buttons_that_send_the_click_payload() {
    let html = render(
        ChartWidget::heatmap()
            .id("hm")
            .labels(["00h"])
            .series(ChartSeries::new("Mon", [7.0]))
            .on_click("drill"),
    );

    assert!(html.contains("aria-label=\"00h, Mon, 7\""), "{html}");
    assert!(html.contains("data-livecell-click=\"drill\""));
    assert!(html.contains("&quot;name&quot;:&quot;00h&quot;"), "{html}");
    assert!(html.contains("&quot;island&quot;:&quot;hm&quot;"));
}

#[test]
fn sankey_nodes_become_rows_only_when_drillable() {
    let chart = || {
        ChartWidget::sankey()
            .sankey_nodes([SankeyNode::new("a", "Ads"), SankeyNode::new("b", "Buy")])
            .sankey_links([SankeyLink::new("a", "b", 3.0)])
    };

    assert_eq!(rows(&render(chart())), 1);
    assert_eq!(rows(&render(chart().on_click("drill"))), 3);
}

#[test]
fn long_tables_are_capped_and_say_so() {
    let html = render(
        ChartWidget::make(ChartKind::Line).series(ChartSeries::new("n", (0..600).map(f64::from))),
    );

    assert_eq!(rows(&html), 500);
    assert!(html.contains("Only the first 500 rows are listed"));
}

#[test]
fn page_heatmap_is_a_named_group_with_a_point_table() {
    let html = render(
        HeatmapOverlay::make("clicks")
            .on_point_click("inspect")
            .points([HeatmapPoint::new(4.0, 8.0, 2.0).label("CTA")]),
    );

    assert!(
        html.contains("role=\"group\" aria-label=\"Page heatmap\""),
        "{html}"
    );
    assert!(html.contains("<th scope=\"col\">Position</th>"));
    assert!(html.contains("<td>4, 8</td>"));
    assert!(html.contains("aria-label=\"CTA, 4, 8, 2\""));
    assert!(html.contains("data-livecell-click=\"inspect\""));
}
