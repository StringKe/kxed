//! 二维网格热力图：每条 `ChartSeries` 为一行，`labels` 为列标签，数值经归一化映射到主题色阶透明度，全零与全等值矩阵均零除零安全渲染。

use super::ChartWidget;
use crate::sdui::schema::ElementKind;
use crate::sdui::widgets::color::append_color;
use crate::sdui::widgets::geometry::Bounds;
use crate::sdui::widgets::svg;
use crate::sdui::{Html, HtmlDiv, HtmlElement, HtmlSpan, ToHtml};

const INSET_LEFT: f64 = 72.0;
const INSET_TOP: f64 = 14.0;
const INSET_RIGHT: f64 = 16.0;
const INSET_BOTTOM: f64 = 32.0;
const MIN_CELL_HEIGHT: f64 = 24.0;
const CELL_RADIUS: f64 = 3.0;
const AXIS_GAP: f64 = 8.0;
const LABEL_RISE: f64 = 4.0;
const MAX_COL_TICKS: usize = 12;
const MAX_ROW_LABEL_CHARS: usize = 10;
const MIN_TEXT_CELL_W: f64 = 36.0;
const MIN_TEXT_CELL_H: f64 = 22.0;
const MIN_OPACITY: f64 = 0.08;
const MAX_OPACITY: f64 = 0.94;
const LEVELS: usize = 5;

pub(super) struct HeatmapOutput {
    pub(super) height: f64,
    pub(super) elements: Vec<Html>,
    pub(super) min: f64,
    pub(super) max: f64,
    pub(super) base_color: Option<String>,
}

pub(super) fn heatmap(chart: &ChartWidget, width: f64, min_height: f64) -> Option<HeatmapOutput> {
    let rows = chart.series.len();
    let cols = chart
        .series
        .iter()
        .map(|series| series.points().len())
        .max()
        .unwrap_or(0);
    if rows == 0 || cols == 0 {
        return None;
    }
    let bounds = Bounds::of(
        chart
            .series
            .iter()
            .flat_map(|series| series.points().iter().copied()),
    )?;

    let needed = INSET_TOP + INSET_BOTTOM + rows as f64 * MIN_CELL_HEIGHT;
    let height = min_height.max(needed);
    let inner_w = (width - INSET_LEFT - INSET_RIGHT).max(1.0);
    let inner_h = (height - INSET_TOP - INSET_BOTTOM).max(1.0);
    let cell_w = inner_w / cols as f64;
    let cell_h = inner_h / rows as f64;
    let draw_values = cell_w >= MIN_TEXT_CELL_W && cell_h >= MIN_TEXT_CELL_H;
    let base_color = chart
        .series
        .iter()
        .find_map(|series| series.color_value().map(str::to_string));

    let mut elements = Vec::with_capacity(rows + 2);
    let mut row_labels = svg::group().class(ElementKind::CHART_AXIS.default_classes());

    for (row_index, series) in chart.series.iter().enumerate() {
        let y = INSET_TOP + row_index as f64 * cell_h;
        if !series.label().is_empty() {
            row_labels = row_labels.child(svg::text(
                INSET_LEFT - AXIS_GAP,
                y + cell_h / 2.0 + LABEL_RISE,
                "end",
                &shorten(series.label(), MAX_ROW_LABEL_CHARS),
            ));
        }
        let mut row_group = svg::group().class("kxed-chart-heatmap-row");
        let row_color = series.color_value().or(base_color.as_deref());
        if let Some(style) = append_color("", row_color) {
            row_group = row_group.attr("style", style);
        }
        for col_index in 0..cols {
            let x = INSET_LEFT + col_index as f64 * cell_w;
            let col_label = chart
                .labels
                .get(col_index)
                .map(String::as_str)
                .unwrap_or("");
            let value = series
                .points()
                .get(col_index)
                .copied()
                .filter(|value| value.is_finite());
            let cell = HeatmapCell {
                x,
                y,
                width: cell_w,
                height: cell_h,
                row_label: series.label(),
                col_label,
                value,
                bounds,
                draw_values,
            };
            row_group = row_group.child(cell.render());
        }
        elements.push(row_group.to_html());
    }

    elements.push(row_labels.to_html());
    elements.push(col_axis(chart, cols, cell_w, height));

    Some(HeatmapOutput {
        height,
        elements,
        min: bounds.min(),
        max: bounds.max(),
        base_color,
    })
}

struct HeatmapCell<'a> {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    row_label: &'a str,
    col_label: &'a str,
    value: Option<f64>,
    bounds: Bounds,
    draw_values: bool,
}

