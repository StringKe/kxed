//! 漏斗图：按阶段从上到下绘制居中梯形，基准宽度取所有阶段最大值（递减漏斗即首阶段 100%），并标注阶段名、绝对值与相邻/总体转化率。

use super::shapes::PALETTE;
use super::{ChartSeries, ChartWidget};
use crate::sdui::schema::ElementKind;
use crate::sdui::widgets::color::append_color;
use crate::sdui::widgets::svg;
use crate::sdui::{Html, HtmlElement, ToHtml};

const INSET_TOP: f64 = 16.0;
const INSET_BOTTOM: f64 = 16.0;
const LABEL_RIGHT: f64 = 148.0;
const FUNNEL_LEFT: f64 = 158.0;
const FUNNEL_RIGHT: f64 = 466.0;
const METRIC_LEFT: f64 = 476.0;
const STAGE_GAP: f64 = 4.0;
const MIN_STAGE_HEIGHT: f64 = 28.0;
const ZERO_BAR_WIDTH: f64 = 4.0;
const TEXT_BASELINE_OFFSET: f64 = 4.5;
const MAX_STAGE_LABEL_CHARS: usize = 16;

pub(super) struct FunnelStage {
    pub(super) lane: usize,
    pub(super) label: String,
    pub(super) value: f64,
    pub(super) color: Option<String>,
}

/// 抽取漏斗阶段。单条多点序列配合 `labels` 按点拆成阶段；多条序列按每条序列拆成阶段。
pub(super) fn stages(chart: &ChartWidget) -> Vec<FunnelStage> {
    if chart.series.len() == 1 && chart.series[0].points().len() > 1 {
        let series = &chart.series[0];
        let mut collected = Vec::new();
        for (index, raw) in series.points().iter().enumerate() {
            if !raw.is_finite() || *raw < 0.0 {
                continue;
            }
            let label = chart.labels.get(index).cloned().unwrap_or_default();
            collected.push(FunnelStage {
                lane: index,
                label,
                value: *raw,
                color: series.color_value().map(str::to_string),
            });
        }
        return collected;
    }
    let mut collected = Vec::new();
    for (lane, series) in chart.series.iter().enumerate() {
        let Some(value) = stage_value(series) else {
            continue;
        };
        let label = if series.label().is_empty() {
            chart.labels.get(lane).cloned().unwrap_or_default()
        } else {
            series.label().to_string()
        };
        collected.push(FunnelStage {
            lane,
            label,
            value,
            color: series.color_value().map(str::to_string),
        });
    }
    collected
}

/// 阶段取值：统计所有有限非负点之和，至少含一个有限非负点时保留（包括 0），全负或全非有限视为无效。
fn stage_value(series: &ChartSeries) -> Option<f64> {
    let mut has_value = false;
    let mut sum = 0.0;
    for value in series.points() {
        if value.is_finite() && *value >= 0.0 {
            has_value = true;
            sum += *value;
        }
    }
    (has_value && sum.is_finite()).then_some(sum)
}

pub(super) fn funnel(chart: &ChartWidget, width: f64, min_height: f64) -> Option<(f64, Vec<Html>)> {
    let stages = stages(chart);
    if stages.is_empty() {
        return None;
    }
    let count = stages.len();
    let max_value = stages
        .iter()
        .map(|stage| stage.value)
        .fold(0.0_f64, f64::max);
    let first_value = stages[0].value;
    let needed = INSET_TOP
        + INSET_BOTTOM
        + count as f64 * MIN_STAGE_HEIGHT
        + count.saturating_sub(1) as f64 * STAGE_GAP;
    let height = min_height.max(needed);
    let inner_height =
        (height - INSET_TOP - INSET_BOTTOM - count.saturating_sub(1) as f64 * STAGE_GAP).max(1.0);
    let stage_height = inner_height / count as f64;
    let max_width = (FUNNEL_RIGHT - FUNNEL_LEFT).max(0.0);
    let center_x = FUNNEL_LEFT + max_width / 2.0;
    let _ = width;

    let widths: Vec<f64> = stages
        .iter()
        .map(|stage| stage_width(stage.value, max_value, max_width))
        .collect();

    let mut elements = Vec::with_capacity(count + 1);
    let mut text_group = svg::group().class(ElementKind::CHART_AXIS.default_classes());
    for (index, stage) in stages.iter().enumerate() {
        let y_top = INSET_TOP + index as f64 * (stage_height + STAGE_GAP);
        let y_bottom = y_top + stage_height;
        let y_mid = y_top + stage_height / 2.0 + TEXT_BASELINE_OFFSET;
        let top_w = widths[index];
        let bottom_w = widths.get(index + 1).copied().unwrap_or(top_w);
        let overall = safe_ratio(stage.value, first_value);
        let step = if index == 0 {
            overall
        } else {
            safe_ratio(stage.value, stages[index - 1].value)
        };

        let path = trapezoid_path(center_x, y_top, y_bottom, top_w, bottom_w);
        let shape = svg::path(path)
            .class("kxed-chart-funnel-stage")
            .data("stage", index.to_string())
            .child(stage_tooltip(stage, index, overall, step));
        elements.push(stage_element(shape, stage));

        if !stage.label.is_empty() {
            let text = shorten(&stage.label, MAX_STAGE_LABEL_CHARS);
            text_group = text_group.child(
                svg::text(LABEL_RIGHT, y_mid, "end", &text).class("kxed-chart-funnel-label"),
            );
        }
        let metric = metric_text(stage.value, index, overall, step);
        text_group = text_group.child(
            svg::text(METRIC_LEFT, y_mid, "start", &metric).class("kxed-chart-funnel-metric"),
        );
    }
    elements.push(text_group.to_html());
    Some((height, elements))
}

