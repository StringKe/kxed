//! 浏览器回到可见时发的探活帧只换回一帧 ack：不执行组件、不推进 revision、不断开连接。

use super::support::{event, http, ws_send, Mounted};
use futures_util::StreamExt;
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    RenderContext,
};
use kxed::{App, RuntimeConfig};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone, Default)]
struct Counter {
    runs: Arc<AtomicUsize>,
}

impl LiveComponent for Counter {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            self.runs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("counter")
    }
}

async fn next_json<S>(socket: &mut S) -> Value
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    match tokio::time::timeout(Duration::from_secs(5), socket.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str(&text).unwrap(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_probe_frame_is_answered_with_an_ack_and_leaves_the_connection_and_page_untouched() {
    let counter = Counter::default();
    let factory = counter.clone();
    let plugin = LivecellPlugin::new()
        .page("/counter", move || factory.clone())
        .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mounted = Mounted::parse(&http(running.http, "GET", "/counter", None).await.body);
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("WebSocket upgrade");
    let mut connect = event(&mounted, 0, "connect-1", "connect", json!({ "ack": true }));
    connect["kind"] = json!("connect");
    connect["calls"] = json!([]);
    ws_send(&mut socket, &connect).await;
    let connected = next_json(&mut socket).await;
    assert!(connected.get("error").is_none(), "{connected}");

    ws_send(&mut socket, &json!({ "$kxed": "ping", "id": "probe" })).await;
    assert_eq!(
        next_json(&mut socket).await,
        json!({ "$kxed": "ack", "id": "probe" })
    );
    assert_eq!(
        counter.runs.load(Ordering::SeqCst),
        0,
        "a probe never runs the component"
    );

    let command = event(&mounted, 0, "after-probe", "go", json!({}));
    ws_send(&mut socket, &command).await;
    let mut reply = next_json(&mut socket).await;
    if reply.get("$kxed").is_some() {
        assert_eq!(reply, json!({ "$kxed": "ack", "id": "after-probe" }));
        reply = next_json(&mut socket).await;
    }
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(
        reply["revision"], 1,
        "the probe did not consume a revision: {reply}"
    );
    assert_eq!(counter.runs.load(Ordering::SeqCst), 1);
    running.shutdown().await.unwrap();
}
