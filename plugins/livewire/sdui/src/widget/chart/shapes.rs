//! 四种图形的 SVG 形状。坐标全部由 `Plot` 算好，这里只负责把它们写成元素，
//! 并让序列颜色落在 CSS 的序号调色板或白名单自定义色上。

use super::ChartSeries;
use crate::schema::ElementKind;
use crate::widget::color::with_color;
use crate::widget::geometry::Plot;
use crate::widget::svg;
use crate::{Html, HtmlElement, ToHtml};

/// 调色板容量。CSS 只定义了 5 组序号颜色，超出后循环取色。
pub(super) const PALETTE: usize = 5;

/// 同一刻度带宽里留给柱体的比例，剩下的是相邻刻度之间的间隙。
const BAR_FILL: f64 = 0.72;

/// 单点序列的标记半径。一个点画不出线段，不画标记就等于数据凭空消失。
const POINT_RADIUS: f64 = 3.0;

/// 面积填充的不透明度。填充压得住底纹，又不至于盖掉叠在上面的另一条序列。
const AREA_OPACITY: &str = "0.18";

/// 环宽与半径占短边的比例。
const RING_WIDTH: f64 = 26.0;
const RING_RATIO: f64 = 0.32;

/// 给形状挂上序列 class、序号与颜色。序号同时写进 `data-series`，
/// 柱状图一条序列有多个 `<rect>`，只靠兄弟次序取色会串色。
fn series_element(
    element: HtmlElement,
    index: usize,
    series: &ChartSeries,
    declarations: &str,
) -> Html {
    let element = element
        .class(ElementKind::CHART_SERIES.default_classes())
        .data("series", (index % PALETTE).to_string());
    match with_color(declarations, series.color_value()) {
        Some(style) => element.attr("style", style).to_html(),
        None => element.to_html(),
    }
}

fn mapped(plot: &Plot, series: &ChartSeries, count: usize) -> Vec<(f64, f64)> {
    series
        .points()
        .iter()
        .enumerate()
        .filter(|(_, value)| value.is_finite())
        .map(|(index, value)| (plot.x(index, count), plot.y(*value)))
        .collect()
}

/// 柱：同一刻度下多条序列并排。负值从基线向下长，高度取绝对值。
pub(super) fn bars(plot: &Plot, series: &[ChartSeries], count: usize) -> Vec<Html> {
    let lanes = series.len().max(1);
    let baseline = plot.baseline();
    series
        .iter()
        .enumerate()
        .map(|(lane, one)| {
            let mut group = svg::group();
            for (index, value) in one.points().iter().enumerate() {
                if !value.is_finite() {
                    continue;
                }
                let (start, band) = plot.band(index, count);
                let inner = band * BAR_FILL;
                let slot = inner / lanes as f64;
                let x = start + (band - inner) / 2.0 + slot * lane as f64;
                let y = plot.y(*value);
                group = group.child(svg::rect(x, y.min(baseline), slot, (baseline - y).abs()));
            }
            series_element(group, lane, one, "fill:currentcolor;stroke:none")
        })
        .collect()
}

/// 折线与面积。`filled` 时额外画一段闭合到基线的 `<path>` 作为填充。
pub(super) fn line(
    plot: &Plot,
    lane: usize,
    series: &ChartSeries,
    count: usize,
    filled: bool,
) -> Option<Html> {
    let points = mapped(plot, series, count);
    match points.as_slice() {
        [] => None,
        [(x, y)] => Some(series_element(
            svg::circle(*x, *y, POINT_RADIUS),
            lane,
            series,
            "fill:currentcolor;stroke:none",
        )),
        _ if filled => {
            let group = svg::group()
                .child(
                    svg::path(area_path(&points, plot.baseline()))
                        .attr("style", format!("fill-opacity:{AREA_OPACITY};stroke:none")),
                )
                .child(svg::polyline(&points).attr("style", "fill:none"));
            Some(series_element(group, lane, series, "fill:currentcolor"))
        }
        _ => Some(series_element(svg::polyline(&points), lane, series, "")),
    }
}

fn area_path(points: &[(f64, f64)], baseline: f64) -> String {
    let mut commands = String::new();
    for (index, (x, y)) in points.iter().enumerate() {
        let command = if index == 0 { 'M' } else { 'L' };
        commands.push_str(&format!(
            "{command} {} {} ",
            svg::svg_number(*x),
            svg::svg_number(*y)
        ));
    }
    let first = points.first().map_or(0.0, |point| point.0);
    let last = points.last().map_or(0.0, |point| point.0);
    commands.push_str(&format!(
        "L {} {} L {} {} Z",
        svg::svg_number(last),
        svg::svg_number(baseline),
        svg::svg_number(first),
        svg::svg_number(baseline)
    ));
    commands
}

/// 环：每条序列是一片，大小取序列内正数之和。总量为零时不画环，交给空态说明。
pub(super) fn doughnut(width: f64, height: f64, series: &[ChartSeries]) -> Option<Html> {
    let totals: Vec<f64> = series.iter().map(ChartSeries::total).collect();
    let sum: f64 = totals.iter().sum();
    if !sum.is_finite() || sum <= 0.0 {
        return None;
    }
    let (cx, cy) = (width / 2.0, height / 2.0);
    let radius = width.min(height) * RING_RATIO;
    let circumference = std::f64::consts::TAU * radius;
    let style = format!(
        "stroke-width:{};stroke-linecap:butt",
        svg::svg_number(RING_WIDTH)
    );
    let mut consumed = 0.0;
    let mut ring = svg::group().attr(
        "transform",
        // 描边从 3 点钟方向起步，逆时针转四分之一圈让第一片从 12 点开始。
        format!(
            "rotate(-90 {} {})",
            svg::svg_number(cx),
            svg::svg_number(cy)
        ),
    );
    for (lane, (one, total)) in series.iter().zip(&totals).enumerate() {
        let ratio = total / sum;
        if !ratio.is_finite() || ratio <= 0.0 {
            continue;
        }
        let length = circumference * ratio;
        let arc = svg::circle(cx, cy, radius)
            .attr(
                "stroke-dasharray",
                format!(
                    "{} {}",
                    svg::svg_number(length),
                    svg::svg_number(circumference - length)
                ),
            )
            .attr(
                "stroke-dashoffset",
                svg::svg_number(if consumed > 0.0 {
                    circumference * (1.0 - consumed)
                } else {
                    0.0
                }),
            );
        ring = ring.child(series_element(arc, lane, one, &style));
        consumed += ratio;
    }
    Some(ring.to_html())
}
