//! 高级分析图谱（桑基、箱线、二维散点/气泡）的 ECharts JSON 选项编译器。

use super::{BuiltOption, legend_json};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::widgets::chart::ChartWidget;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub(super) fn build_sankey(chart: &ChartWidget) -> Option<BuiltOption> {
    let mut seen = HashSet::new();
    let mut node_list = Vec::new();
    let mut label_map = Map::new();
    for node in &chart.sankey_nodes {
        if node.id.is_empty() || !seen.insert(node.id.clone()) {
            continue;
        }
        let mut obj = Map::new();
        obj.insert("name".to_string(), json!(node.id));
        if let Some(col) = node.column {
            obj.insert("depth".to_string(), json!(col));
        }
        if let Some(color) = &node.color {
            obj.insert("itemStyle".to_string(), json!({ "color": color }));
        }
        if !node.label.is_empty() {
            label_map.insert(node.id.clone(), json!(node.label));
        }
        node_list.push(Value::Object(obj));
    }
    let mut links = Vec::new();
    for link in &chart.sankey_links {
        if !link.value.is_finite()
            || link.value <= 0.0
            || link.source.is_empty()
            || link.target.is_empty()
            || link.source == link.target
        {
            continue;
        }
        for ep in [&link.source, &link.target] {
            if seen.insert(ep.clone()) {
                node_list.push(json!({ "name": ep }));
            }
        }
        links.push(json!({ "source": link.source, "target": link.target, "value": link.value }));
    }
    if links.is_empty() {
        return None;
    }
    let mut meta = Map::new();
    if !label_map.is_empty() {
        meta.insert("sankeyLabels".to_string(), Value::Object(label_map));
    }
    let option = json!({
        "tooltip": { "trigger": "item" },
        "series": [{
            "type": "sankey",
            "emphasis": { "focus": "adjacency" },
            "nodeGap": 12,
            "data": node_list,
            "links": links,
        }],
    });
    let names: Vec<&str> = chart
        .sankey_nodes
        .iter()
        .take(4)
        .map(|n| {
            if n.label.is_empty() {
                n.id.as_str()
            } else {
                n.label.as_str()
            }
        })
        .collect();
    Some(BuiltOption {
        option,
        meta,
        aria_detail: names.join(", "),
    })
}

pub(super) fn build_boxplot(chart: &ChartWidget, ctx: &ClosureCtx<'_>) -> Option<BuiltOption> {
    let valid: Vec<_> = chart
        .boxplot_groups
        .iter()
        .filter(|g| g.is_valid())
        .collect();
    if valid.is_empty() {
        return None;
    }
    let categories: Vec<&str> = valid.iter().map(|g| g.label.as_str()).collect();
    let mut boxes = Vec::with_capacity(valid.len());
    let mut outliers = Vec::new();
    for (idx, g) in valid.iter().enumerate() {
        let mut entry = Map::new();
        entry.insert("value".to_string(), json!(g.sorted_five()));
        if let Some(color) = &g.color {
            entry.insert("itemStyle".to_string(), json!({ "borderColor": color }));
        }
        boxes.push(Value::Object(entry));
        for &out in &g.outliers {
            outliers.push(json!([idx, out]));
        }
    }
    let distribution = chart
        .y_axis_label
        .clone()
        .unwrap_or_else(|| ctx.sdui("sdui-chart-distribution"));
    let mut series = vec![json!({
        "type": "boxplot",
        "name": distribution,
        "data": boxes,
    })];
    if !outliers.is_empty() {
        series.push(json!({
            "type": "scatter",
            "name": ctx.sdui("sdui-chart-outlier"),
            "data": outliers,
        }));
    }
    let option = json!({
        "tooltip": { "trigger": "item" },
        "grid": { "left": 48, "right": 20, "top": 24, "bottom": 36, "containLabel": true },
        "xAxis": { "type": "category", "data": categories, "name": chart.x_axis_label.as_deref().unwrap_or("") },
        "yAxis": { "type": "value", "name": chart.y_axis_label.as_deref().unwrap_or("") },
        "series": series,
    });
    Some(BuiltOption {
        option,
        meta: Map::new(),
        aria_detail: categories.join(", "),
    })
}

