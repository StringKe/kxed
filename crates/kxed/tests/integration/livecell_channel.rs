//! 应用没有给 `TopicAuthorizer` 时，Livecell 页面订阅 topic 按 `App::channel` 的规则表判定，
//! 同一个 topic 在 Livecell 首屏与 channels WebSocket 上得到同一结论。

use crate::support::http;
use futures_util::{SinkExt, StreamExt};
use kxed::net::channels;
use kxed::plugins::livecell::{
    Html, LiveComponent, LiveResult, LivecellPlugin, MountCtx, RenderCtx,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

struct Order;

impl LiveComponent for Order {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let id = ctx.param("id").unwrap_or_default().to_owned();
        ctx.subscribe(format!("orders.{id}"));
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::text("order")
    }
}

fn app() -> App {
    let plugin = LivecellPlugin::new()
        .page("/orders/{id}", || Order)
        .expect("page");
    App::new()
        .config(crate::ephemeral::config())
        .channel("orders.{id}", |_, params: ChannelParams| async move {
            Ok(params.get::<i64>("id")? == 42)
        })
        .ws("/ws", channels())
        .plugin(plugin)
}

async fn subscribe(addr: std::net::SocketAddr, topic: &str) -> Value {
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .expect("WebSocket connect");
    let frame = json!({"type": "subscribe", "topic": topic}).to_string();
    socket
        .send(Message::Text(frame.into()))
        .await
        .expect("send");
    let reply = tokio::time::timeout(EVENT_LIMIT, socket.next())
        .await
        .expect("a reply in time")
        .expect("the socket stays open")
        .expect("WebSocket read");
    serde_json::from_str(reply.to_text().expect("text reply")).expect("JSON reply")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn livecell_channel_rules_agree_with_the_websocket_channels() {
    let running = app().start().await.expect("start");
    let addr = running.http_addr();

    let allowed = http(addr, "GET", "/orders/42", None).await;
    assert_eq!(allowed.status, 200, "{}", allowed.body);
    assert_eq!(subscribe(addr, "orders.42").await["type"], "subscribed");

    let denied = http(addr, "GET", "/orders/7", None).await;
    assert_eq!(denied.status, 403, "{}", denied.body);
    assert_eq!(
        subscribe(addr, "orders.7").await,
        json!({"type": "denied", "topic": "orders.7", "status": 403, "error": "channel_denied"})
    );
    running.shutdown().await.expect("shutdown");
}
