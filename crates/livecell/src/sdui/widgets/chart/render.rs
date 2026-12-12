//! 图表岛屿渲染器：将 ECharts 选项载荷挂入 `JsIsland`，按需附带 `vendor/echarts.min.js`、`echarts-driver.js` 与 `chart.css`。

use super::option::{self, BuiltOption};
use super::{ChartRenderer, ChartTheme, ChartWidget};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::widgets::{JsIsland, Widget};
use crate::sdui::{push_style, RenderSink};
use serde_json::{json, Map, Value};

pub(super) const ECHARTS_ISLAND_KIND: &str = "kxed.echarts";
const DEFAULT_CHART_HEIGHT: &str = "280px";

pub(super) fn render(chart: &ChartWidget, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let Some(built) = option::build(chart, ctx) else {
        sink.buf.push_static("<p class=\"kxed-chart-empty\">");
        sink.buf.push_escaped(&chart.empty_message.get(ctx));
        sink.buf.push_static("</p>");
        push_style(sink, crate::sdui::style!(file: "assets/chart.css"));
        return;
    };
    let aria_label = build_aria_label(chart, &built, ctx);
    let id = resolve_id(chart, &aria_label);
    let mut events_map = Map::new();
    let mut allowed_events = Vec::new();
    if let Some(click) = &chart.on_click {
        events_map.insert("click".to_string(), json!(click));
        allowed_events.push(click.clone());
    }
    if let Some(legend_change) = &chart.on_legend_change {
        events_map.insert("legendChange".to_string(), json!(legend_change));
        allowed_events.push(legend_change.clone());
    }
    let payload = json!({
        "option": built.option,
        "meta": built.meta,
        "renderer": chart.renderer.as_str(),
        "theme": chart.theme.as_str(),
        "ariaLabel": aria_label,
        "events": events_map,
    });
    render_echarts_island(
        id,
        payload,
        chart.height.as_deref().unwrap_or(DEFAULT_CHART_HEIGHT),
        chart.min_height.as_deref(),
        &allowed_events,
        &[("role", "img"), ("aria-label", &aria_label)],
        sink,
    );
}

/// 供 `ChartWidget` 与 `GaugeChart` 共用的 ECharts `JsIsland` 渲染入口。
pub(super) fn render_echarts_island(
    id: String,
    payload: Value,
    height: &str,
    min_height: Option<&str>,
    events: &[String],
    wrapper_attrs: &[(&str, &str)],
    sink: &mut RenderSink<'_>,
) {
    let mut island = JsIsland::make(id, ECHARTS_ISLAND_KIND)
        .payload(&payload)
        .height(height)
        .on_events(events.iter().cloned())
        .script(crate::sdui::script!(file: "assets/vendor/echarts.min.js"))
        .script(crate::sdui::script!(file: "assets/echarts-driver.js"))
        .style(crate::sdui::style!(file: "assets/chart.css"));
    if let Some(min_h) = min_height {
        island = island.min_height(min_h);
    }
    sink.buf.push_static("<div class=\"");
    sink.buf
        .push_attr_escaped(ElementKind::CHART.default_classes());
    sink.buf.push_static("\"");
    for &(name, value) in wrapper_attrs {
        sink.buf.push_static(" ");
        sink.buf.push_raw(name);
        sink.buf.push_static("=\"");
        sink.buf.push_attr_escaped(value);
        sink.buf.push_static("\"");
    }
    sink.buf.push_static(">");
    island.body(&ClosureCtx::empty(), sink);
    sink.buf.push_static("</div>");
    push_style(sink, crate::sdui::style!(file: "assets/chart.css"));
}

pub(super) fn gauge_payload(
    option: Value,
    unit: &str,
    aria_label: &str,
    renderer: ChartRenderer,
    theme: ChartTheme,
) -> Value {
    let mut meta = Map::new();
    if !unit.is_empty() {
        meta.insert("gaugeUnit".to_string(), json!(unit));
    }
    json!({
        "option": option,
        "meta": meta,
        "renderer": renderer.as_str(),
        "theme": theme.as_str(),
        "ariaLabel": aria_label,
        "events": {},
    })
}

fn build_aria_label(chart: &ChartWidget, built: &BuiltOption, ctx: &ClosureCtx<'_>) -> String {
    let kind_name = chart.kind.label(ctx);
    if built.aria_detail.is_empty() {
        kind_name
    } else {
        format!("{kind_name}: {}", built.aria_detail)
    }
}

fn resolve_id(chart: &ChartWidget, aria_label: &str) -> String {
    if let Some(id) = &chart.id {
        return id.clone();
    }
    let mut parts: Vec<&str> = vec![chart.kind.slug(), aria_label];
    for s in &chart.series {
        parts.push(s.label());
    }
    for n in &chart.sankey_nodes {
        parts.push(&n.id);
    }
    for g in &chart.boxplot_groups {
        parts.push(&g.label);
    }
    for s in &chart.scatter_series {
        parts.push(&s.label);
    }
    option::stable_chart_id(&format!("chart-{}", chart.kind.slug()), &parts)
}
