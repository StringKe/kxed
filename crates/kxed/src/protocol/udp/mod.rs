mod runtime;

pub(crate) use runtime::{spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer};

/// kxed 在常规 IPv4 和 IPv6 部署中接受的最大 UDP payload。
pub const MAX_UDP_PAYLOAD: usize = 65_507;

/// 未绑定来源的回复上限是入站字节数的这个倍数（与 RFC 9000 第 8.1 节相同）：
/// UDP 来源地址可以伪造，不设上限时服务端会被当成反射放大器。
const UNBOUND_REPLY_FACTOR: usize = 3;

/// 一个具名业务 UDP 监听：handler 每个数据报调用一次，交给 `App::udp(name, service)`。
/// 同时在途超过 256 个时新数据报被丢弃，见 `kxed_udp_drop_total{reason="handler_capacity"}`。
pub struct UdpService {
    pub(crate) handler: UdpFn,
    pub(crate) bind: Option<SocketAddr>,
}

impl UdpService {
    pub fn new<H, Fut>(handler: H) -> Self
    where
        H: Fn(Udp) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        Self {
            handler: Arc::new(move |datagram| Box::pin(handler(datagram))),
            bind: None,
        }
    }

    /// 显式监听地址，优先于 `server.udp.listeners.<name>.bind` 与 `server.udp.bind`。
    #[must_use]
    pub fn with_bind_addr(mut self, addr: SocketAddr) -> Self {
        self.bind = Some(addr);
        self
    }
}

/// 一个入站数据报与它的回复面。回复只发往本数据报的来源，经同一个监听发出；
/// 来源经 `bind` 视为已认证之前，回复总量受反放大预算约束。
pub struct Udp {
    runtime: Weak<Runtime>,
    listener: u16,
    src: SocketAddr,
    bytes: Bytes,
    reply_budget: AtomicUsize,
    app: AppCtx,
}

impl Udp {
    pub(crate) fn new(
        runtime: &Arc<Runtime>,
        listener: u16,
        src: SocketAddr,
        bytes: Bytes,
    ) -> Self {
        Self {
            runtime: Arc::downgrade(runtime),
            app: AppCtx::new(runtime.plugin_state.clone()),
            listener,
            src,
            reply_budget: AtomicUsize::new(bytes.len().saturating_mul(UNBOUND_REPLY_FACTOR)),
            bytes,
        }
    }

    pub fn peer_addr(&self) -> SocketAddr {
        self.src
    }

    pub fn bytes(&self) -> &Bytes {
        &self.bytes
    }

    pub fn into_bytes(self) -> Bytes {
        self.bytes
    }

    fn runtime(&self) -> std::result::Result<Arc<Runtime>, Reject> {
        self.runtime.upgrade().ok_or(Reject::Closed)
    }

    fn send(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        let runtime = self.runtime()?;
        if !runtime.udp_bound(self.listener, self.src) {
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
        runtime.push_udp(self.listener, self.src, bytes)
    }

    pub fn reply<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        self.send(encode_event(&event, MAX_UDP_PAYLOAD)?)
    }

    pub fn reply_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.send(bytes)
    }

    /// 把来源地址绑到用户：此后 `push(uid, ..)` 经这个监听发往该地址，回复不再受反放大预算约束。
    pub fn bind(&self, uid: impl Into<Uid>) -> std::result::Result<(), Reject> {
        self.runtime()?
            .bind_udp(self.listener, self.src, uid.into())
    }
}

/// 数据报没有 request scope，也不带身份；`state`、`config` 等经 `AppCtxAccess` 取所在进程的上下文。
impl AsRef<AppCtx> for Udp {
    fn as_ref(&self) -> &AppCtx {
        &self.app
    }
}

use crate::runtime::{Runtime, UdpFn};
use crate::{AppCtx, AppErr};
use bytes::Bytes;
use kxed_event::{encode_event, Event};
use kxed_fabric::{Reject, Uid};
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