impl HeatmapCell<'_> {
    fn render(self) -> Html {
        match self.value {
            None => svg::rect(self.x, self.y, self.width, self.height)
                .class("kxed-chart-heatmap-cell kxed-chart-heatmap-missing")
                .attr("rx", svg::svg_number(CELL_RADIUS))
                .data("level", "0")
                .child(cell_tooltip(self.row_label, self.col_label, None))
                .to_html(),
            Some(value) => {
                let intensity = intensity_of(value, self.bounds);
                let level = intensity_level(intensity);
                let opacity = MIN_OPACITY + intensity * (MAX_OPACITY - MIN_OPACITY);
                let rect = svg::rect(self.x, self.y, self.width, self.height)
                    .class("kxed-chart-heatmap-cell")
                    .attr("rx", svg::svg_number(CELL_RADIUS))
                    .data("level", level.to_string())
                    .data("value", svg::tick_label(value))
                    .attr(
                        "style",
                        format!(
                            "fill:currentcolor;fill-opacity:{}",
                            svg::svg_number(opacity)
                        ),
                    )
                    .child(cell_tooltip(self.row_label, self.col_label, Some(value)));
                if !self.draw_values {
                    return rect.to_html();
                }
                let text_class = if intensity >= 0.55 {
                    "kxed-chart-heatmap-value kxed-chart-heatmap-value-strong"
                } else {
                    "kxed-chart-heatmap-value"
                };
                svg::group()
                    .child(rect)
                    .child(
                        svg::text(
                            self.x + self.width / 2.0,
                            self.y + self.height / 2.0 + LABEL_RISE,
                            "middle",
                            &svg::tick_label(value),
                        )
                        .class(text_class),
                    )
                    .to_html()
            }
        }
    }
}

/// 归一化到 0..=1：全零矩阵落到 0.0，非零全等值矩阵落到 0.5，极值跨度溢出安全夹紧，零除零。
fn intensity_of(value: f64, bounds: Bounds) -> f64 {
    let span = bounds.span();
    if !span.is_finite() {
        return if value >= 0.0 { 1.0 } else { 0.0 };
    }
    if span <= 0.0 {
        return if value == 0.0 { 0.0 } else { 0.5 };
    }
    ((value - bounds.min()) / span).clamp(0.0, 1.0)
}

fn intensity_level(intensity: f64) -> usize {
    if intensity <= 0.0 {
        return 0;
    }
    ((intensity * LEVELS as f64).ceil() as usize).clamp(1, LEVELS)
}

fn col_axis(chart: &ChartWidget, cols: usize, cell_w: f64, height: f64) -> Html {
    let mut axis = svg::group().class(ElementKind::CHART_AXIS.default_classes());
    let total = chart.labels.len().min(cols);
    if total == 0 {
        return axis.to_html();
    }
    let step = total.div_ceil(MAX_COL_TICKS).max(1);
    let y = height - AXIS_GAP - LABEL_RISE;
    for index in (0..total).step_by(step) {
        let x = INSET_LEFT + (index as f64 + 0.5) * cell_w;
        axis = axis.child(svg::text(x, y, "middle", &chart.labels[index]));
    }
    axis.to_html()
}

fn cell_tooltip(row_label: &str, col_label: &str, value: Option<f64>) -> HtmlElement {
    let reading = value
        .map(svg::tick_label)
        .unwrap_or_else(|| "-".to_string());
    let text = match (row_label.is_empty(), col_label.is_empty()) {
        (true, true) => reading,
        (false, true) => format!("{row_label}: {reading}"),
        (true, false) => format!("{col_label}: {reading}"),
        (false, false) => format!("{row_label} / {col_label}: {reading}"),
    };
    HtmlElement::new("title").child(Html::text(&text))
}

/// 色阶图例条：展示 min 到 max 的五档透明度色块。
pub(super) fn scale_legend(min: f64, max: f64, base_color: Option<&str>) -> Html {
    let mut swatches = HtmlSpan::new()
        .class("kxed-chart-heatmap-swatches")
        .aria("hidden", "true");
    for step in 0..LEVELS {
        let intensity = step as f64 / (LEVELS - 1) as f64;
        let opacity = MIN_OPACITY + intensity * (MAX_OPACITY - MIN_OPACITY);
        let mut style = format!("opacity:{}", svg::svg_number(opacity));
        if let Some(color) = base_color {
            style.push_str(";background:");
            style.push_str(color);
        }
        swatches = swatches.child(
            HtmlSpan::new()
                .class("kxed-chart-heatmap-swatch")
                .attr("style", style),
        );
    }
    HtmlDiv::new()
        .class("kxed-chart-heatmap-scale")
        .child(HtmlSpan::new().child(Html::text(&svg::tick_label(min))))
        .child(swatches)
        .child(HtmlSpan::new().child(Html::text(&svg::tick_label(max))))
        .to_html()
}

fn shorten(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let head: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{head}...")
}
