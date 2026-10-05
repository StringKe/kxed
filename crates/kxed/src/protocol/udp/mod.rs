mod runtime;

pub(crate) use runtime::{spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer};

pub struct Datagram {
    pub src: SocketAddr,
    pub bytes: Bytes,
}

/// kxed 在常规 IPv4 和 IPv6 部署中接受的最大 UDP payload。
pub const MAX_UDP_PAYLOAD: usize = 65_507;

/// 未绑定来源的回复上限是入站字节数的这个倍数（与 RFC 9000 第 8.1 节相同）：
/// UDP 来源地址可以伪造，不设上限时服务端会被当成反射放大器。
const UNBOUND_REPLY_FACTOR: usize = 3;

/// 回复只发往本数据报的来源；来源经 `bind` 视为已认证之前，回复总量受反放大预算约束。
#[derive(Clone)]
pub struct UdpCtx {
    pub(crate) runtime: Weak<Runtime>,
    pub(crate) src: SocketAddr,
    reply_budget: Arc<AtomicUsize>,
    app: AppCtx,
}

impl UdpCtx {
    pub(crate) fn new(runtime: &Arc<Runtime>, src: SocketAddr, inbound_bytes: usize) -> Self {
        Self {
            runtime: Arc::downgrade(runtime),
            app: AppCtx::new(runtime.plugin_state.clone()),
            src,
            reply_budget: Arc::new(AtomicUsize::new(
                inbound_bytes.saturating_mul(UNBOUND_REPLY_FACTOR),
            )),
        }
    }

    fn runtime(&self) -> std::result::Result<Arc<Runtime>, Reject> {
        self.runtime.upgrade().ok_or(Reject::Closed)
    }

    fn send(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        let runtime = self.runtime()?;
        if !runtime.udp_bound(self.src) {
            let spent =
                self.reply_budget
                    .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                        left.checked_sub(bytes.len())
                    });
            if spent.is_err() {
                runtime
                    .udp_reply_amplification
                    .fetch_add(1, Ordering::Relaxed);
                return Err(Reject::TooLarge);
            }
        }
        runtime.push_udp(self.src, bytes)
    }

    pub fn reply<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        self.send(event_postcard_bytes(&event, MAX_UDP_PAYLOAD)?)
    }

    pub fn reply_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.send(bytes)
    }

    pub fn bind(&self, uid: Uid) -> std::result::Result<(), Reject> {
        self.runtime()?.bind_udp(self.src, uid)
    }

    /// 所在进程的应用上下文；数据报没有 request scope，也不带身份。
    pub fn app(&self) -> &AppCtx {
        &self.app
    }

    pub async fn push<E: Event>(&self, uid: Uid, event: E) -> Result<(), kxed_core::PushError> {
        crate::push_with_runtime(self.runtime(), uid, &event).await
    }

    pub fn broadcast<E: Event>(&self, topic: &str, event: E) -> std::result::Result<(), Reject> {
        crate::broadcast_with_runtime(&self.runtime()?, topic, &event)
    }
}

impl AsRef<AppCtx> for UdpCtx {
    fn as_ref(&self) -> &AppCtx {
        &self.app
    }
}
use crate::{event_postcard_bytes, AppCtx, Event, Reject, Runtime, Uid};
use bytes::Bytes;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
