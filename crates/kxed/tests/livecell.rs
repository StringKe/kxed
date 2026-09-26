// Counter 页面用 schema 层的 TextInput 证明 `field:*` wire 契约端到端成立，因此整文件按 sdui feature 编译。
#![cfg(feature = "livecell-sdui")]

use futures_util::StreamExt;
use kxed::plugins::livecell::sdui::TextInput;
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, Effect, EventContext, Html, LiveComponent, LivecellPlugin,
    MountContext, QueryContext, RenderContext,
};
use kxed::{App, RuntimeConfig};
use serde_json::{json, Value};

#[path = "support/livecell.rs"]
mod support;
use support::{event, http, ws_send, Mounted};

/// mount 失败时把业务方的原始错误串带出去等于把连接串与凭据发给浏览器。
struct LeakyPage;

impl LiveComponent for LeakyPage {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        Box::pin(async { Err("postgres://user:pw@db/app connect failed".to_string()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("leaky")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_capability_endpoint_reports_the_configured_limits() {
    let plugin = LivecellPlugin::with_config(kxed::plugins::livecell::LivecellLimits {
        max_operations_per_message: 16,
        max_request_bytes: 8192,
        ..kxed::plugins::livecell::LivecellLimits::default()
    })
    .unwrap()
    .page("/counter", Counter::default)
    .unwrap();
    let config = kxed::ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("livecell.recovery.max_store_bytes", 4096)
        .unwrap()
        .load()
        .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::from_repository(config).unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .expect("start Livecell app");

    let capability = http(running.http, "GET", "/_livecell", None).await;
    assert_eq!(capability.status, 200, "{}", capability.body);
    let body: Value = serde_json::from_str(&capability.body).unwrap();
    assert_eq!(body["limits"]["operations"], 16, "{}", capability.body);
    assert_eq!(body["limits"]["request_bytes"], 8192, "{}", capability.body);
    assert_eq!(body["limits"]["store_bytes"], 4096, "{}", capability.body);
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn component_failures_never_reach_the_browser_verbatim() {
    let plugin = LivecellPlugin::new().page("/leaky", || LeakyPage).unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .expect("start Livecell app");

    let page = http(running.http, "GET", "/leaky", None).await;
    assert_eq!(page.status, 422, "{}", page.body);
    assert!(!page.body.contains("postgres://"), "{}", page.body);
    assert!(!page.body.contains("pw@db"), "{}", page.body);
    running.shutdown().await.expect("shutdown");
}

#[derive(Default)]
struct Counter {
    value: u64,
    name: String,
}

impl LiveComponent for Counter {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:counter");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match event.target.as_str() {
                "increment" => {
                    self.value += 1;
                    context.notify("success", "incremented");
                    context.return_value(self.value);
                    context.dispatch_self("counter:incremented", [json!(self.value)]);
                    Ok(())
                }
                "field:name" => {
                    self.name = event.payload["value"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    Ok(())
                }
                _ => Err("unknown event".to_string()),
            }
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        let input = TextInput::make("name")
            .label("Name")
            .value(&self.name)
            .required()
            .live()
            .render();
        Html::trusted(format!(
            "<section data-livecell-id=\"{}\" x-data=\"{{open:true}}\"><button data-livecell-click=\"increment\">{}</button>{}</section>",
            context.component_id(),
            self.value,
            input.as_str()
        ))
    }

    fn query<'a>(
        &'a self,
        event: ComponentEvent,
        context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if event.target != "value" {
                return Err("unknown query".to_string());
            }
            context.return_value(self.value);
            Ok(())
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn get_query_post_and_websocket_share_the_livecell_runtime() {
    let plugin = LivecellPlugin::new()
        .page("/counter", Counter::default)
        .expect("register counter page");
    let livecell = plugin.runtime();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .expect("start Livecell app");

    let capability = http(running.http, "GET", "/_livecell", None).await;
    assert_eq!(capability.status, 200);
    assert!(capability.body.contains("websocket"));
    let asset = http(running.http, "GET", "/_livecell/runtime.js?v=test", None).await;
    assert_eq!(asset.status, 200);
    assert!(asset
        .headers
        .contains("cache-control: public, max-age=31536000, immutable"));
    assert_eq!(asset.body, kxed::plugins::livecell::sdui::RUNTIME_JS);
    let css = http(
        running.http,
        "GET",
        "/_livecell/assets/livecell.css?v=test",
        None,
    )
    .await;
    assert_eq!(css.status, 200);
    assert!(css.body.contains(".kxed-input"));
    let alpine = http(
        running.http,
        "GET",
        "/_livecell/assets/vendor/alpine.min.js?v=test",
        None,
    )
    .await;
    assert_eq!(alpine.status, 200);

    let page = http(running.http, "GET", "/counter?tab=one", None).await;
    assert_eq!(page.status, 200);
    assert!(!page.body.contains("cdn.jsdelivr.net"));
    let morph_at = page.body.find("alpine-morph.min.js").unwrap();
    let alpine_at = page.body.find("alpine.min.js").unwrap();
    let runtime_at = page.body.find("/runtime.js").unwrap();
    assert!(morph_at < alpine_at && alpine_at < runtime_at);
    assert!(page.body.contains("data-livecell-model=\"field:name\""));
    let mounted = Mounted::parse(&page.body);

    let mut invalid = event(&mounted, 0, "invalid-1", "increment", json!({}));
    invalid["version"] = json!(9);
    let rejected = http(
        running.http,
        "POST",
        "/_livecell",
        Some(&invalid.to_string()),
    )
    .await;
    assert_eq!(rejected.status, 400);

    let mut first = event(&mounted, 0, "http-1", "root", json!({}));
    first["calls"] = json!([{"method": "increment", "params": [], "metadata": {}}]);
    let posted = http(running.http, "POST", "/_livecell", Some(&first.to_string())).await;
    assert_eq!(posted.status, 200, "{}", posted.body);
    let response: Value = serde_json::from_str(&posted.body).unwrap();
    assert_eq!(response["revision"], 1);
    assert_eq!(response["returns"], json!([1]));
    assert_eq!(response["dispatches"][0]["name"], "counter:incremented");
    assert_eq!(response["effects"][0]["kind"], "morph");
    assert!(response["effects"][0]["html"]
        .as_str()
        .unwrap()
        .contains(">1</button>"));

    let mut query = event(&mounted, 1, "query-1", "value", json!({}));
    query["kind"] = json!("query");
    query["calls"] = json!([{"method": "value", "params": [], "metadata": {}}]);
    let queried = http(
        running.http,
        "QUERY",
        "/_livecell",
        Some(&query.to_string()),
    )
    .await;
    assert_eq!(queried.status, 200, "{}", queried.body);
    let queried: Value = serde_json::from_str(&queried.body).unwrap();
    assert_eq!(queried["revision"], 1);
    assert_eq!(queried["returns"], json!([1]));
    assert_eq!(queried["effects"], json!([]));

    let url = format!("ws://{}/_livecell", running.http);
    let (mut socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("WebSocket upgrade");
    let mut connect = event(&mounted, 1, "connect-1", "connect", json!({}));
    connect["kind"] = json!("connect");
    connect["calls"] = json!([]);
    ws_send(&mut socket, &connect).await;
    let connected = socket.next().await.unwrap().unwrap();
    let connected: Value = serde_json::from_str(connected.to_text().unwrap()).unwrap();
    assert_eq!(connected["revision"], 1);
    assert_eq!(connected["effects"][0]["kind"], "morph");
    assert_eq!(connected["effects"][0]["target"], "livecell-notifications");

    let mut partial = event(&mounted, 1, "partial-1", "root", json!({}));
    partial["calls"] = json!([{"method": "increment", "params": [], "metadata": {}}, {"method": "missing", "params": [], "metadata": {}}]);
    let failed = http(
        running.http,
        "POST",
        "/_livecell",
        Some(&partial.to_string()),
    )
    .await;
    assert_eq!(failed.status, 200, "{}", failed.body);
    let failed: Value = serde_json::from_str(&failed.body).unwrap();
    assert_eq!(failed["event_id"], "partial-1");
    assert_eq!(failed["revision"], 2);
    assert_eq!(failed["error"]["operation_index"], 1);
    ws_send(&mut socket, &partial).await;
    let replay: Value =
        serde_json::from_str(socket.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(replay, failed);

    let mut second = event(&mounted, 2, "ws-1", "root", json!({}));
    second["updates"] = json!([{"path": "field:name", "value": "Alice"}]);
    second["calls"] = json!([]);
    ws_send(&mut socket, &second).await;
    let response = socket.next().await.unwrap().unwrap();
    let response: Value = serde_json::from_str(response.to_text().unwrap()).unwrap();
    assert_eq!(response["revision"], 3);
    assert!(response["effects"][0]["html"]
        .as_str()
        .unwrap()
        .contains("Alice"));

    socket.close(None).await.expect("disconnect WebSocket");

    let (mut resumed, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("reconnect WebSocket");
    let mut reconnect = event(&mounted, 3, "connect-2", "connect", json!({}));
    reconnect["kind"] = json!("connect");
    reconnect["calls"] = json!([]);
    ws_send(&mut resumed, &reconnect).await;
    let reconnected = resumed.next().await.unwrap().unwrap();
    let reconnected: Value = serde_json::from_str(reconnected.to_text().unwrap()).unwrap();
    assert_eq!(reconnected["revision"], 3);

    let extension = Effect::custom("plugin:counter", json!({"value": 9})).unwrap();
    assert_eq!(livecell.push("public:counter", extension).await.unwrap(), 1);
    let pushed = resumed.next().await.unwrap().unwrap();
    let pushed: Value = serde_json::from_str(pushed.to_text().unwrap()).unwrap();
    assert_eq!(pushed["event_id"], Value::Null);
    assert_eq!(pushed["effects"][0]["kind"], "plugin:counter");

    let mut drop = event(&mounted, 3, "drop-1", "drop", json!({}));
    drop["kind"] = json!("drop");
    drop["calls"] = json!([]);
    ws_send(&mut resumed, &drop).await;
    let dropped = resumed.next().await.unwrap().unwrap();
    let dropped: Value = serde_json::from_str(dropped.to_text().unwrap()).unwrap();
    assert_eq!(dropped["event_id"], "drop-1");
    assert_eq!(
        livecell
            .push(
                "public:counter",
                Effect::Event {
                    name: "counter:late".to_string(),
                    payload: json!({}),
                },
            )
            .await
            .unwrap(),
        0
    );
    resumed.close(None).await.expect("close resumed WebSocket");
    running.shutdown().await.expect("shutdown");
}
