//! 将 `ChartWidget` 结构化数据编译为标准 Apache ECharts 6.1.0 JSON 选项，自动过滤非有限值并支持深合并补丁。

mod advanced;

use super::{ChartKind, ChartSeries, ChartWidget, SliceLabels};
use crate::sdui::schema::ClosureCtx;
use serde_json::{json, Map, Value};

pub(crate) struct BuiltOption {
    pub(crate) option: Value,
    pub(crate) meta: Map<String, Value>,
    pub(crate) aria_detail: String,
}

pub(crate) fn build(chart: &ChartWidget, ctx: &ClosureCtx<'_>) -> Option<BuiltOption> {
    let mut built = match chart.kind {
        ChartKind::Custom => build_custom(chart)?,
        ChartKind::Sankey => advanced::build_sankey(chart)?,
        ChartKind::Boxplot => advanced::build_boxplot(chart, ctx)?,
        ChartKind::Scatter => advanced::build_scatter(chart)?,
        ChartKind::Pie | ChartKind::Doughnut => build_pie(chart)?,
        ChartKind::Funnel => build_funnel(chart)?,
        ChartKind::Heatmap => build_heatmap(chart)?,
        ChartKind::Bar | ChartKind::Line | ChartKind::Area => build_cartesian(chart)?,
    };
    if let Some(patch) = &chart.option_patch {
        deep_merge(&mut built.option, patch);
    }
    Some(built)
}

fn build_custom(chart: &ChartWidget) -> Option<BuiltOption> {
    let option = chart.raw_option.as_ref()?.clone();
    if !option.is_object() {
        return None;
    }
    Some(BuiltOption {
        option,
        meta: Map::new(),
        aria_detail: String::new(),
    })
}

fn build_cartesian(chart: &ChartWidget) -> Option<BuiltOption> {
    let has_finite = chart
        .series
        .iter()
        .any(|s| s.points().iter().any(|v| v.is_finite()));
    if !has_finite {
        return None;
    }
    let series: Vec<Value> = chart
        .series
        .iter()
        .map(|s| {
            let mut obj = Map::new();
            let chart_type = if chart.kind == ChartKind::Bar {
                "bar"
            } else {
                "line"
            };
            obj.insert("type".to_string(), json!(chart_type));
            obj.insert("name".to_string(), json!(s.label()));
            let data: Vec<Value> = s
                .points()
                .iter()
                .map(|v| {
                    if v.is_finite() {
                        json!(*v)
                    } else {
                        Value::Null
                    }
                })
                .collect();
            obj.insert("data".to_string(), Value::Array(data));
            if chart.kind == ChartKind::Area || s.is_area() {
                obj.insert("areaStyle".to_string(), json!({ "opacity": 0.2 }));
            }
            if s.is_smooth() {
                obj.insert("smooth".to_string(), json!(true));
            }
            if let Some(stack) = s.stack_name() {
                obj.insert("stack".to_string(), json!(stack));
            }
            if chart.kind != ChartKind::Bar {
                obj.insert("connectNulls".to_string(), json!(s.connects_nulls()));
            }
            if let Some(color) = s.color_value() {
                obj.insert("itemStyle".to_string(), json!({ "color": color }));
            }
            Value::Object(obj)
        })
        .collect();
    let option = json!({
        "tooltip": { "trigger": "axis" },
        "legend": legend_json(chart.legend),
        "grid": { "left": 48, "right": 20, "top": 24, "bottom": if chart.legend { 42 } else { 28 }, "containLabel": true },
        "xAxis": { "type": "category", "data": chart.labels, "name": chart.x_axis_label.as_deref().unwrap_or(""), "axisLabel": { "hideOverlap": true } },
        "yAxis": { "type": "value", "name": chart.y_axis_label.as_deref().unwrap_or("") },
        "series": series,
    });
    Some(BuiltOption {
        option,
        meta: Map::new(),
        aria_detail: series_names(&chart.series),
    })
}

fn build_pie(chart: &ChartWidget) -> Option<BuiltOption> {
    let mut items = Vec::new();
    let mut names = Vec::new();
    for (idx, s) in chart.series.iter().enumerate() {
        let total = s.total();
        if total <= 0.0 || !total.is_finite() {
            continue;
        }
        let name = if s.label().is_empty() {
            chart
                .labels
                .get(idx)
                .cloned()
                .unwrap_or_else(|| (idx + 1).to_string())
        } else {
            s.label().to_string()
        };
        names.push(name.clone());
        let mut entry = Map::new();
        entry.insert("name".to_string(), json!(name));
        entry.insert("value".to_string(), json!(total));
        if let Some(color) = s.color_value() {
            entry.insert("itemStyle".to_string(), json!({ "color": color }));
        }
        items.push(Value::Object(entry));
    }
    if items.is_empty() {
        return None;
    }
    let (show, fmt) = match chart.slice_labels {
        SliceLabels::Hidden => (false, "{b}"),
        SliceLabels::Percent => (true, "{b}: {d}%"),
        SliceLabels::Value => (true, "{b}: {c}"),
    };
    let radius = match (chart.kind, show) {
        (ChartKind::Doughnut, true) => json!(["38%", "56%"]),
        (ChartKind::Doughnut, false) => json!(["44%", "70%"]),
        (_, true) => json!("56%"),
        (_, false) => json!("68%"),
    };
    let option = json!({
        "tooltip": { "trigger": "item" },
        "legend": legend_json(chart.legend),
        "series": [{
            "type": "pie",
            "radius": radius,
            "center": ["50%", if chart.legend { "46%" } else { "50%" }],
            "avoidLabelOverlap": true,
            "label": { "show": show, "formatter": fmt, "overflow": "none" },
            "labelLine": { "length": 10, "length2": 8 },
            "labelLayout": { "hideOverlap": true },
            "data": items,
        }],
    });
    Some(BuiltOption {
        option,
        meta: Map::new(),
        aria_detail: names.join(", "),
    })
}

