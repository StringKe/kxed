//! 统计块底部的迷你图：折线、面积、柱与进度条。前三种是随卡片横向铺满的 SVG，坐标全部由服务端算好；进度条是一根 HTML 轨道，宽度就是百分比。

use super::geometry::{Bounds, Plot};
use super::svg;
use crate::sdui::feedback::clamp_percent;
use crate::sdui::schema::ElementKind;
use crate::sdui::{Html, HtmlDiv, HtmlElement, HtmlSpan, ToHtml};

/// 迷你图的 viewBox。CSS 已经固定它的显示高度与 100% 宽度，这里只需要一个够密的坐标网格，`preserveAspectRatio` 关掉等比后横向铺满卡片。
const SPARK_WIDTH: f64 = 240.0;
const SPARK_HEIGHT: f64 = 48.0;
/// 柱占带宽的比例，剩下的留给柱间空隙。
const BAR_FILL: f64 = 0.62;

/// 统计块底部迷你图的形态，取值都是已经算好的数。
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Visual {
    Line(Vec<f64>),
    Area(Vec<f64>),
    Bars(Vec<f64>),
    Meter(f64),
}

/// 没有任何有限取值时不产出图形，空图形只会在卡片里留一块无解释的空白。
pub(super) fn render(visual: &Visual) -> Option<Html> {
    match visual {
        Visual::Line(points) => curve(points, false),
        Visual::Area(points) => curve(points, true),
        Visual::Bars(values) => bars(values),
        Visual::Meter(percent) => Some(meter(*percent)),
    }
}

fn frame(shape: Vec<HtmlElement>) -> Html {
    shape
        .into_iter()
        .fold(
            svg::root(SPARK_WIDTH, SPARK_HEIGHT, "none")
                .class(ElementKind::STAT_CHART.default_classes())
                .aria("hidden", "true"),
            |root, shape| root.child(shape),
        )
        .to_html()
}

fn curve(chart: &[f64], filled: bool) -> Option<Html> {
    let bounds = Bounds::of(chart.iter().copied())?.padded();
    let plot = Plot::new(SPARK_WIDTH, SPARK_HEIGHT, bounds).with_insets(2.0, 4.0, 2.0, 4.0);
    let points: Vec<(f64, f64)> = chart
        .iter()
        .enumerate()
        .filter(|(_, value)| value.is_finite())
        .map(|(index, value)| (plot.x(index, chart.len()), plot.y(*value)))
        .collect();
    let mut shapes = Vec::new();
    match points.as_slice() {
        [] => return None,
        [(x, y)] => shapes.push(svg::circle(*x, *y, 2.5).attr("style", "fill:currentcolor")),
        [(first, _), .., (last, _)] => {
            if filled {
                let floor = plot.bottom();
                let outline: String = points
                    .iter()
                    .map(|(x, y)| format!("L{} {}", svg::svg_number(*x), svg::svg_number(*y)))
                    .collect();
                shapes.push(
                    svg::path(format!(
                        "M{} {}{outline}L{} {}Z",
                        svg::svg_number(*first),
                        svg::svg_number(floor),
                        svg::svg_number(*last),
                        svg::svg_number(floor),
                    ))
                    .class("kxed-stat-area"),
                );
            }
            shapes.push(
                svg::polyline(&points)
                    .attr("fill", "none")
                    .attr("stroke", "currentcolor")
                    .attr("stroke-width", "2")
                    .attr("stroke-linecap", "round")
                    .attr("stroke-linejoin", "round")
                    // viewBox 被横向拉伸，不锁住笔画宽度的话线条会跟着变粗。
                    .attr("vector-effect", "non-scaling-stroke"),
            );
        }
    }
    Some(frame(shapes))
}

fn bars(values: &[f64]) -> Option<Html> {
    let bounds = Bounds::of(values.iter().copied())?
        .including_zero()
        .padded();
    let plot = Plot::new(SPARK_WIDTH, SPARK_HEIGHT, bounds).with_insets(2.0, 4.0, 2.0, 2.0);
    let base = plot.baseline();
    let shapes = values
        .iter()
        .enumerate()
        .filter(|(_, value)| value.is_finite())
        .map(|(index, value)| {
            let (start, band) = plot.band(index, values.len());
            let width = band * BAR_FILL;
            let top = plot.y(*value).min(base);
            let height = (plot.y(*value) - base).abs().max(1.0);
            svg::rect(start + (band - width) / 2.0, top, width, height).class("kxed-stat-bar")
        })
        .collect();
    Some(frame(shapes))
}

fn meter(percent: f64) -> Html {
    HtmlDiv::new()
        .class("kxed-stat-meter")
        .aria("hidden", "true")
        .child(HtmlSpan::new().attr(
            "style",
            format!("inline-size:{:.1}%", clamp_percent(percent)),
        ))
        .to_html()
}
