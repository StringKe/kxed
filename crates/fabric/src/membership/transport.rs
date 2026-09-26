//! chitchat 在第一包就把 cluster_id 不同的 Syn 按 BadCluster 丢弃，PSK 不一致或
//! 一侧缺 PSK 的报文因此到不了 liveness predicate；只有在 transport 上才能看见
//! 「集群名相同、PSK 派生后缀不同」的 Syn，并计入 gossip 认证拒绝。

use async_trait::async_trait;
use chitchat::transport::{RecvOutcome, SendOutcome, Socket, Transport, UdpTransport};
use chitchat::{ChitchatEnvelope, ChitchatMessage};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

pub(super) const PSK_SUFFIX_HEX: usize = 16;

pub(super) struct PskMismatchTransport {
    pub(super) configured: String,
    pub(super) derived: String,
    pub(super) rejects: Arc<AtomicU64>,
}

#[async_trait]
impl Transport for PskMismatchTransport {
    async fn open(&self, listen_addr: SocketAddr) -> anyhow::Result<Box<dyn Socket>> {
        Ok(Box::new(PskMismatchSocket {
            inner: UdpTransport.open(listen_addr).await?,
            configured: self.configured.clone(),
            derived: self.derived.clone(),
            rejects: self.rejects.clone(),
        }))
    }
}

struct PskMismatchSocket {
    inner: Box<dyn Socket>,
    configured: String,
    derived: String,
    rejects: Arc<AtomicU64>,
}

#[async_trait]
impl Socket for PskMismatchSocket {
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
            if psk_mismatch(&self.configured, &self.derived, cluster_id) {
                self.rejects.fetch_add(1, Ordering::Relaxed);
            }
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

#[cfg(test)]
mod tests {
    use super::psk_mismatch;

    #[test]
    fn only_the_same_cluster_name_with_a_different_psk_suffix_counts() {
        let ours = "kxed:0123456789abcdef";
        assert!(!psk_mismatch("kxed", ours, ours));
        assert!(psk_mismatch("kxed", ours, "kxed"));
        assert!(psk_mismatch("kxed", ours, "kxed:fedcba9876543210"));
        assert!(psk_mismatch("kxed", "kxed", "kxed:fedcba9876543210"));
        assert!(!psk_mismatch("kxed", "kxed", "kxed"));
        assert!(!psk_mismatch("kxed", ours, "other"));
        assert!(!psk_mismatch("kxed", ours, "other:fedcba9876543210"));
        assert!(!psk_mismatch("kxed", ours, "kxed-staging"));
        assert!(!psk_mismatch("kxed", ours, "kxed:not-a-psk-suffix"));
    }
}
