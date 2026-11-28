use super::{
    local_hello, retire_session, session_departure_hook, start_session, FabricHandle, Inner,
};
use crate::fabric::auth::HandshakeRole;
use crate::fabric::session::{exchange_hello, PeerSession};
use crate::fabric::types::{AskHandlerError, Envelope, MailboxHandler, NodeId};
use bytes::Bytes;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

/// 双进程 TCP 对，跳过 gossip。用于 B3/B4/B4b。
pub async fn tcp_pair(
    handler_a: Arc<dyn MailboxHandler>,
    handler_b: Arc<dyn MailboxHandler>,
) -> std::io::Result<(FabricHandle, FabricHandle)> {
    // session 必须用 boot 之后的 inner.handler：boot 会在应用 handler 外面包一层 Fabric 控制面拦截器，直接用裸 handler 会让这条链路缺掉那一层。
    let a = FabricHandle::local_only(handler_a).await;
    let b = FabricHandle::local_only(handler_b).await;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let accept_inner = b.inner.clone();
    let accept = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let (stream, remote, shapes) = exchange_hello(
            stream,
            local_hello(&accept_inner),
            &accept_inner.wire_shapes,
            &accept_inner.fabric_keys,
            HandshakeRole::Responder,
        )
        .await?;
        let session = start_session(&accept_inner, remote, &shapes, stream);
        install_direct_session(&accept_inner, session);
        Ok::<_, std::io::Error>(())
    });
    let stream = TcpStream::connect(address).await?;
    let (stream, remote, shapes) = exchange_hello(
        stream,
        local_hello(&a.inner),
        &a.inner.wire_shapes,
        &a.inner.fabric_keys,
        HandshakeRole::Initiator,
    )
    .await?;
    let session = start_session(&a.inner, remote, &shapes, stream);
    install_direct_session(&a.inner, session);
    accept.await.expect("direct pair accept task")?;
    wait_credit(&a, b.local_id()).await;
    wait_credit(&b, a.local_id()).await;
    Ok((a, b))
}

pub(super) fn install_direct_session(inner: &Arc<Inner>, session: Arc<PeerSession>) {
    let route_token = inner.next_session_route.fetch_add(1, Ordering::Relaxed);
    session.set_route_token(route_token);
    session.set_departure_hook(session_departure_hook(inner));
    inner.placement_probes.session_installed(session.peer);
    let previous = inner.sessions.lock().insert(session.peer, session);
    if let Some(previous) = previous {
        retire_session(inner, previous);
    }
    inner.metrics.sessions.store(1, Ordering::Relaxed);
}

pub(super) async fn wait_credit(handle: &FabricHandle, peer: NodeId) {
    for _ in 0..200 {
        if handle.outbound_credit(peer) > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub struct EchoHandler;

impl MailboxHandler for EchoHandler {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(envelope.payload) })
    }
}

pub struct CountingHandler {
    pub tells: AtomicU64,
}

impl CountingHandler {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            tells: AtomicU64::new(0),
        })
    }
}

impl MailboxHandler for CountingHandler {
    fn on_tell(&self, _envelope: Envelope) {
        self.tells.fetch_add(1, Ordering::Relaxed);
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(envelope.payload) })
    }
}
