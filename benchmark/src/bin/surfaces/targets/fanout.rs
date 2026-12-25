use super::support::{IO_LIMIT, WsMessage, WsSocket, config, text};
use crate::load::{CallFuture, Client, OpenFuture, Outcome, StopFuture, Target};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use kxed::error::Reject;
use kxed::http::StatusCode;
use kxed::net::{Ws, WsFrame};
use kxed::prelude::event;
use kxed::presence::{AppCtxPush, BroadcastError};
use kxed::{App, AppErr};
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

const PAYLOAD_BYTES: usize = 64;
const SUBSCRIBERS: usize = 16;
const JOINED: &[u8] = b"joined";
const BROADCAST_CAPACITY: usize = 128;

#[event]
struct S6Publish {
    sequence: u64,
    payload: Bytes,
}

type Parse = fn(WsMessage) -> Result<u64, String>;

/// 一次 `call` 等于一条发布消息扇出给该分组全部 `SUBSCRIBERS` 个订阅者：无论投递给几个连接都只计一次操作。
/// kxed 模式经 topic `join`/`broadcast` 扇出，axum 模式用同语义的 `tokio::sync::broadcast` 对照。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (addr, parse, stop): (SocketAddr, Parse, StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .config(config(&[])?)
                .ws("/ws/pub", publish_kxed)
                .ws("/ws/sub", subscribe_kxed)
                .start()
                .await
                .map_err(text)?;
            let addr = running.ws_addr().ok_or("WebSocket listener is disabled")?;
            (
                addr,
                sequence_from_kxed as Parse,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "axum" => {
            let listener = TcpListener::bind("127.0.0.1:0").await.map_err(text)?;
            let addr = listener.local_addr().map_err(text)?;
            let state = ControlState::default();
            let server = tokio::spawn(serve_control(listener, state));
            (
                addr,
                sequence_from_control as Parse,
                Box::pin(async move {
                    server.abort();
                    Ok(())
                }),
            )
        }
        other => return Err(format!("S6 has no mode {other}")),
    };
    let deliveries = Arc::new(AtomicU64::new(0));
    let rejected = Arc::new(AtomicU64::new(0));
    let groups = Arc::new(AtomicU32::new(0));
    let (extras_deliveries, extras_rejected) = (deliveries.clone(), rejected.clone());
    let open = move || -> OpenFuture {
        let group = groups.fetch_add(1, Ordering::Relaxed);
        let (deliveries, rejected) = (deliveries.clone(), rejected.clone());
        Box::pin(async move {
            Ok(
                Box::new(Fanout::open(addr, group, parse, deliveries, rejected).await?)
                    as Box<dyn Client>,
            )
        })
    };
    Ok(Target::new(open, stop).with_extras(move || {
        BTreeMap::from([
            (
                "deliveries".to_string(),
                extras_deliveries.load(Ordering::Relaxed) as f64,
            ),
            (
                "publish_rejected".to_string(),
                extras_rejected.load(Ordering::Relaxed) as f64,
            ),
        ])
    }))
}

fn topic(group: u32) -> String {
    format!("kxed-surfaces-s6-{group}")
}

async fn publish_kxed(mut ws: Ws) -> Result<(), AppErr> {
    while let Some(frame) = ws.recv().await? {
        let WsFrame::Binary(bytes) = frame else {
            return Err(bad_frame("S6 publish expects binary frames"));
        };
        if bytes.len() < 12 {
            return Err(bad_frame("S6 publish frame is too short"));
        }
        let group = u32::from_le_bytes(bytes[..4].try_into().expect("4 bytes"));
        let sequence = u64::from_le_bytes(bytes[4..12].try_into().expect("8 bytes"));
        let event = S6Publish {
            sequence,
            payload: bytes.slice(12..),
        };
        let status = match ws.broadcast(&topic(group), event).await {
            Ok(()) => 0_u8,
            Err(BroadcastError::Rejected(Reject::Busy)) => 1_u8,
            Err(other) => return Err(other.into()),
        };
        if ws.send_bytes(ack(status, sequence)).is_err() {
            break;
        }
    }
    Ok(())
}

