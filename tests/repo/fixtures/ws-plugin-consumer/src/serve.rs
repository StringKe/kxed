use crate::sink::{FixtureSink, SinkEvents};
use futures_util::{SinkExt, StreamExt};
use kxed_core::http::ws::{CloseFrame, Utf8Bytes, WsError, WsMessage};
use kxed_core::plugin::AppState;
use kxed_core::{ConnectionSink, RequestContext, Ws, WsHandlerFn};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::{
    protocol::CloseFrame as TungsteniteCloseFrame, Error as TungsteniteError,
    Message as TungsteniteMessage,
};
use tokio_tungstenite::WebSocketStream;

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
    task: tokio::task::JoinHandle<()>,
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
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let state = state.clone();
            tokio::spawn(async move {
                if let Ok(socket) = tokio_tungstenite::accept_async(stream).await {
                    drive(state, socket).await;
                }
            });
        }
    });
    Ok(Server {
        url: format!("ws://{address}/ws"),
        events,
        finished,
        task,
    })
}

/// 把 seal 出来的 plugin WebSocket handler 挂到真实 TCP WebSocket server 上，用真实客户端跑一轮往返。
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
    let close_frame = matches!(client.next().await, Some(Ok(TungsteniteMessage::Close(_))));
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
        client
            .send(TungsteniteMessage::Text(payload.into()))
            .await?;
        while let Some(message) = client.next().await {
            if let TungsteniteMessage::Text(reply) = message? {
                replies.push(reply.to_string());
                break;
            }
        }
    }
    client.send(TungsteniteMessage::Close(None)).await?;
    while let Some(Ok(_)) = client.next().await {}
    Ok(replies)
}

async fn drive(state: ServeState, socket: WebSocketStream<TcpStream>) {
    let (mut writer, reader) = socket.split();
    let (outbound, mut queued) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(message) = queued.recv().await {
            let is_close = matches!(message, WsMessage::Close(_));
            if writer.send(to_tungstenite(message)).await.is_err() || is_close {
                break;
            }
        }
    });
    let inbound = reader.filter_map(|item| async move {
        match item {
            Ok(msg) => from_tungstenite(msg).map(Ok),
            Err(err) => Some(Err(map_error(err))),
        }
    });
    let request = RequestContext::new("ws-plugin-consumer", state.app.clone());
    let sink: Arc<dyn ConnectionSink> = Arc::new(FixtureSink::new(outbound, request, state.events));
    let (shutdown, signal) = watch::channel(false);
    let _held = state.hold_shutdown.then_some(shutdown);
    let outcome = match (state.handler)(Ws::new(inbound, sink, signal)).await {
        Ok(()) => "ok".to_owned(),
        Err(error) => error.to_string(),
    };
    let _ = state.done.send(outcome);
}

fn to_tungstenite(msg: WsMessage) -> TungsteniteMessage {
    match msg {
        WsMessage::Text(text) => TungsteniteMessage::Text(text.as_str().to_owned().into()),
        WsMessage::Binary(bytes) => TungsteniteMessage::Binary(bytes),
        WsMessage::Ping(bytes) => TungsteniteMessage::Ping(bytes),
        WsMessage::Pong(bytes) => TungsteniteMessage::Pong(bytes),
        WsMessage::Close(frame) => {
            TungsteniteMessage::Close(frame.map(|f| TungsteniteCloseFrame {
                code: f.code.into(),
                reason: f.reason.as_str().to_owned().into(),
            }))
        }
    }
}

fn from_tungstenite(msg: TungsteniteMessage) -> Option<WsMessage> {
    match msg {
        TungsteniteMessage::Text(text) => {
            Some(WsMessage::Text(Utf8Bytes::from(text.as_str().to_owned())))
        }
        TungsteniteMessage::Binary(bytes) => Some(WsMessage::Binary(bytes)),
        TungsteniteMessage::Ping(bytes) => Some(WsMessage::Ping(bytes)),
        TungsteniteMessage::Pong(bytes) => Some(WsMessage::Pong(bytes)),
        TungsteniteMessage::Close(frame) => Some(WsMessage::Close(frame.map(|f| CloseFrame {
            code: u16::from(f.code),
            reason: Utf8Bytes::from(f.reason.as_str().to_owned()),
        }))),
        TungsteniteMessage::Frame(_) => None,
    }
}

fn map_error(err: TungsteniteError) -> WsError {
    match err {
        TungsteniteError::ConnectionClosed | TungsteniteError::AlreadyClosed => WsError::Closed,
        other => WsError::Other(other.to_string()),
    }
}
