//! gossip 的 UDP transport：每个 datagram 都经组密钥 AEAD 封装并过重放窗口（见 seal、replay）。
//! 集群名相同、密钥不同的 datagram 计入 gossip 认证拒绝，版本不同的计入 Hello 版本不一致。

use async_trait::async_trait;
use chitchat::transport::{Socket, Transport};
use std::net::SocketAddr;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

mod replay;
#[cfg(test)]
mod replay_tests;
mod seal;
mod sealed;
#[cfg(test)]
mod sealed_tests;
#[cfg(test)]
mod tests;

#[cfg(feature = "fuzz")]
pub(crate) use replay::{ReplayWindow, WINDOW};
#[cfg(test)]
pub(crate) use seal::write_header;
pub(crate) use seal::GossipKeys;
#[cfg(any(test, feature = "fuzz"))]
pub(crate) use seal::HEADER_LEN;
#[cfg(feature = "fuzz")]
pub(crate) use seal::{open, Dropped, GossipSealer, OVERHEAD};

/// gossip 认证结果的累计数：socket 内累加，membership 快照读出后写进 metrics。
#[derive(Default)]
pub(crate) struct GossipAuthCounters {
    pub(crate) rejects: AtomicU64,
    pub(crate) version_mismatches: AtomicU64,
    pub(crate) accepts: [AtomicU64; 2],
    /// 没有本集群封装头而被丢弃的 datagram 数，只供测试确认外来报文已到达并被丢弃。
    #[cfg(test)]
    pub(crate) foreign: AtomicU64,
}

pub(super) struct GossipTransport {
    pub(super) keys: GossipKeys,
    pub(super) counters: Arc<GossipAuthCounters>,
    /// 重放窗口表项的空闲保留期，与 chitchat 删除死成员的时限对齐。
    pub(super) retention: Duration,
}

#[async_trait]
impl Transport for GossipTransport {
    async fn open(&self, listen_addr: SocketAddr) -> anyhow::Result<Box<dyn Socket>> {
        let socket = sealed::SealedSocket::open(
            listen_addr,
            seal::GossipSealer::new(self.keys.clone()),
            replay::ReplayWindow::new(self.retention),
            self.counters.clone(),
        )
        .await?;
        Ok(Box::new(socket))
    }
}