fn build_funnel(chart: &ChartWidget) -> Option<BuiltOption> {
    let mut items = Vec::new();
    let mut names = Vec::new();
    if chart.series.len() == 1 && chart.series[0].points().len() > 1 {
        let s = &chart.series[0];
        for (idx, &v) in s.points().iter().enumerate() {
            if !v.is_finite() || v < 0.0 {
                continue;
            }
            let name = chart
                .labels
                .get(idx)
                .cloned()
                .unwrap_or_else(|| (idx + 1).to_string());
            names.push(name.clone());
            let mut entry = Map::new();
            entry.insert("name".to_string(), json!(name));
            entry.insert("value".to_string(), json!(v));
            if let Some(color) = s.color_value() {
                entry.insert("itemStyle".to_string(), json!({ "color": color }));
            }
            items.push(Value::Object(entry));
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
                chart
                    .labels
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| (idx + 1).to_string())
            } else {
                s.label().to_string()
            };
            names.push(name.clone());
            let mut entry = Map::new();
            entry.insert("name".to_string(), json!(name));
            entry.insert("value".to_string(), json!(sum));
            if let Some(color) = s.color_value() {
                entry.insert("itemStyle".to_string(), json!({ "color": color }));
            }
            items.push(Value::Object(entry));
        }
    }
    if items.is_empty() {
        return None;
    }
    let option = json!({
        "tooltip": { "trigger": "item", "formatter": "{b}: {c}" },
        "legend": legend_json(chart.legend),
        "series": [{
            "type": "funnel",
            "left": "10%",
            "width": "80%",
            "top": 16,
            "bottom": if chart.legend { 44 } else { 16 },
            "sort": "none",
            "gap": 3,
            "label": { "show": true, "position": "inside", "formatter": "{b} ({c})" },
            "data": items,
        }],
    });
    Some(BuiltOption {
        option,
        meta: Map::new(),
        aria_detail: names.join(", "),
    })
}

fn build_heatmap(chart: &ChartWidget) -> Option<BuiltOption> {
    let mut cells = Vec::new();
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let rows: Vec<&str> = chart.series.iter().map(|s| s.label()).collect();
    for (r_idx, s) in chart.series.iter().enumerate() {
        for (c_idx, &v) in s.points().iter().enumerate() {
            if v.is_finite() {
                min_v = min_v.min(v);
                max_v = max_v.max(v);
                cells.push(json!([c_idx, r_idx, v]));
            }
        }
    }
    if cells.is_empty() {
        return None;
    }
    let hi_color = chart
        .series
        .iter()
        .find_map(|s| s.color_value())
        .unwrap_or("var(--kxed-primary)");
    let vis_max = if max_v <= min_v { min_v + 1.0 } else { max_v };
    let option = json!({
        "tooltip": { "position": "top" },
        "grid": { "left": 64, "right": 20, "top": 18, "bottom": if chart.legend { 54 } else { 30 }, "containLabel": true },
        "xAxis": { "type": "category", "data": chart.labels, "splitArea": { "show": true } },
        "yAxis": { "type": "category", "data": rows, "splitArea": { "show": true } },
        "visualMap": {
            "show": chart.legend,
            "min": min_v,
            "max": vis_max,
            "calculable": true,
            "orient": "horizontal",
            "left": "center",
            "bottom": 0,
            "inRange": { "color": ["var(--kxed-subtle)", hi_color] },
        },
        "series": [{ "type": "heatmap", "data": cells, "label": { "show": cells.len() <= 84 } }],
    });
    let detail = format!(
        "{} ({}..{})",
        series_names(&chart.series),
        crate::sdui::widgets::svg::tick_label(min_v),
        crate::sdui::widgets::svg::tick_label(max_v),
    );
    Some(BuiltOption {
        option,
        meta: Map::new(),
        aria_detail: detail.trim().to_string(),
    })
}

pub(super) fn legend_json(show: bool) -> Value {
    if show {
        json!({ "type": "scroll", "bottom": 0 })
    } else {
        json!({ "show": false })
    }
}

fn series_names(series: &[ChartSeries]) -> String {
    series
        .iter()
        .map(|s| s.label())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn deep_merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t_map), Value::Object(p_map)) => {
            for (k, v) in p_map {
                match t_map.get_mut(k) {
                    Some(existing) => deep_merge(existing, v),
                    None => {
                        t_map.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (target, patch) => *target = patch.clone(),
    }
}

pub(crate) fn stable_chart_id(prefix: &str, parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in part.as_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{prefix}-{hash:016x}")
}
