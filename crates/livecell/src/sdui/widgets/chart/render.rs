//! 图表渲染：SVG 外壳、坐标轴、图例与空态。viewBox 固定，宽高交给 CSS，卡片变宽时整张图等比缩放，服务端算好的坐标不需要重算。

use super::shapes::{self, PALETTE};
use super::{ChartKind, ChartSeries, ChartWidget};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::widgets::color::append_color;
use crate::sdui::widgets::geometry::{Bounds, Plot};
use crate::sdui::widgets::svg;
use crate::sdui::{Html, HtmlDiv, HtmlElement, HtmlLi, HtmlP, HtmlSpan, HtmlUl, ToHtml};

const VIEW_WIDTH: f64 = 640.0;
const VIEW_HEIGHT: f64 = 240.0;
const INSET_LEFT: f64 = 46.0;
const INSET_TOP: f64 = 14.0;
const INSET_RIGHT: f64 = 12.0;
const INSET_BOTTOM: f64 = 30.0;

/// 刻度文字与绘图区之间的空隙，以及让文字在参考线上居中的基线偏移。
const AXIS_GAP: f64 = 6.0;
const AXIS_RISE: f64 = 4.0;

/// x 轴刻度上限。标签更多时按等距抽稀，否则文字会互相压住。
const MAX_TICKS: usize = 8;

pub(super) fn render(chart: &ChartWidget, ctx: &ClosureCtx<'_>) -> Html {
    let count = chart
        .series
        .iter()
        .map(|series| series.points().len())
        .max()
        .unwrap_or(0);
    let name = chart.kind.label(ctx);
    let (figure, custom_legend) = match chart.kind {
        ChartKind::Doughnut | ChartKind::Pie => (slices(chart, &name), None),
        ChartKind::Funnel => (funnel(chart, &name), None),
        ChartKind::Heatmap => match heatmap(chart, &name) {
            Some((svg_figure, scale)) => (Some(svg_figure), Some(scale)),
            None => (None, None),
        },
        _ => (cartesian(chart, count, &name), None),
    };
    let Some(figure) = figure else {
        return empty(chart, ctx);
    };
    let mut wrap = HtmlDiv::new()
        .class(ElementKind::CHART.default_classes())
        .child(figure);
    if chart.legend {
        if let Some(scale) = custom_legend {
            wrap = wrap.child(scale);
        } else if let Some(legend) = legend(chart) {
            wrap = wrap.child(legend);
        }
    }
    wrap.to_html()
        .style(crate::sdui::style!(file: "assets/chart.css"))
}

/// 空数据落到一句说明上。空 SVG 在卡片里只是一块没有解释的留白，说明占住图形的高度。
fn empty(chart: &ChartWidget, ctx: &ClosureCtx<'_>) -> Html {
    HtmlP::new()
        .class("kxed-chart-empty")
        .child(Html::text(&chart.empty_message.get(ctx)))
        .to_html()
}

fn cartesian(chart: &ChartWidget, count: usize, name: &str) -> Option<Html> {
    let mut bounds = Bounds::of(
        chart
            .series
            .iter()
            .flat_map(|series| series.points().iter().copied()),
    )?;
    if chart.kind.starts_at_baseline() {
        bounds = bounds.including_zero();
    }
    let plot = Plot::new(VIEW_WIDTH, VIEW_HEIGHT, bounds.padded()).with_insets(
        INSET_LEFT,
        INSET_TOP,
        INSET_RIGHT,
        INSET_BOTTOM,
    );
    let shapes = match chart.kind {
        ChartKind::Bar => shapes::bars(&plot, &chart.series, count.max(1)),
        kind => chart
            .series
            .iter()
            .enumerate()
            .filter_map(|(lane, series)| {
                shapes::line(&plot, lane, series, count, kind == ChartKind::Area)
            })
            .collect(),
    };
    if shapes.is_empty() {
        return None;
    }
    Some(
        root(chart, name)
            .child(axis(chart, &plot, count))
            .children(shapes)
            .to_html(),
    )
}

fn slices(chart: &ChartWidget, name: &str) -> Option<Html> {
    let figure = super::slices::slices(chart, VIEW_WIDTH, VIEW_HEIGHT)?;
    Some(root(chart, name).children(figure).to_html())
}

fn funnel(chart: &ChartWidget, name: &str) -> Option<Html> {
    let (height, figure) = super::funnel::funnel(chart, VIEW_WIDTH, VIEW_HEIGHT)?;
    let label = super::funnel::aria_label(chart, name);
    Some(
        svg::root(VIEW_WIDTH, height, "xMidYMid meet")
            .class(ElementKind::CHART_SVG.default_classes())
            .role("img")
            .aria("label", label)
            .children(figure)
            .to_html(),
    )
}

