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
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message as ClientMessage;

type BoxError = Box<dyn std::error::Error>;

#[derive(Clone)]
struct ServeState {
    handler: WsHandlerFn,
    app: AppState,
    events: SinkEvents,
    done: mpsc::UnboundedSender<String>,
    hold_shutdown: bool,
}

pub struct RoundTrip {
    pub replies: Vec<String>,
    pub events: Vec<String>,
    pub outcome: String,
}

pub struct ServerClose {
    pub outcome: String,
    pub events: Vec<String>,
    pub close_frame: bool,
}

struct Server {
    url: String,
    events: SinkEvents,
    finished: mpsc::UnboundedReceiver<String>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Server {
    async fn outcome(&mut self) -> String {
        self.finished
            .recv()
            .await
            .unwrap_or_else(|| "dropped".to_owned())
    }
}

async fn serve(
    handler: WsHandlerFn,
    app: AppState,
    hold_shutdown: bool,
) -> Result<Server, BoxError> {
    let events = SinkEvents::default();
    let (done, finished) = mpsc::unbounded_channel();
    let state = ServeState {
        handler,
        app,
        events: events.clone(),
        done,
        hold_shutdown,
    };
    let router = Router::new().route("/ws", get(upgrade)).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let task = tokio::spawn(async move { axum::serve(listener, router).await });
    Ok(Server {
        url: format!("ws://{address}/ws"),
        events,
        finished,
        task,
    })
}

/// 把 seal 出来的 plugin WebSocket handler 挂到真实 axum server 上，用真实客户端跑一轮往返。
pub async fn round_trip(
    handler: WsHandlerFn,
    app: AppState,
    requests: &[&str],
) -> Result<RoundTrip, BoxError> {
    let mut server = serve(handler, app, true).await?;
    let replies = client_exchange(&server.url, requests).await?;
    let outcome = server.outcome().await;
    server.task.abort();
    Ok(RoundTrip {
        replies,
        events: server.events.snapshot(),
        outcome,
    })
}

/// host 丢弃 shutdown sender 时客户端一帧不发，handler 也必须自行结束并由服务端发出 Close。
pub async fn dropped_shutdown_sender(
    handler: WsHandlerFn,
    app: AppState,
) -> Result<ServerClose, BoxError> {
    let mut server = serve(handler, app, false).await?;
    let (mut client, _) = tokio_tungstenite::connect_async(&server.url).await?;
    let outcome = tokio::time::timeout(Duration::from_secs(5), server.outcome()).await?;
    let close_frame = matches!(client.next().await, Some(Ok(ClientMessage::Close(_))));
    server.task.abort();
    Ok(ServerClose {
        outcome,
        events: server.events.snapshot(),
        close_frame,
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
    let (shutdown, signal) = watch::channel(false);
    let _held = state.hold_shutdown.then_some(shutdown);
    let outcome = match (state.handler)(Ws::new(reader, sink, signal)).await {
        Ok(()) => "ok".to_owned(),
        Err(error) => error.to_string(),
    };
    let _ = state.done.send(outcome);
}