async fn subscribe_kxed(mut ws: Ws) -> Result<(), AppErr> {
    let frame = ws
        .recv()
        .await?
        .ok_or_else(|| bad_frame("S6 subscribe closed before declaring a group"))?;
    let WsFrame::Binary(bytes) = frame else {
        return Err(bad_frame("S6 subscribe expects a binary group frame"));
    };
    let group: [u8; 4] = bytes[..]
        .try_into()
        .map_err(|_| bad_frame("S6 subscribe group frame must be 4 bytes"))?;
    ws.join(&topic(u32::from_le_bytes(group)))?;
    ws.send_bytes(Bytes::from_static(JOINED))?;
    while ws.recv().await?.is_some() {}
    Ok(())
}

fn bad_frame(message: &'static str) -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, message)
}

fn ack(status: u8, sequence: u64) -> Bytes {
    let mut frame = Vec::with_capacity(9);
    frame.push(status);
    frame.extend_from_slice(&sequence.to_le_bytes());
    Bytes::from(frame)
}

fn sequence_from_kxed(message: WsMessage) -> Result<u64, String> {
    let WsMessage::Text(body) = message else {
        return Err("S6 kxed delivery was not text".into());
    };
    let value: kxed::serde_json::Value =
        kxed::serde_json::from_str(&body).map_err(|error| error.to_string())?;
    value
        .get("body")
        .and_then(|body| body.get("sequence"))
        .and_then(kxed::serde_json::Value::as_u64)
        .ok_or_else(|| "S6 kxed delivery omitted sequence".to_string())
}

fn sequence_from_control(message: WsMessage) -> Result<u64, String> {
    let WsMessage::Binary(bytes) = message else {
        return Err("S6 control delivery was not binary".into());
    };
    let head: [u8; 8] = bytes
        .get(..8)
        .and_then(|slice| slice.try_into().ok())
        .ok_or("S6 control delivery is too short")?;
    Ok(u64::from_le_bytes(head))
}

#[derive(Clone, Default)]
struct ControlState {
    groups: Arc<Mutex<HashMap<u32, broadcast::Sender<Bytes>>>>,
}

impl ControlState {
    fn channel(&self, group: u32) -> broadcast::Sender<Bytes> {
        let mut groups = self
            .groups
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        groups
            .entry(group)
            .or_insert_with(|| broadcast::channel(BROADCAST_CAPACITY).0)
            .clone()
    }
}

async fn serve_control(listener: TcpListener, state: ControlState) {
    let ws_cfg = WebSocketConfig::default().read_buffer_size(kxed_bench::WEBSOCKET_READ_BUFFER);
    while let Ok((stream, _)) = listener.accept().await {
        let state = state.clone();
        tokio::spawn(async move {
            let mut path = String::new();
            let cb = |req: &Request, res: Response| {
                path = req.uri().path().to_owned();
                Ok(res)
            };
            let Ok(socket) =
                tokio_tungstenite::accept_hdr_async_with_config(stream, cb, Some(ws_cfg)).await
            else {
                return;
            };
            match path.as_str() {
                "/ws/pub" => publish_control(state, socket).await,
                "/ws/sub" => subscribe_control(state, socket).await,
                _ => {}
            }
        });
    }
}

async fn publish_control(
    state: ControlState,
    mut socket: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
) {
    while let Some(Ok(Message::Binary(bytes))) = socket.next().await {
        if bytes.len() < 12 {
            continue;
        }
        let group = u32::from_le_bytes(bytes[..4].try_into().expect("4 bytes"));
        let sequence = u64::from_le_bytes(bytes[4..12].try_into().expect("8 bytes"));
        // tokio::sync::broadcast 没有容量拒绝语义，无背压来源，因此对照面永远确认接受。
        let _ = state.channel(group).send(bytes.slice(4..));
        if socket
            .send(Message::Binary(ack(0, sequence)))
            .await
            .is_err()
        {
            break;
        }
    }
}

