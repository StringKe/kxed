use crate::sink::{FixtureSink, SinkEvents};
use axum::extract::ws::WebSocket;
use axum::extract::{State, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use kxed_core::plugin::AppState;
use kxed_core::{ConnectionSink, RequestContext, Ws, WsHandlerFn};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message as ClientMessage;

type BoxError = Box<dyn std::error::Error>;

#[derive(Clone)]
struct ServeState {
    handler: WsHandlerFn,
    app: AppState,
    events: SinkEvents,
    done: mpsc::UnboundedSender<String>,
}

pub struct RoundTrip {
    pub replies: Vec<String>,
    pub events: Vec<String>,
    pub outcome: String,
}

/// 把 seal 出来的 plugin WebSocket handler 挂到真实 axum server 上，用真实客户端跑一轮往返。
pub async fn round_trip(
    handler: WsHandlerFn,
    app: AppState,
    requests: &[&str],
) -> Result<RoundTrip, BoxError> {
    let events = SinkEvents::default();
    let (done, mut finished) = mpsc::unbounded_channel();
    let state = ServeState {
        handler,
        app,
        events: events.clone(),
        done,
    };
    let router = Router::new().route("/ws", get(upgrade)).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move { axum::serve(listener, router).await });

    let replies = client_exchange(&format!("ws://{address}/ws"), requests).await?;
    let outcome = finished
        .recv()
        .await
        .unwrap_or_else(|| "dropped".to_owned());
    server.abort();
    Ok(RoundTrip {
        replies,
        events: events.snapshot(),
        outcome,
    })
}

async fn client_exchange(url: &str, requests: &[&str]) -> Result<Vec<String>, BoxError> {
    let (mut client, _) = tokio_tungstenite::connect_async(url).await?;
    let mut replies = Vec::new();
    for text in requests {
        let payload = format!("{{\"text\":\"{text}\"}}");
        client.send(ClientMessage::Text(payload.into())).await?;
        while let Some(message) = client.next().await {
            if let ClientMessage::Text(reply) = message? {
                replies.push(reply.to_string());
                break;
            }
        }
    }
    client.send(ClientMessage::Close(None)).await?;
    while let Some(Ok(_)) = client.next().await {}
    Ok(replies)
}

async fn upgrade(State(state): State<ServeState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| drive(state, socket))
}

async fn drive(state: ServeState, socket: WebSocket) {
    let (mut writer, reader) = socket.split();
    let (outbound, mut queued) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(message) = queued.recv().await {
            if writer.send(message).await.is_err() {
                break;
            }
        }
    });
    let request = RequestContext::new("ws-plugin-consumer", state.app.clone());
    let sink: Arc<dyn ConnectionSink> = Arc::new(FixtureSink::new(outbound, request, state.events));
    // watch sender 必须活到 handler 返回：`Ws` 把 sender 关闭当作进程关停并立刻结束读循环。
    let (_shutdown, signal) = watch::channel(false);
    let outcome = match (state.handler)(Ws::new(reader, sink, signal)).await {
        Ok(()) => "ok".to_owned(),
        Err(error) => error.to_string(),
    };
    let _ = state.done.send(outcome);
}
