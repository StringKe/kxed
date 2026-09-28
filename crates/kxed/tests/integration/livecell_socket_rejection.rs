//! WebSocket 上只否定单条命令的拒绝必须回一条命令错误，浏览器才不会把它当作断线重连。

use super::support::{event, http, ws_send, Mounted};
use futures_util::StreamExt;
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    RenderContext,
};
use kxed::{App, Running, RuntimeConfig};
use serde_json::{json, Value};
use std::time::Duration;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Start;

impl LiveComponent for Start {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("start")
    }
}

async fn start() -> (Running, Mounted) {
    let plugin = LivecellPlugin::new().page("/start", || Start).unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mounted = Mounted::parse(&http(running.http, "GET", "/start", None).await.body);
    (running, mounted)
}

fn command(mounted: &Mounted, kind: &str, revision: u64, event_id: &str, target: &str) -> Value {
    let mut frame = event(mounted, revision, event_id, target, json!({}));
    frame["kind"] = json!(kind);
    frame["calls"] = json!([]);
    frame
}

async fn open(running: &Running, mounted: &Mounted, revision: u64) -> (Socket, Option<Value>) {
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/_livecell", running.http))
            .await
            .expect("WebSocket upgrade");
    ws_send(
        &mut socket,
        &command(mounted, "connect", revision, "connect-1", "connect"),
    )
    .await;
    let reply = next(&mut socket).await;
    (socket, reply)
}

async fn next(socket: &mut Socket) -> Option<Value> {
    match tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("frame or close")
    {
        Some(Ok(tokio_tungstenite::tungstenite::Message::Text(text))) => {
            Some(serde_json::from_str(&text).unwrap())
        }
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rejected_websocket_navigation_fails_only_that_command() {
    let (running, mounted) = start().await;
    let (mut socket, connected) = open(&running, &mounted, 0).await;
    assert_eq!(connected.expect("connect ack")["event_id"], "connect-1");

    ws_send(
        &mut socket,
        &command(&mounted, "navigate", 0, "nav-1", "/missing"),
    )
    .await;
    let rejected = next(&mut socket)
        .await
        .expect("a command error, not a close");
    assert_eq!(rejected["event_id"], "nav-1", "{rejected}");
    assert_eq!(rejected["error"]["code"], "not_found", "{rejected}");
    assert_eq!(rejected["revision"], 0, "{rejected}");

    ws_send(&mut socket, &event(&mounted, 0, "e-1", "noop", json!({}))).await;
    let answered = next(&mut socket)
        .await
        .expect("the connection stays usable");
    assert_eq!(answered["event_id"], "e-1", "{answered}");
    assert!(answered.get("error").is_none(), "{answered}");
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_websocket_connect_behind_the_page_revision_answers_revision_conflict() {
    let (running, mounted) = start().await;
    let (mut first, _) = open(&running, &mounted, 0).await;
    ws_send(&mut first, &event(&mounted, 0, "e-1", "noop", json!({}))).await;
    assert_eq!(next(&mut first).await.expect("event reply")["revision"], 1);
    drop(first);

    let (mut stale, reply) = open(&running, &mounted, 0).await;
    let reply = reply.expect("a revision conflict, not a bare close");
    assert_eq!(reply["event_id"], "connect-1", "{reply}");
    assert_eq!(reply["error"]["code"], "revision_conflict", "{reply}");
    assert_eq!(
        next(&mut stale).await,
        None,
        "the diverged connection is not attached"
    );
    running.shutdown().await.unwrap();
}
