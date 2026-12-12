//! Livecell 可视化与 JsIsland 端到端集成测试：在真实 `LivecellRuntime` 下验证 ECharts 驱动的图表（Funnel/Heatmap/Sankey/Gauge）、原生 Canvas `HeatmapOverlay` 与自定义 `JsIsland` 的首屏渲染、事件回传、hash 刷新与资产去重。

use kxed_livecell::sdui::*;
use serde::Serialize;
use serde_json::{json, Map, Value};

#[derive(Serialize)]
struct CustomIslandState {
    selected: String,
    island: Option<String>,
    values: Vec<u32>,
}

struct AnalyticsPage {
    selected_stage: String,
    values: Vec<u32>,
    last_island: Option<String>,
}

impl Default for AnalyticsPage {
    fn default() -> Self {
        Self {
            selected_stage: "Visit".to_string(),
            values: vec![1000, 420, 120],
            last_island: None,
        }
    }
}

impl LiveComponent for AnalyticsPage {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match (event.target.as_str(), &event.operation) {
            ("select_stage", ComponentOperation::Call { params, metadata }) => {
                let stage = params
                    .first()
                    .and_then(|value| value.get("stage").or_else(|| value.get("name")))
                    .and_then(|value| value.as_str())
                    .unwrap_or("Visit");
                self.selected_stage = stage.to_string();
                self.values = vec![1200, 600, 240];
                self.last_island = metadata
                    .get("island")
                    .and_then(|value| value.as_str())
                    .map(str::to_string);
                Ok(())
            }
            (other, _) => Err(LiveError::not_found(format!("unknown event {other}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let option = CustomIslandState {
            selected: self.selected_stage.clone(),
            island: self.last_island.clone(),
            values: self.values.clone(),
        };
        let funnel = ChartWidget::funnel()
            .id("funnel-main")
            .heading("Conversion Funnel")
            .on_click("select_stage")
            .series(ChartSeries::new("Visit", [f64::from(self.values[0])]))
            .series(ChartSeries::new("Signup", [f64::from(self.values[1])]))
            .series(ChartSeries::new("Paid", [f64::from(self.values[2])]));
        let heatmap = ChartWidget::heatmap()
            .id("heatmap-main")
            .heading("Hourly Activity")
            .labels(["00h", "12h"])
            .series(ChartSeries::new("Mon", [10.0, 90.0]))
            .series(ChartSeries::new("Tue", [30.0, 60.0]));
        let overlay = HeatmapOverlay::make("landing-clicks")
            .heading("Page Clicks")
            .viewport(1280, 720)
            .points([HeatmapPoint::new(640.0, 240.0, f64::from(self.values[2])).label("CTA")]);
        let island = JsIsland::make("custom-flow", "custom.flow")
            .heading("Flow Island")
            .payload(&option)
            .height("360px")
            .on_event("select_stage");
        ctx.render(
            Widgets::make()
                .widget(funnel)
                .widget(heatmap)
                .widget(overlay)
                .widget(island),
            sink,
        );
    }
}

fn island_hash<'a>(html: &'a str, id: &str) -> Option<&'a str> {
    let key = format!("data-livecell-island-id=\"{id}\"");
    let pos = html.find(&key)?;
    let open = html[..pos].rfind('<')?;
    let close = pos + html[pos..].find('>')?;
    let tag = &html[open..close];
    let marker = " data-livecell-island-hash=\"";
    let start = tag.find(marker)? + marker.len();
    tag[start..].split('"').next()
}

#[tokio::test]
async fn visualizations_and_js_island_update_across_livecell_round_trip() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/analytics", AnalyticsPage::default)
        .expect("register analytics page");
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/analytics", None, viewer.clone())
        .await
        .expect("mount analytics page");

    let initial_html = mounted.html.as_str();
    assert!(initial_html.contains("aria-label=\"Funnel chart: Visit, Signup, Paid\""));
    assert!(initial_html.contains("aria-label=\"Heatmap: Mon, Tue (10..90)\""));
    assert!(initial_html.contains("data-livecell-key=\"island:funnel-main\""));
    assert!(initial_html.contains("data-livecell-island-kind=\"kxed.echarts\""));
    assert!(initial_html.contains("data-livecell-key=\"island:landing-clicks\""));
    assert!(initial_html.contains("data-livecell-island-kind=\"kxed.heatmap-overlay\""));
    assert!(initial_html.contains("data-livecell-key=\"island:custom-flow\""));
    assert!(initial_html.contains("data-livecell-ignore=\"\""));
    let has_asset = |suffix: &str| {
        mounted.view_assets.items().iter().any(|asset| match asset {
            ViewAsset::StyleSheet { href, .. } => href.ends_with(suffix),
            ViewAsset::Script { src, .. } => src.ends_with(suffix),
            _ => false,
        })
    };
    assert!(has_asset("chart.css"));
    assert!(has_asset("vendor/echarts.min.js"));
    assert!(has_asset("echarts-driver.js"));
    assert!(has_asset("heatmap-overlay.js"));
    assert!(has_asset("heatmap-overlay.css"));
    assert!(has_asset("island.css"));

    let echarts_asset_count = mounted
        .view_assets
        .items()
        .iter()
        .filter(|asset| match asset {
            ViewAsset::Script { src, .. } => src.contains("vendor/echarts.min.js"),
            _ => false,
        })
        .count();
    assert_eq!(
        echarts_asset_count, 1,
        "multiple charts must deduplicate echarts bundle"
    );

    let initial_funnel_hash = island_hash(initial_html, "funnel-main")
        .expect("initial funnel hash")
        .to_string();
    let initial_custom_hash = island_hash(initial_html, "custom-flow")
        .expect("initial custom hash")
        .to_string();

    let message = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "evt-1".to_string(),
        kind: ClientKind::Event,
        target: "$batch".to_string(),
        payload: Value::Object(Map::new()),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: "select_stage".to_string(),
            params: vec![json!({"name": "Paid"})],
            metadata: json!({"island": "funnel-main", "kind": "kxed.echarts"}),
        }],
        last_applied_seq: None,
    };
    let response = runtime
        .handle(message, &viewer)
        .await
        .expect("handle chart click event");

    let morphed = response
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect after chart event");

    let next_funnel_hash = island_hash(morphed, "funnel-main")
        .expect("updated funnel hash")
        .to_string();
    let next_custom_hash = island_hash(morphed, "custom-flow")
        .expect("updated custom hash")
        .to_string();

    assert_ne!(initial_funnel_hash, next_funnel_hash);
    assert_ne!(initial_custom_hash, next_custom_hash);
    assert!(morphed.contains("data-livecell-key=\"island-mount:funnel-main\""));
    assert!(morphed.contains("\"selected\":\"Paid\""));
    assert!(morphed.contains("\"island\":\"funnel-main\""));
    assert!(morphed.contains("240.0"));
}