pub(super) fn aria_label(chart: &ChartWidget, name: &str) -> String {
    let labels: Vec<String> = stages(chart)
        .into_iter()
        .map(|stage| stage.label)
        .filter(|label| !label.is_empty())
        .collect();
    if labels.is_empty() {
        return name.to_string();
    }
    format!("{name}: {}", labels.join(", "))
}

fn stage_element(element: HtmlElement, stage: &FunnelStage) -> Html {
    let base = element
        .class(ElementKind::CHART_SERIES.default_classes())
        .data("series", (stage.lane % PALETTE).to_string());
    match append_color("fill:currentcolor;stroke:none", stage.color.as_deref()) {
        Some(style) => base.attr("style", style).to_html(),
        None => base.to_html(),
    }
}

fn stage_width(value: f64, max_value: f64, max_width: f64) -> f64 {
    if !max_value.is_finite() || max_value <= 0.0 || !value.is_finite() || value <= 0.0 {
        return ZERO_BAR_WIDTH.min(max_width);
    }
    let ratio = (value / max_value).clamp(0.0, 1.0);
    (max_width * ratio).max(ZERO_BAR_WIDTH.min(max_width))
}

fn safe_ratio(value: f64, base: f64) -> f64 {
    if !value.is_finite() || !base.is_finite() || base <= 0.0 || value <= 0.0 {
        return 0.0;
    }
    let ratio = value / base;
    if ratio.is_finite() {
        ratio.max(0.0)
    } else {
        0.0
    }
}

fn trapezoid_path(center_x: f64, y_top: f64, y_bottom: f64, top_w: f64, bottom_w: f64) -> String {
    let top_left = center_x - top_w / 2.0;
    let top_right = center_x + top_w / 2.0;
    let bottom_right = center_x + bottom_w / 2.0;
    let bottom_left = center_x - bottom_w / 2.0;
    format!(
        "M {} {} L {} {} L {} {} L {} {} Z",
        svg::svg_number(top_left),
        svg::svg_number(y_top),
        svg::svg_number(top_right),
        svg::svg_number(y_top),
        svg::svg_number(bottom_right),
        svg::svg_number(y_bottom),
        svg::svg_number(bottom_left),
        svg::svg_number(y_bottom),
    )
}

fn metric_text(value: f64, index: usize, overall: f64, step: f64) -> String {
    let count = svg::tick_label(value);
    if index == 0 {
        format!("{count} ({})", percent_text(overall))
    } else {
        format!(
            "{count} ({} / {})",
            percent_text(step),
            percent_text(overall)
        )
    }
}

fn stage_tooltip(stage: &FunnelStage, index: usize, overall: f64, step: f64) -> HtmlElement {
    let count = svg::tick_label(stage.value);
    let summary = if index == 0 {
        format!("{count} ({})", percent_text(overall))
    } else {
        format!(
            "{count} (step {}, overall {})",
            percent_text(step),
            percent_text(overall)
        )
    };
    let text = if stage.label.is_empty() {
        summary
    } else {
        format!("{}: {summary}", stage.label)
    };
    HtmlElement::new("title").child(Html::text(&text))
}

fn percent_text(ratio: f64) -> String {
    if !ratio.is_finite() || ratio <= 0.0 {
        return "0%".to_string();
    }
    let rounded = (ratio * 1000.0).round() / 10.0;
    format!("{}%", svg::svg_number(rounded))
}

fn shorten(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let head: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{head}...")
}
