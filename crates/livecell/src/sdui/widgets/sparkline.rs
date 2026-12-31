//! 统计块底部的迷你图：折线、面积、柱与进度条。前三种是随卡片横向铺满的 SVG，坐标全部由服务端算好；进度条是一根 HTML 轨道，宽度就是百分比。

use super::geometry::{Bounds, Plot};
use super::svg;
use crate::sdui::RenderSink;
use crate::sdui::feedback::clamp_percent;
use crate::sdui::schema::ElementKind;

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
pub(super) fn render(visual: &Visual, sink: &mut RenderSink<'_>) {
    match visual {
        Visual::Line(points) => curve(points, false, sink),
        Visual::Area(points) => curve(points, true, sink),
        Visual::Bars(values) => bars(values, sink),
        Visual::Meter(percent) => meter(*percent, sink),
    }
}

fn curve(chart: &[f64], filled: bool, sink: &mut RenderSink<'_>) {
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
    let view_box = format!(
        "0 0 {} {}",
        svg::svg_number(SPARK_WIDTH),
        svg::svg_number(SPARK_HEIGHT)
    );
    let class = ElementKind::STAT_CHART.default_classes();
    let (Some(&(first, _)), Some(&(last, last_y))) = (points.first(), points.last()) else {
        return;
    };
    // 只有一个点时没有折线，只画末点。
    let line = (points.len() > 1).then(|| svg::points_attr(&points));
    let line_ref = line.as_deref();
    let area_commands = (filled && line.is_some()).then(|| {
        let floor = plot.bottom();
        let outline: String = points
            .iter()
            .map(|(x, y)| format!("L{} {}", svg::svg_number(*x), svg::svg_number(*y)))
            .collect();
        format!(
            "M{} {}{outline}L{} {}Z",
            svg::svg_number(first),
            svg::svg_number(floor),
            svg::svg_number(last),
            svg::svg_number(floor),
        )
    });
    let area_ref = area_commands.as_deref();
    // 末点用零长线段加圆线帽画：`preserveAspectRatio="none"` 会把 <circle> 拉成椭圆。
    let dot = format!("M{} {}h0", svg::svg_number(last), svg::svg_number(last_y));
    sink.render(crate::view! {
        <svg
            xmlns="http://www.w3.org/2000/svg"
            viewBox={&view_box}
            preserveAspectRatio="none"
            class={class}
            aria-hidden="true"
        >
            @if let Some(d) = area_ref {
                <path class="kxed-stat-area" d={d}></path>
            }
            @if let Some(pts) = line_ref {
                <polyline
                    points={pts}
                    fill="none"
                    stroke="currentcolor"
                    stroke-width="2"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                    vector-effect="non-scaling-stroke"
                ></polyline>
            }
            <path
                class="kxed-stat-dot"
                d={&dot}
                stroke="currentcolor"
                stroke-width="7"
                stroke-linecap="round"
                vector-effect="non-scaling-stroke"
            ></path>
        </svg>
    });
}

fn bars(values: &[f64], sink: &mut RenderSink<'_>) {
    let Some(bounds) = Bounds::of(values.iter().copied()).map(|b| b.including_zero().padded())
    else {
        return;
    };
    let plot = Plot::new(SPARK_WIDTH, SPARK_HEIGHT, bounds).with_insets(2.0, 4.0, 2.0, 2.0);
    let base = plot.baseline();
    let view_box = format!(
        "0 0 {} {}",
        svg::svg_number(SPARK_WIDTH),
        svg::svg_number(SPARK_HEIGHT)
    );
    let class = ElementKind::STAT_CHART.default_classes();
    let rects: Vec<(String, String, String, String)> = values
        .iter()
        .enumerate()
        .filter(|(_, value)| value.is_finite())
        .map(|(index, value)| {
            let (start, band) = plot.band(index, values.len());
            let width = band * BAR_FILL;
            let top = plot.y(*value).min(base);
            let height = (plot.y(*value) - base).abs().max(1.0);
            (
                svg::svg_number(start + (band - width) / 2.0),
                svg::svg_number(top),
                svg::svg_number(width.max(0.0)),
                svg::svg_number(height.max(0.0)),
            )
        })
        .collect();
    sink.render(crate::view! {
        <svg
            xmlns="http://www.w3.org/2000/svg"
            viewBox={&view_box}
            preserveAspectRatio="none"
            class={class}
            aria-hidden="true"
        >
            @for (idx, (x, y, width, height)) in rects.iter().enumerate() key=idx {
                <rect x={x} y={y} width={width} height={height} class="kxed-stat-bar"></rect>
            }
        </svg>
    });
}

fn meter(percent: f64, sink: &mut RenderSink<'_>) {
    let style = format!("inline-size:{:.1}%", clamp_percent(percent));
    sink.render(crate::view! {
        <div class="kxed-stat-meter" aria-hidden="true">
            <span style={&style}></span>
        </div>
    });
}