fn heatmap(chart: &ChartWidget, name: &str) -> Option<(Html, Html)> {
    let output = super::heatmap::heatmap(chart, VIEW_WIDTH, VIEW_HEIGHT)?;
    let label = heatmap_aria_label(chart, name, output.min, output.max);
    let figure = svg::root(VIEW_WIDTH, output.height, "xMidYMid meet")
        .class(ElementKind::CHART_SVG.default_classes())
        .role("img")
        .aria("label", label)
        .children(output.elements)
        .to_html();
    let scale = super::heatmap::scale_legend(output.min, output.max, output.base_color.as_deref());
    Some((figure, scale))
}

fn root(chart: &ChartWidget, name: &str) -> HtmlElement {
    root_sized(chart, name, VIEW_HEIGHT)
}

fn root_sized(chart: &ChartWidget, name: &str, height: f64) -> HtmlElement {
    svg::root(VIEW_WIDTH, height, "xMidYMid meet")
        .class(ElementKind::CHART_SVG.default_classes())
        .role("img")
        .aria("label", aria_label(chart, name))
}

fn heatmap_aria_label(chart: &ChartWidget, name: &str, min: f64, max: f64) -> String {
    let base = aria_label(chart, name);
    format!(
        "{base} ({}..{})",
        svg::tick_label(min),
        svg::tick_label(max)
    )
}

/// SVG 对读屏是一张图，标签把图形种类和序列名念出来。
fn aria_label(chart: &ChartWidget, name: &str) -> String {
    let labels: Vec<&str> = chart
        .series
        .iter()
        .map(ChartSeries::label)
        .filter(|label| !label.is_empty())
        .collect();
    if labels.is_empty() {
        return name.to_string();
    }
    format!("{name}: {}", labels.join(", "))
}

/// 顶部刻度带一条虚线网格，读者不必目测最大值落在哪一高度；基线画在网格之后，重合时压在上面。
fn axis(chart: &ChartWidget, plot: &Plot, count: usize) -> Html {
    let mut axis = svg::group()
        .class(ElementKind::CHART_AXIS.default_classes())
        .child(
            svg::line(plot.left(), plot.top(), plot.right(), plot.top()).class("kxed-chart-grid"),
        )
        .child(svg::line(
            plot.left(),
            plot.baseline(),
            plot.right(),
            plot.baseline(),
        ))
        .child(svg::text(
            plot.left() - AXIS_GAP,
            plot.top() + AXIS_RISE,
            "end",
            &svg::tick_label(plot.bounds().max()),
        ))
        .child(svg::text(
            plot.left() - AXIS_GAP,
            plot.bottom() + AXIS_RISE,
            "end",
            &svg::tick_label(plot.bounds().min()),
        ));
    for (index, label) in ticks(chart, count) {
        let x = if chart.kind == ChartKind::Bar {
            let (start, band) = plot.band(index, count.max(1));
            start + band / 2.0
        } else {
            plot.x(index, count)
        };
        axis = axis.child(svg::text(
            x,
            VIEW_HEIGHT - AXIS_GAP - AXIS_RISE,
            "middle",
            &label,
        ));
    }
    axis.to_html()
}

/// 标签多于刻度上限时等距抽稀，抽到的仍是原下标，文字因此对准自己那一列。
fn ticks(chart: &ChartWidget, count: usize) -> Vec<(usize, String)> {
    let total = if count == 0 {
        chart.labels.len()
    } else {
        chart.labels.len().min(count)
    };
    if total == 0 {
        return Vec::new();
    }
    let step = total.div_ceil(MAX_TICKS).max(1);
    (0..total)
        .step_by(step)
        .map(|index| (index, chart.labels[index].clone()))
        .collect()
}

fn legend(chart: &ChartWidget) -> Option<Html> {
    let mut list = HtmlUl::new().class(ElementKind::CHART_LEGEND.default_classes());
    let mut labelled = false;
    for (lane, series) in chart.series.iter().enumerate() {
        if series.label().is_empty() {
            continue;
        }
        labelled = true;
        let mut item = HtmlLi::new()
            .class(ElementKind::CHART_LEGEND_ITEM.default_classes())
            .data("series", (lane % PALETTE).to_string());
        if let Some(style) = append_color("", series.color_value()) {
            item = item.attr("style", style);
        }
        let label = HtmlSpan::new()
            .class("kxed-chart-legend-label")
            .child(Html::text(series.label()));
        list = list.child(item.child(label));
    }
    labelled.then(|| list.to_html())
}
