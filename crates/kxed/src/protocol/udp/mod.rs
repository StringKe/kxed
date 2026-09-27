mod runtime;

pub(crate) use runtime::{spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer};

pub struct Datagram {
    pub src: SocketAddr,
    pub bytes: Bytes,
}

/// kxed 在常规 IPv4 和 IPv6 部署中接受的最大 UDP payload。
pub const MAX_UDP_PAYLOAD: usize = 65_507;

#[derive(Clone)]
pub struct UdpCtx {
    pub(crate) runtime: Weak<Runtime>,
    pub(crate) src: SocketAddr,
}

impl UdpCtx {
    fn runtime(&self) -> std::result::Result<Arc<Runtime>, Reject> {
        self.runtime.upgrade().ok_or(Reject::Closed)
    }

    pub fn reply<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        let body = event_postcard_bytes(&event, MAX_UDP_PAYLOAD)?;
        self.runtime()?.push_udp(self.src, body)
    }

    pub fn reply_bytes(&self, src: SocketAddr, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.runtime()?.push_udp(src, bytes)
    }

    pub fn bind_addr(&self, src: SocketAddr, uid: Uid) -> std::result::Result<(), Reject> {
        self.runtime()?.bind_udp(src, uid)
    }

    pub fn bind(&self, uid: Uid) -> std::result::Result<(), Reject> {
        self.bind_addr(self.src, uid)
    }

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.runtime.upgrade()?.plugin_state.get::<T>()
    }

    pub fn push<E: Event>(&self, uid: Uid, event: E) -> std::result::Result<(), Reject> {
        crate::push_with_runtime(&self.runtime()?, &uid, &event)
    }

    pub fn broadcast<E: Event>(&self, topic: &str, event: E) -> std::result::Result<(), Reject> {
        crate::broadcast_with_runtime(&self.runtime()?, topic, &event)
    }
}
use crate::{event_postcard_bytes, Event, Reject, Runtime, Uid};
use bytes::Bytes;
use std::net::SocketAddr;
use std::sync::{Arc, Weak};