pub(super) fn build_scatter(chart: &ChartWidget) -> Option<BuiltOption> {
    let mut max_w = 0.0_f64;
    let mut total_valid = 0usize;
    let mut series_out = Vec::new();
    for s in &chart.scatter_series {
        let mut data = Vec::new();
        for p in &s.points {
            if !p.is_valid() {
                continue;
            }
            total_valid += 1;
            let w = p.weight.unwrap_or(1.0);
            if w > max_w {
                max_w = w;
            }
            let mut item = Map::new();
            item.insert("value".to_string(), json!([p.x, p.y, w]));
            if let Some(label) = &p.label {
                item.insert("name".to_string(), json!(label));
            }
            data.push(Value::Object(item));
        }
        if data.is_empty() {
            continue;
        }
        let mut obj = Map::new();
        obj.insert("type".to_string(), json!("scatter"));
        obj.insert("name".to_string(), json!(s.label));
        obj.insert("data".to_string(), Value::Array(data));
        if let Some(color) = &s.color
            && !chart.intensity_color
        {
            obj.insert("itemStyle".to_string(), json!({ "color": color }));
        }
        series_out.push(Value::Object(obj));
    }
    if total_valid == 0 {
        return None;
    }
    let mut meta = Map::new();
    let mut opt = Map::new();
    opt.insert("tooltip".to_string(), json!({ "trigger": "item" }));
    opt.insert(
        "grid".to_string(),
        json!({ "left": 52, "right": 24, "top": if chart.inverse_y { 40 } else { 24 }, "bottom": if chart.legend { 48 } else { 32 }, "containLabel": true }),
    );
    opt.insert(
        "xAxis".to_string(),
        json!({ "type": "value", "name": chart.x_axis_label.as_deref().unwrap_or(""), "position": if chart.inverse_y { "top" } else { "bottom" } }),
    );
    opt.insert(
        "yAxis".to_string(),
        json!({ "type": "value", "name": chart.y_axis_label.as_deref().unwrap_or(""), "inverse": chart.inverse_y }),
    );
    if chart.intensity_color {
        let vm_max = max_w.max(1.0);
        meta.insert("scatterBubbleMax".to_string(), json!(vm_max));
        opt.insert(
            "visualMap".to_string(),
            json!({
                "show": chart.legend,
                "min": 0,
                "max": vm_max,
                "dimension": 2,
                "calculable": true,
                "orient": "horizontal",
                "left": "center",
                "bottom": 0,
                "inRange": { "color": ["var(--kxed-primary)", "var(--kxed-warning)", "var(--kxed-danger)"] },
            }),
        );
    } else {
        opt.insert("legend".to_string(), legend_json(chart.legend));
    }
    opt.insert("series".to_string(), Value::Array(series_out));
    let names: Vec<&str> = chart
        .scatter_series
        .iter()
        .map(|s| s.label.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    Some(BuiltOption {
        option: Value::Object(opt),
        meta,
        aria_detail: names.join(", "),
    })
}

#[cfg(test)]
mod tests {
    use super::build_boxplot;
    use crate::Locale;
    use crate::sdui::schema::ClosureCtx;
    use crate::sdui::widgets::{BoxplotGroup, ChartWidget};

    #[test]
    fn boxplot_series_names_follow_locale() {
        let chart = ChartWidget::boxplot()
            .boxplot_group(BoxplotGroup::new("API", 10.0, 20.0, 30.0, 40.0, 50.0).outliers([95.0]));

        let zh = Locale::parse("zh-CN").unwrap();
        let zh_opt = build_boxplot(&chart, &ClosureCtx::empty().with_language(&zh, None))
            .unwrap()
            .option;
        assert_eq!(zh_opt["series"][0]["name"], "分布");
        assert_eq!(zh_opt["series"][1]["name"], "异常值");

        let en = Locale::parse("en").unwrap();
        let en_opt = build_boxplot(&chart, &ClosureCtx::empty().with_language(&en, None))
            .unwrap()
            .option;
        assert_eq!(en_opt["series"][0]["name"], "Distribution");
        assert_eq!(en_opt["series"][1]["name"], "Outlier");
    }
}