async fn subscribe_control(
    state: ControlState,
    mut socket: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
) {
    let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
        return;
    };
    let Some(Ok(head)): Option<Result<[u8; 4], _>> = bytes.get(..4).map(TryInto::try_into) else {
        return;
    };
    let mut receiver = state.channel(u32::from_le_bytes(head)).subscribe();
    if socket
        .send(Message::Binary(Bytes::from_static(JOINED)))
        .await
        .is_err()
    {
        return;
    }
    loop {
        tokio::select! {
            incoming = socket.next() => if incoming.is_none() { return; },
            delivered = receiver.recv() => match delivered {
                Ok(bytes) => if socket.send(Message::Binary(bytes)).await.is_err() { return; },
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            },
        }
    }
}

struct Fanout {
    publisher: WsSocket,
    subscribers: Vec<WsSocket>,
    group: u32,
    sequence: u64,
    parse: Parse,
    deliveries: Arc<AtomicU64>,
    rejected: Arc<AtomicU64>,
}

impl Fanout {
    async fn open(
        addr: SocketAddr,
        group: u32,
        parse: Parse,
        deliveries: Arc<AtomicU64>,
        rejected: Arc<AtomicU64>,
    ) -> Result<Self, String> {
        let mut subscribers = Vec::with_capacity(SUBSCRIBERS);
        for _ in 0..SUBSCRIBERS {
            let mut socket = WsSocket::connect(addr, "/ws/sub").await?;
            socket.send_binary(&group.to_le_bytes()).await?;
            match socket.recv().await? {
                WsMessage::Binary(bytes) if bytes == JOINED => {}
                _ => return Err("S6 subscribe did not acknowledge the join".into()),
            }
            subscribers.push(socket);
        }
        let publisher = WsSocket::connect(addr, "/ws/pub").await?;
        Ok(Self {
            publisher,
            subscribers,
            group,
            sequence: 0,
            parse,
            deliveries,
            rejected,
        })
    }
}

impl Client for Fanout {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let sequence = self.sequence;
            let mut frame = Vec::with_capacity(12 + PAYLOAD_BYTES);
            frame.extend_from_slice(&self.group.to_le_bytes());
            frame.extend_from_slice(&sequence.to_le_bytes());
            frame.extend_from_slice(&[0x5a_u8; PAYLOAD_BYTES]);
            let publish = async {
                self.publisher.send_binary(&frame).await?;
                self.publisher.recv().await
            };
            let reply = tokio::time::timeout(IO_LIMIT, publish)
                .await
                .map_err(|_| format!("publish {sequence} ack timed out"))??;
            let WsMessage::Binary(reply) = reply else {
                return Err(format!("publish {sequence} ack was not binary"));
            };
            match reply.split_first() {
                Some((0, rest)) if rest == sequence.to_le_bytes().as_slice() => {}
                Some((1, _)) => {
                    self.rejected.fetch_add(1, Ordering::Relaxed);
                    return Ok(Outcome::Rejected);
                }
                _ => return Err(format!("publish {sequence} ack malformed")),
            }
            for subscriber in &mut self.subscribers {
                let delivered = tokio::time::timeout(IO_LIMIT, subscriber.recv())
                    .await
                    .map_err(|_| format!("delivery {sequence} timed out"))??;
                let received = (self.parse)(delivered)?;
                if received != sequence {
                    return Err(format!("delivery {sequence} mismatched, got {received}"));
                }
                self.deliveries.fetch_add(1, Ordering::Relaxed);
            }
            Ok(Outcome::Accepted)
        })
    }
}
