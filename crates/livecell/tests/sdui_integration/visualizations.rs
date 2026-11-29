//! Livecell 可视化与 JsIsland 端到端集成测试：在真实 `LivecellRuntime` 下验证 Funnel/Heatmap SVG 图表与 JsIsland 的首屏渲染、事件回传、hash 刷新与资产去重。

use kxed_livecell::sdui::*;
use serde::Serialize;
use serde_json::{json, Map, Value};

#[derive(Serialize)]
struct EchartsOption {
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
                    .and_then(|value| value.get("stage"))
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

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let option = EchartsOption {
            selected: self.selected_stage.clone(),
            island: self.last_island.clone(),
            values: self.values.clone(),
        };
        let funnel = ChartWidget::funnel()
            .heading("Conversion Funnel")
            .series(ChartSeries::new("Visit", [f64::from(self.values[0])]))
            .series(ChartSeries::new("Signup", [f64::from(self.values[1])]))
            .series(ChartSeries::new("Paid", [f64::from(self.values[2])]));
        let heatmap = ChartWidget::heatmap()
            .heading("Hourly Activity")
            .labels(["00h", "12h"])
            .series(ChartSeries::new("Mon", [10.0, 90.0]))
            .series(ChartSeries::new("Tue", [30.0, 60.0]));
        let island = JsIsland::make("echarts-sankey", "echarts")
            .heading("Flow Island")
            .payload(&option)
            .height("360px")
            .on_event("select_stage")
            .script(script!(remote: "https://cdn.example.test/echarts.min.js"));
        ctx.render(
            Widgets::make()
                .widget(funnel)
                .widget(heatmap)
                .widget(island),
        )
    }
}

fn attribute_value<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let marker = format!(" {name}=\"");
    let start = html.find(&marker)? + marker.len();
    html[start..].split('"').next()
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

    let initial_html = mounted.html.__rendered();
    assert!(initial_html.contains("aria-label=\"Funnel chart: Visit, Signup, Paid\""));
    assert!(initial_html.contains("aria-label=\"Heatmap: Mon, Tue (10..90)\""));
    assert!(initial_html.contains("data-livecell-key=\"island:echarts-sankey\""));
    assert!(initial_html.contains("data-livecell-key=\"island-mount:echarts-sankey\""));
    assert!(initial_html.contains("data-livecell-ignore=\"\""));
    assert!(initial_html.contains("data-livecell-island-kind=\"echarts\""));
    assert!(initial_html.contains("data-livecell-island-events=\"[&quot;select_stage&quot;]\""));
    assert!(mounted.html.assets().file("chart.css").is_some());
    assert!(mounted.html.assets().file("island.css").is_some());
    assert!(mounted
        .html
        .assets()
        .descriptors()
        .iter()
        .any(|asset| asset.key() == "script:remote:https://cdn.example.test/echarts.min.js"));

    let initial_hash = attribute_value(initial_html, "data-livecell-island-hash")
        .expect("initial island hash")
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
            params: vec![json!({"stage": "Paid"})],
            metadata: json!({"island": "echarts-sankey", "kind": "echarts"}),
        }],
    };
    let response = runtime
        .handle(message, &viewer)
        .await
        .expect("handle island emit event");

    let morphed = response
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect after island event");

    let next_hash = attribute_value(morphed, "data-livecell-island-hash")
        .expect("updated island hash")
        .to_string();

    assert_ne!(initial_hash, next_hash);
    assert!(morphed.contains("data-livecell-key=\"island:echarts-sankey\""));
    assert!(morphed.contains("data-livecell-key=\"island-mount:echarts-sankey\""));
    assert!(morphed.contains("\"selected\":\"Paid\""));
    assert!(morphed.contains("\"island\":\"echarts-sankey\""));
    assert!(morphed.contains("<title>Paid: 240 (step 40%, overall 20%)</title>"));
}
