mod client;
mod procedures;
mod runtime;

pub use client::{UdpRpcClient, UdpRpcCodec, UdpRpcError, UdpRpcOptions};
pub(crate) use runtime::{spawn_udp_expirer, spawn_udp_receive, spawn_udp_writer};

/// kxed 在常规 IPv4 和 IPv6 部署中接受的最大 UDP payload。
pub const MAX_UDP_PAYLOAD: usize = 65_507;

/// 未绑定来源的回复上限是入站字节数的这个倍数（与 RFC 9000 第 8.1 节相同）：
/// UDP 来源地址可以伪造，不设上限时服务端会被当成反射放大器。
const UNBOUND_REPLY_FACTOR: usize = 3;

/// 一个数据报的回复额度：整笔记账，扣不下就整条拒绝，失败的扣减不改余额。
struct ReplyBudget(AtomicUsize);

impl ReplyBudget {
    fn new(bytes: usize) -> Self {
        Self(AtomicUsize::new(bytes))
    }

    fn spend(&self, bytes: usize) -> bool {
        let mut left = self.0.load(Ordering::Acquire);
        while let Some(next) = left.checked_sub(bytes) {
            match self
                .0
                .compare_exchange_weak(left, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return true,
                Err(observed) => left = observed,
            }
        }
        false
    }

    /// 提高下限，不降低已有额度：协议适配器解码成功后用它换到回一个完整错误帧的空间。
    fn ensure(&self, minimum: usize) {
        self.0.fetch_max(minimum, Ordering::AcqRel);
    }
}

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

    /// procedure 适配器：一个数据报一个调用，只承载 `idempotent` 的 procedure，订阅只允许 `lossy`。
    /// 无票据的数据报按匿名处理，只能调 `public`；客户端按 `corr` 重发时回同一份响应。
    #[must_use]
    pub fn procedures() -> Self {
        let window = procedures::new_window();
        Self::new(move |datagram| {
            let window = Arc::clone(&window);
            procedures::serve(datagram, window)
        })
    }
}

/// 一个入站数据报与它的回复面。回复只发往本数据报的来源，经同一个监听发出；
/// 来源经 `bind` 视为已认证之前，回复总量受反放大预算约束。
pub struct Udp {
    runtime: Weak<Runtime>,
    listener: u16,
    src: SocketAddr,
    bytes: Bytes,
    reply_budget: ReplyBudget,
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
            reply_budget: ReplyBudget::new(bytes.len().saturating_mul(UNBOUND_REPLY_FACTOR)),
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
        if !runtime.udp_bound(self.listener, self.src) && !self.reply_budget.spend(bytes.len()) {
            runtime
                .udp_reply_amplification
                .fetch_add(1, Ordering::Relaxed);
            return Err(Reject::TooLarge);
        }
        runtime.push_udp(self.listener, self.src, bytes)
    }

    pub fn reply<E: Event>(&self, event: E) -> std::result::Result<(), Reject> {
        self.send(encode_event(&event, MAX_UDP_PAYLOAD)?)
    }

    pub fn reply_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        self.send(bytes)
    }

    /// 把来源地址绑定到用户：绑定期间 `push(uid, ..)` 经该监听发往该地址，且回复豁免反放大预算约束。
    pub fn bind(&self, uid: impl Into<Uid>) -> std::result::Result<(), Reject> {
        self.runtime()?
            .bind_udp(self.listener, self.src, uid.into())
    }

    /// 协议适配器解码成功后调用：把回复预算的下限抬到能回一个完整错误帧与典型结果，小请求因此仍能收到 `ErrorBody`；预算只增不减，未解码的数据报仍按入站 3 倍计算。
    pub(crate) fn reserve_reply_budget(&self, minimum: usize) {
        self.reply_budget.ensure(minimum);
    }
}

/// 数据报没有 request scope，也不带身份；`state`、`config` 等经 `AppCtxAccess` 取所在进程的上下文。
impl AsRef<AppCtx> for Udp {
    fn as_ref(&self) -> &AppCtx {
        &self.app
    }
}

use crate::server::{Runtime, UdpFn};
use crate::sync::atomic::{AtomicUsize, Ordering};
use crate::{AppCtx, AppErr};
use bytes::Bytes;
use kxed_runtime::event::{encode_event, Event};
use kxed_runtime::fabric::{Reject, Uid};
use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Weak};

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::ReplyBudget;
    use crate::sync::atomic::Ordering;
    use loom::sync::Arc;

    /// 两个线程同时花掉同一份额度：只有一个成功，失败的扣减不改余额，余额不会越过零。
    #[test]
    fn concurrent_spending_never_exceeds_the_budget() {
        loom::model(|| {
            let budget = Arc::new(ReplyBudget::new(10));
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    let budget = budget.clone();
                    loom::thread::spawn(move || budget.spend(7))
                })
                .collect();
            let spent = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .filter(|spent| *spent)
                .count();
            assert_eq!(spent, 1);
            assert_eq!(budget.0.load(Ordering::Acquire), 3);
        });
    }
}
