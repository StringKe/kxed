//! 统计块里的 sparkline：一条随卡片横向铺满的折线，坐标全部由服务端算好。

use super::geometry::{Bounds, Plot};
use super::svg;
use crate::schema::ElementKind;
use crate::{Html, ToHtml};

/// sparkline 的 viewBox。CSS 已经固定它的显示高度与 100% 宽度，
/// 这里只需要一个够密的坐标网格，`preserveAspectRatio` 关掉等比后横向铺满卡片。
const SPARK_WIDTH: f64 = 240.0;
const SPARK_HEIGHT: f64 = 48.0;

/// 没有任何有限取值时不产出 SVG，空图形只会在卡片里留一块无解释的空白。
pub(super) fn sparkline(chart: &[f64]) -> Option<Html> {
    let bounds = Bounds::of(chart.iter().copied())?.padded();
    let plot = Plot::new(SPARK_WIDTH, SPARK_HEIGHT, bounds).with_insets(2.0, 4.0, 2.0, 4.0);
    let points: Vec<(f64, f64)> = chart
        .iter()
        .enumerate()
        .filter(|(_, value)| value.is_finite())
        .map(|(index, value)| (plot.x(index, chart.len()), plot.y(*value)))
        .collect();
    let shape = match points.as_slice() {
        [] => return None,
        [(x, y)] => svg::circle(*x, *y, 2.5).attr("style", "fill:currentcolor"),
        _ => svg::polyline(&points)
            .attr("fill", "none")
            .attr("stroke", "currentcolor")
            .attr("stroke-width", "2")
            .attr("stroke-linecap", "round")
            .attr("stroke-linejoin", "round")
            // viewBox 被横向拉伸，不锁住笔画宽度的话线条会跟着变粗。
            .attr("vector-effect", "non-scaling-stroke"),
    };
    Some(
        svg::root(SPARK_WIDTH, SPARK_HEIGHT, "none")
            .class(ElementKind::STAT_CHART.default_classes())
            .aria("hidden", "true")
            .child(shape)
            .to_html(),
    )
}
