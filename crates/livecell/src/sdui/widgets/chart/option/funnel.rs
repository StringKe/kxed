//! 漏斗图的 ECharts JSON 选项编译器。

use super::{BuiltOption, legend_json};
use crate::sdui::widgets::chart::ChartWidget;
use serde_json::{Map, Value, json};

/// 标签列最宽的像素数，更长的标签折行；窄容器里图形还能留下宽度。
const MAX_LABEL_WIDTH: usize = 168;
/// 标签列与图表边缘、与图形之间的间距。
const GAP: usize = 8;

pub(super) fn build_funnel(chart: &ChartWidget) -> Option<BuiltOption> {
    let mut items = Vec::new();
    let mut names = Vec::new();
    let mut label_width = 0;
    let mut push = |name: String, value: f64, color: Option<&str>| {
        label_width = label_width.max(text_width(&label_text(chart, &name, value)));
        names.push(name.clone());
        let mut entry = Map::new();
        entry.insert("name".to_string(), json!(name));
        entry.insert("value".to_string(), json!(value));
        if let Some(color) = color {
            entry.insert("itemStyle".to_string(), json!({ "color": color }));
        }
        items.push(Value::Object(entry));
    };
    let stage_name = |idx: usize| {
        chart
            .labels
            .get(idx)
            .cloned()
            .unwrap_or_else(|| (idx + 1).to_string())
    };
    if chart.series.len() == 1 && chart.series[0].points().len() > 1 {
        let s = &chart.series[0];
        for (idx, &v) in s.points().iter().enumerate() {
            if v.is_finite() && v >= 0.0 {
                push(stage_name(idx), v, s.color_value());
            }
        }
    } else {
        for (idx, s) in chart.series.iter().enumerate() {
            let mut has_val = false;
            let mut sum = 0.0;
            for &v in s.points() {
                if v.is_finite() && v >= 0.0 {
                    has_val = true;
                    sum += v;
                }
            }
            if !has_val || !sum.is_finite() {
                continue;
            }
            let name = if s.label().is_empty() {
                stage_name(idx)
            } else {
                s.label().to_string()
            };
            push(name, sum, s.color_value());
        }
    }
    if items.is_empty() {
        return None;
    }
    // 模板里的 `{c}` 是原始数值，声明了格式就用 ECharts 自带的提示布局，它会套用驱动给的格式。
    let tooltip = if chart.number_format.is_some() {
        json!({ "trigger": "item" })
    } else {
        json!({ "trigger": "item", "formatter": "{b}: {c}" })
    };
    let label_width = label_width.min(MAX_LABEL_WIDTH);
    let option = json!({
        "tooltip": tooltip,
        "legend": legend_json(chart.legend),
        "series": [{
            "type": "funnel",
            // 标签在图形左侧排成一列：数值小的阶段图形很窄，文字放不进去；贴着斜边放又会压到上宽下窄的图形。
            "left": GAP + label_width + GAP,
            "right": GAP,
            "top": 16,
            "bottom": if chart.legend { 44 } else { 16 },
            "sort": "none",
            "gap": 3,
            "label": {
                "show": true,
                "position": "left",
                "formatter": "{b} ({c})",
                "width": label_width,
                "overflow": "break",
            },
            "labelLine": { "show": false },
            "labelLayout": { "x": GAP, "align": "left" },
            // ECharts 更新漏斗时会用动画把标签移回图形旁边，盖掉 `labelLayout`；更新不做动画才停在左侧。
            "animationDurationUpdate": 0,
            "data": items,
        }],
    });
    Some(BuiltOption {
        option,
        meta: Map::new(),
        aria_detail: names.join(", "),
    })
}

fn label_text(chart: &ChartWidget, name: &str, value: f64) -> String {
    let value = match &chart.number_format {
        Some(format) => format.text(value),
        None => value.to_string(),
    };
    format!("{name} ({value})")
}

/// 12px 字号下文字宽度的偏大估计：非 ASCII 字符按一个字宽，ASCII 按 8px。
fn text_width(text: &str) -> usize {
    text.chars()
        .map(|c| if c.is_ascii() { 8 } else { 12 })
        .sum()
}
