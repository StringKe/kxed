//! 测试用 HTTP/1 + WebSocket 升级驱动：与生产 `drive.rs` 一致，直接经 `hyper` 与 `WsUpgradeDriver::from_extractor` 承载升级，不手写 HTTP 解析。

#![allow(dead_code)]

use futures_util::{SinkExt, StreamExt};
use hyper::body::Incoming;
use hyper::upgrade::OnUpgrade;
use hyper_util::rt::{TokioIo, TokioTimer};
use kxed_core::http::middleware::BoxHttpService;
use kxed_core::http::ws::{
    CloseFrame, Utf8Bytes, WebSocket, WsError, WsMessage, WsUpgradeDriver, WsUpgradeSpawner,
};
use kxed_core::http::{Body, ConnectInfo, Extensions, Request, Response, Router};
use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use tokio::net::TcpListener;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::protocol::{
    CloseFrame as TungsteniteCloseFrame, Role, WebSocketConfig,
};
use tokio_tungstenite::tungstenite::{Error as TungsteniteError, Message};

#[derive(Clone)]
struct HyperTestService {
    service: BoxHttpService,
    peer: SocketAddr,
}

impl hyper::service::Service<Request<Incoming>> for HyperTestService {
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn call(&self, req: Request<Incoming>) -> Self::Future {
        let mut req = req.map(Body::new);
        req.extensions_mut().insert(ConnectInfo(self.peer));
        req.extensions_mut()
            .insert(WsUpgradeDriver::from_extractor(extract_hyper_ws_upgrade));
        let service = self.service.clone();
        Box::pin(async move { Ok(service.call(req).await) })
    }
}

fn extract_hyper_ws_upgrade(extensions: &mut Extensions) -> Option<WsUpgradeSpawner> {
    let on_upgrade = extensions.remove::<OnUpgrade>()?;
    Some(WsUpgradeSpawner::new(move |config, callback| {
        tokio::spawn(async move {
            let Ok(upgraded) = on_upgrade.await else {
                return;
            };
            let ws_config = WebSocketConfig::default()
                .max_message_size(Some(config.max_message_size))
                .max_frame_size(Some(config.max_frame_size))
                .accept_unmasked_frames(false);
            let ws = WebSocketStream::from_raw_socket(
                TokioIo::new(upgraded),
                Role::Server,
                Some(ws_config),
            )
            .await;
            let (sink, stream) = ws.split();
            let mapped_sink = sink
                .sink_map_err(map_ws_error)
                .with(|msg: WsMessage| std::future::ready(Ok::<_, WsError>(to_tungstenite(msg))));
            let mapped_stream = stream.filter_map(|item| async move {
                match item {
                    Ok(msg) => from_tungstenite(msg).map(Ok),
                    Err(err) => Some(Err(map_ws_error(err))),
                }
            });
            callback(WebSocket::new(
                Box::pin(mapped_sink),
                Box::pin(mapped_stream),
                config.selected_protocol,
            ))
            .await;
        });
    }))
}

pub(crate) async fn serve_router(listener: TcpListener, router: Router) {
    let service = router.into_service();
    while let Ok((stream, peer)) = listener.accept().await {
        let hyper_svc = HyperTestService {
            service: service.clone(),
            peer,
        };
        tokio::spawn(async move {
            let io = TokioIo::new(stream);
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .serve_connection(io, hyper_svc)
                .with_upgrades()
                .await;
        });
    }
}

fn to_tungstenite(msg: WsMessage) -> Message {
    match msg {
        WsMessage::Text(text) => Message::Text(text.as_str().to_owned().into()),
        WsMessage::Binary(bytes) => Message::Binary(bytes),
        WsMessage::Ping(bytes) => Message::Ping(bytes),
        WsMessage::Pong(bytes) => Message::Pong(bytes),
        WsMessage::Close(frame) => Message::Close(frame.map(|f| TungsteniteCloseFrame {
            code: f.code.into(),
            reason: f.reason.as_str().to_owned().into(),
        })),
    }
}

fn from_tungstenite(msg: Message) -> Option<WsMessage> {
    match msg {
        Message::Text(text) => Some(WsMessage::Text(Utf8Bytes::from(text.as_str().to_owned()))),
        Message::Binary(bytes) => Some(WsMessage::Binary(bytes)),
        Message::Ping(bytes) => Some(WsMessage::Ping(bytes)),
        Message::Pong(bytes) => Some(WsMessage::Pong(bytes)),
        Message::Close(frame) => Some(WsMessage::Close(frame.map(|f| CloseFrame {
            code: u16::from(f.code),
            reason: Utf8Bytes::from(f.reason.as_str().to_owned()),
        }))),
        Message::Frame(_) => None,
    }
}

fn map_ws_error(err: TungsteniteError) -> WsError {
    match err {
        TungsteniteError::ConnectionClosed | TungsteniteError::AlreadyClosed => WsError::Closed,
        TungsteniteError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => {
            WsError::ResetWithoutClosingHandshake
        }
        TungsteniteError::Capacity(e) => WsError::Capacity(e.to_string()),
        TungsteniteError::Protocol(e) => WsError::Protocol(e.to_string()),
        TungsteniteError::Utf8(e) => WsError::Utf8(e),
        TungsteniteError::Io(e) => WsError::Io(e),
        other => WsError::Other(other.to_string()),
    }
}
