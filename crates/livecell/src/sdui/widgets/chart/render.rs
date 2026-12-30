//! 图表岛屿渲染器：将 ECharts 选项载荷挂入 `JsIsland`，按需附带 `vendor/echarts.min.js`、`echarts-driver.js` 与 `chart.css`。

use super::data_table::{self, Drill};
use super::option::{self, BuiltOption};
use super::{ChartRenderer, ChartTheme, ChartWidget, number_format};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::widgets::{JsIsland, Widget};
use crate::sdui::{RenderSink, push_style};
use serde_json::{Map, Value, json};

pub(super) const ECHARTS_ISLAND_KIND: &str = "kxed.echarts";
const DEFAULT_CHART_HEIGHT: &str = "280px";

pub(super) fn render(chart: &ChartWidget, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    if crate::sdui::schema::nested::collecting(ctx) {
        return;
    }
    let Some(mut built) = option::build(chart, ctx) else {
        let msg = chart.empty_message.get(ctx);
        sink.render(crate::view! {
            <p class="kxed-chart-empty">{&msg}</p>
        });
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
    let (formats, format_meta) = number_format::resolve(chart, &built.option);
    let drillable = chart.on_click.is_some();
    let table = data_table::from_option(&built.option, &built.meta, &formats, drillable);
    if let Some(meta) = format_meta {
        built.meta.insert("numberFormats".to_string(), meta);
    }
    let summary = table.summary(ctx);
    let payload = json!({
        "option": built.option,
        "meta": built.meta,
        "renderer": chart.renderer.as_str(),
        "theme": chart.theme.as_str(),
        "ariaLabel": aria_label,
        "events": events_map,
    });
    let mut wrapper = vec![("role", "img"), ("aria-label", aria_label.as_str())];
    if let Some(summary) = &summary {
        wrapper.push(("aria-description", summary.as_str()));
    }
    render_echarts_island(
        id.clone(),
        payload,
        (
            chart.height.as_deref().unwrap_or(DEFAULT_CHART_HEIGHT),
            chart.min_height.as_deref(),
        ),
        &allowed_events,
        &wrapper,
        ctx,
        sink,
    );
    // 表放在 `role=img` 容器外面，容器里的内容读屏读不到。
    let drill = chart.on_click.as_deref().map(|action| Drill {
        action,
        island: &id,
        kind: ECHARTS_ISLAND_KIND,
    });
    table.render(&aria_label, drill.as_ref(), ctx, sink);
}

/// 供 `ChartWidget` 与 `GaugeChart` 共用的 ECharts `JsIsland` 渲染入口。
pub(super) fn render_echarts_island(
    id: String,
    payload: Value,
    (height, min_height): (&str, Option<&str>),
    events: &[String],
    wrapper_attrs: &[(&str, &str)],
    ctx: &ClosureCtx<'_>,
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
    let mut attrs = crate::AttrBag::new().attr("class", ElementKind::CHART.default_classes());
    for &(name, value) in wrapper_attrs {
        attrs = attrs.attr(name, value);
    }
    let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
        island.body(ctx, s);
    });
    sink.render(crate::view! {
        <div ..&attrs>{&body}</div>
    });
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
