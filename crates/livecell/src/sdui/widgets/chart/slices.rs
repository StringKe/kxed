//! 扇区图形：Doughnut 与 Pie 共用一套切片几何。每片是一段 `stroke-dasharray` 圆弧，Pie 把圆弧半径取外半径的一半、线宽取外半径，描边正好铺满实心扇形，两种图形因此只差两个参数。

use super::shapes::series_element;
use super::{ChartKind, ChartSeries, ChartWidget, SliceLabels};
use crate::sdui::schema::ElementKind;
use crate::sdui::widgets::svg;
use crate::sdui::{Html, HtmlElement, ToHtml};
use std::f64::consts::{FRAC_PI_2, TAU};

/// 环宽与半径占短边的比例。Pie 的外半径与 Doughnut 的外缘同宽，切换图形时尺寸不跳。
const RING_WIDTH: f64 = 26.0;
const RING_RATIO: f64 = 0.32;

/// 扇区标签离外缘的距离，以及让文字在落点上垂直居中的基线偏移。
const LABEL_GAP: f64 = 12.0;
const LABEL_RISE: f64 = 4.0;

/// 占比低于这个值的扇区不写标签，窄扇区的文字会和邻居叠在一起。
const MIN_LABEL_SHARE: f64 = 0.06;

/// 标签落点的横向余弦在这个区间内视为正上或正下，文字居中。
const CENTER_BAND: f64 = 0.1;

/// 一片扇区：起点与占比都是 0..1 的圆周比例。
struct Slice<'a> {
    lane: usize,
    series: &'a ChartSeries,
    total: f64,
    start: f64,
    ratio: f64,
}

/// 每条序列是一片，大小取序列内正数之和。零值序列不占位，总量为零时返回 `None` 交给空态说明。
fn layout(series: &[ChartSeries]) -> Option<Vec<Slice<'_>>> {
    let totals: Vec<f64> = series.iter().map(ChartSeries::total).collect();
    let sum: f64 = totals.iter().sum();
    if !sum.is_finite() || sum <= 0.0 {
        return None;
    }
    let mut start = 0.0;
    let mut slices = Vec::new();
    for (lane, (one, total)) in series.iter().zip(totals).enumerate() {
        let ratio = total / sum;
        if !ratio.is_finite() || ratio <= 0.0 {
            continue;
        }
        slices.push(Slice {
            lane,
            series: one,
            total,
            start,
            ratio,
        });
        start += ratio;
    }
    Some(slices)
}

/// 圆弧半径与线宽。Pie 的线宽等于外半径，圆弧半径是外半径的一半。
fn ring(kind: ChartKind, width: f64, height: f64) -> (f64, f64) {
    let radius = width.min(height) * RING_RATIO;
    match kind {
        ChartKind::Pie => {
            let outer = radius + RING_WIDTH / 2.0;
            (outer / 2.0, outer)
        }
        _ => (radius, RING_WIDTH),
    }
}

pub(super) fn slices(chart: &ChartWidget, width: f64, height: f64) -> Option<Vec<Html>> {
    let slices = layout(&chart.series)?;
    let (cx, cy) = (width / 2.0, height / 2.0);
    let (radius, stroke) = ring(chart.kind, width, height);
    let circumference = TAU * radius;
    let style = format!(
        "stroke-width:{};stroke-linecap:butt",
        svg::svg_number(stroke)
    );
    let mut group = svg::group().attr(
        "transform",
        // 描边从 3 点钟方向起步，逆时针转四分之一圈让第一片从 12 点开始。
        format!(
            "rotate(-90 {} {})",
            svg::svg_number(cx),
            svg::svg_number(cy)
        ),
    );
    for slice in &slices {
        let length = circumference * slice.ratio;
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
                svg::svg_number(if slice.start > 0.0 {
                    circumference * (1.0 - slice.start)
                } else {
                    0.0
                }),
            )
            .child(tooltip(slice));
        group = group.child(series_element(arc, slice.lane, slice.series, &style));
    }
    let mut figure = vec![group.to_html()];
    if chart.slice_labels != SliceLabels::Hidden {
        let outer = radius + stroke / 2.0;
        figure.push(labels(&slices, chart.slice_labels, cx, cy, outer));
    }
    Some(figure)
}

/// SVG `<title>` 是扇区的原生悬停提示，读屏也会念出它，不需要 browser 扩展。
fn tooltip(slice: &Slice<'_>) -> HtmlElement {
    let value = format!(
        "{} ({})",
        svg::tick_label(slice.total),
        percent_text(slice.ratio)
    );
    let text = if slice.series.label().is_empty() {
        value
    } else {
        format!("{}: {value}", slice.series.label())
    };
    HtmlElement::new("title").child(Html::text(&text))
}

fn labels(slices: &[Slice<'_>], mode: SliceLabels, cx: f64, cy: f64, outer: f64) -> Html {
    let distance = outer + LABEL_GAP;
    let mut group = svg::group().class(ElementKind::CHART_AXIS.default_classes());
    for slice in slices.iter().filter(|slice| slice.ratio >= MIN_LABEL_SHARE) {
        let angle = TAU * (slice.start + slice.ratio / 2.0) - FRAC_PI_2;
        let (cos, sin) = (angle.cos(), angle.sin());
        let anchor = if cos > CENTER_BAND {
            "start"
        } else if cos < -CENTER_BAND {
            "end"
        } else {
            "middle"
        };
        let text = match mode {
            SliceLabels::Value => svg::tick_label(slice.total),
            _ => percent_text(slice.ratio),
        };
        group = group.child(svg::text(
            cx + distance * cos,
            cy + distance * sin + LABEL_RISE,
            anchor,
            &text,
        ));
    }
    group.to_html()
}

/// 占比保留一位小数。两位小数在扇区旁显得拥挤，整数又会让 0.4% 的扇区显示成 0%。
fn percent_text(ratio: f64) -> String {
    format!("{}%", svg::svg_number((ratio * 1000.0).round() / 10.0))
}
