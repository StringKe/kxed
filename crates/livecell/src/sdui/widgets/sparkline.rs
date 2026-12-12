//! 统计块底部的迷你图：折线、面积、柱与进度条。前三种是随卡片横向铺满的 SVG，坐标全部由服务端算好；进度条是一根 HTML 轨道，宽度就是百分比。

use super::geometry::{Bounds, Plot};
use super::svg;
use crate::sdui::feedback::clamp_percent;
use crate::sdui::schema::ElementKind;
use crate::sdui::HtmlBuffer;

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

/// 检查是否存在可渲染的有限取值。
pub(super) fn has_content(visual: &Visual) -> bool {
    match visual {
        Visual::Line(points) | Visual::Area(points) => points.iter().any(|v| v.is_finite()),
        Visual::Bars(values) => Bounds::of(values.iter().copied()).is_some(),
        Visual::Meter(_) => true,
    }
}

/// 没有任何有限取值时不产出图形，空图形只会在卡片里留一块无解释的空白。
pub(super) fn render(visual: &Visual, buf: &mut HtmlBuffer) {
    match visual {
        Visual::Line(points) => curve(points, false, buf),
        Visual::Area(points) => curve(points, true, buf),
        Visual::Bars(values) => bars(values, buf),
        Visual::Meter(percent) => meter(*percent, buf),
    }
}

fn curve(chart: &[f64], filled: bool, buf: &mut HtmlBuffer) {
    let Some(bounds) = Bounds::of(chart.iter().copied()).map(Bounds::padded) else {
        return;
    };
    let plot = Plot::new(SPARK_WIDTH, SPARK_HEIGHT, bounds).with_insets(2.0, 4.0, 2.0, 4.0);
    let points: Vec<(f64, f64)> = chart
        .iter()
        .enumerate()
        .filter(|(_, value)| value.is_finite())
        .map(|(index, value)| (plot.x(index, chart.len()), plot.y(*value)))
        .collect();
    if points.is_empty() {
        return;
    }
    svg::write_root_open(
        buf,
        SPARK_WIDTH,
        SPARK_HEIGHT,
        "none",
        ElementKind::STAT_CHART.default_classes(),
    );
    match points.as_slice() {
        [] => {}
        [(x, y)] => svg::write_circle(buf, *x, *y, 2.5, "fill:currentcolor"),
        [(first, _), .., (last, _)] => {
            if filled {
                let floor = plot.bottom();
                let outline: String = points
                    .iter()
                    .map(|(x, y)| format!("L{} {}", svg::svg_number(*x), svg::svg_number(*y)))
                    .collect();
                let commands = format!(
                    "M{} {}{outline}L{} {}Z",
                    svg::svg_number(*first),
                    svg::svg_number(floor),
                    svg::svg_number(*last),
                    svg::svg_number(floor),
                );
                svg::write_path(buf, &commands, "kxed-stat-area");
            }
            svg::write_polyline(buf, &points);
        }
    }
    buf.push_static("</svg>");
}

fn bars(values: &[f64], buf: &mut HtmlBuffer) {
    let Some(bounds) = Bounds::of(values.iter().copied()).map(|b| b.including_zero().padded())
    else {
        return;
    };
    let plot = Plot::new(SPARK_WIDTH, SPARK_HEIGHT, bounds).with_insets(2.0, 4.0, 2.0, 2.0);
    let base = plot.baseline();
    svg::write_root_open(
        buf,
        SPARK_WIDTH,
        SPARK_HEIGHT,
        "none",
        ElementKind::STAT_CHART.default_classes(),
    );
    for (index, value) in values.iter().enumerate() {
        if !value.is_finite() {
            continue;
        }
        let (start, band) = plot.band(index, values.len());
        let width = band * BAR_FILL;
        let top = plot.y(*value).min(base);
        let height = (plot.y(*value) - base).abs().max(1.0);
        svg::write_rect(
            buf,
            start + (band - width) / 2.0,
            top,
            width,
            height,
            "kxed-stat-bar",
        );
    }
    buf.push_static("</svg>");
}

fn meter(percent: f64, buf: &mut HtmlBuffer) {
    buf.push_static("<div class=\"kxed-stat-meter\" aria-hidden=\"true\"><span style=\"inline-size:");
    buf.push_attr_escaped(&format!("{:.1}%", clamp_percent(percent)));
    buf.push_static("\"></span></div>");
}
