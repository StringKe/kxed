//! 连接换绑至新 uid 时向对端广播原 uid 的摘除帧：原 uid 停止接收推送，新 uid 正常接收。
//! 进程内只能起一个 `App`，对端用真实 Fabric 节点记录收到的 Presence 帧。

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use kxed::net::{Uid, Ws, WsFrame};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, FabricHandle, FabricSettings, MailboxHandler, ProcessCapabilities,
    KIND_PRESENCE_EVICT, KIND_PRESENCE_PUT,
};
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

const OLD: &str = "rebind-old-user";
const NEW: &str = "rebind-new-user";

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type Reply = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

#[event]
pub struct RebindNotice {
    pub value: u32,
}

struct PresenceRecorder(mpsc::UnboundedSender<(u16, Bytes)>);

impl MailboxHandler for PresenceRecorder {
    fn on_tell(&self, envelope: Envelope) {
        if matches!(envelope.kind, KIND_PRESENCE_PUT | KIND_PRESENCE_EVICT) {
            let _ = self.0.send((envelope.kind, envelope.payload));
        }
    }

    fn on_ask(&self, _envelope: Envelope) -> Reply {
        Box::pin(async { Err(AskHandlerError::Handler(Bytes::from_static(b"no route"))) })
    }
}

/// 每条文本帧都是要绑定的 uid，绑完回一帧 `bound`。
async fn rebinding(mut socket: Ws) -> Result<(), AppErr> {
    while let Some(frame) = socket.recv().await? {
        if let WsFrame::Text(uid) = frame {
            socket.bind(uid.as_str())?;
            socket.send_text_wait("bound").await?;
        }
    }
    Ok(())
}

fn app_config(seed: String) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("fabric.cluster.id", crate::support::cluster_id())
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.seeds", [seed]))
        .and_then(|loader| loader.with_override("fabric.placement.quorum", 2))
        .and_then(|loader| loader.with_override("fabric.allow_process_local", ["task_storage"]))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .expect("app config")
}

async fn next_text(socket: &mut Socket) -> String {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("the socket stays open")
            .expect("WebSocket read");
        if let Message::Text(text) = message {
            return text.as_str().to_owned();
        }
    }
}

async fn bind(socket: &mut Socket, uid: &str) {
    socket.send(Message::text(uid)).await.expect("send uid");
    assert_eq!(next_text(socket).await, "bound");
}

fn mentions(payload: &Bytes, uid: &str) -> bool {
    payload
        .windows(uid.len())
        .any(|window| window == uid.as_bytes())
}

async fn until_published(
    published: &mut mpsc::UnboundedReceiver<(u16, Bytes)>,
    kind: u16,
    uid: &str,
) {
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let (seen, payload) = published.recv().await.expect("peer keeps recording");
            if seen == kind && mentions(&payload, uid) {
                break;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the peer never saw presence kind {kind} for {uid}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rebinding_a_connection_publishes_the_old_uid_eviction_and_stops_its_pushes() {
    let (recorded, mut published) = mpsc::unbounded_channel();
    let mut settings = FabricSettings::with_ephemeral_ports().expect("peer settings");
    settings.cluster_id = crate::support::cluster_id();
    settings.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let peer = FabricHandle::boot(settings, Arc::new(PresenceRecorder(recorded)))
        .await
        .expect("peer boot");
    let seed = peer.gossip_advertise().expect("gossip bound").to_string();
    let running = App::new()
        .config(app_config(seed))
        .ws("/rebind", rebinding)
        .start()
        .await
        .expect("start app");
    let app = running.app().clone();
    tokio::time::timeout(EVENT_LIMIT, async {
        while peer.live_nodes().len() != 2 || peer.session_count() != 1 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the app and the peer see each other");
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}/rebind", running.http_addr()))
            .await
            .expect("WebSocket connect");

    bind(&mut socket, OLD).await;
    until_published(&mut published, KIND_PRESENCE_PUT, OLD).await;
    assert!(app.is_online(OLD));

    bind(&mut socket, NEW).await;
    until_published(&mut published, KIND_PRESENCE_EVICT, OLD).await;
    assert!(!app.is_online(OLD) && !app.is_online_local(OLD));
    assert!(app.is_online(NEW) && app.is_online_local(NEW));

    // 发往原 uid 的推送被忽略，连接收到的下一帧必然是发往新 uid 的消息。
    let _ = app.push(Uid::from(OLD), RebindNotice { value: 1 }).await;
    app.push(Uid::from(NEW), RebindNotice { value: 2 })
        .await
        .expect("push to the new uid");
    let delivered: Value = serde_json::from_str(&next_text(&mut socket).await).expect("JSON");
    assert_eq!(delivered["body"], json!({"value": 2}));

    running.shutdown().await.expect("shutdown app");
    peer.shutdown().await;
}
