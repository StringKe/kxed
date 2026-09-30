//! gossip 的 UDP transport。配置 PSK 时每个 datagram 末尾带报文 MAC（见 sealed）；
//! 两种 socket 都把集群名相同、PSK 派生后缀不同的 Syn 计入 gossip 认证拒绝。

use crate::auth::AuthKey;
use async_trait::async_trait;
use chitchat::transport::{RecvOutcome, SendOutcome, Socket, Transport, UdpTransport};
use chitchat::{ChitchatEnvelope, ChitchatMessage};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

mod sealed;
#[cfg(test)]
mod tests;

pub(super) const PSK_SUFFIX_HEX: usize = 16;

pub(super) struct GossipTransport {
    pub(super) key: Option<AuthKey>,
    pub(super) configured: String,
    pub(super) derived: String,
    pub(super) rejects: Arc<AtomicU64>,
}

#[async_trait]
impl Transport for GossipTransport {
    async fn open(&self, listen_addr: SocketAddr) -> anyhow::Result<Box<dyn Socket>> {
        let mismatch = MismatchCounter {
            configured: self.configured.clone(),
            derived: self.derived.clone(),
            rejects: self.rejects.clone(),
        };
        Ok(match &self.key {
            Some(key) => {
                Box::new(sealed::SealedSocket::open(listen_addr, key.clone(), mismatch).await?)
            }
            None => Box::new(PlainSocket {
                inner: UdpTransport.open(listen_addr).await?,
                mismatch,
            }),
        })
    }
}

struct MismatchCounter {
    configured: String,
    derived: String,
    rejects: Arc<AtomicU64>,
}

impl MismatchCounter {
    fn count_cluster(&self, cluster_id: &str) {
        if psk_mismatch(&self.configured, &self.derived, cluster_id) {
            self.rejects.fetch_add(1, Ordering::Relaxed);
        }
    }
}

struct PlainSocket {
    inner: Box<dyn Socket>,
    mismatch: MismatchCounter,
}

#[async_trait]
impl Socket for PlainSocket {
    fn local_addr(&self) -> anyhow::Result<SocketAddr> {
        self.inner.local_addr()
    }

    async fn send(
        &mut self,
        to: SocketAddr,
        envelope: ChitchatEnvelope,
    ) -> anyhow::Result<SendOutcome> {
        self.inner.send(to, envelope).await
    }

    async fn recv(&mut self) -> anyhow::Result<RecvOutcome> {
        let outcome = self.inner.recv().await?;
        if let ChitchatMessage::Syn { cluster_id, .. } = &outcome.envelope.message {
            self.mismatch.count_cluster(cluster_id);
        }
        Ok(outcome)
    }
}

/// 别的集群发来的 Syn 不算：只有集群名相同、差别只在 PSK 后缀（含一侧没有后缀）才是密钥不一致。
fn psk_mismatch(configured: &str, derived: &str, theirs: &str) -> bool {
    if theirs == derived {
        return false;
    }
    theirs == configured
        || theirs
            .strip_prefix(configured)
            .and_then(|rest| rest.strip_prefix(':'))
            .is_some_and(|suffix| {
                suffix.len() == PSK_SUFFIX_HEX
                    && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
}
