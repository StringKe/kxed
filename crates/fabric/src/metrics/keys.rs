//! PSK 轮换的观测面：按认证用的钥分序列。`key="accept"` 在全集群停止增长，才能进入去掉 accept 钥的最后一轮。

use crate::auth::KeySlot;
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct KeyMetrics {
    psk_accepted: [AtomicU64; 2],
    gossip_accepted: [AtomicU64; 2],
    accept_configured: AtomicU64,
}

impl KeyMetrics {
    pub(crate) fn record_psk_accepted(&self, slot: KeySlot) {
        self.psk_accepted[slot as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// gossip 计数在 socket 内累加，mesh tick 把累计值整体同步过来。
    pub(crate) fn store_gossip_accepted(&self, accepted: [u64; 2]) {
        for (counter, value) in self.gossip_accepted.iter().zip(accepted) {
            counter.store(value, Ordering::Relaxed);
        }
    }

    pub(crate) fn set_accept_configured(&self, configured: bool) {
        self.accept_configured
            .store(u64::from(configured), Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn psk_accepted(&self, slot: KeySlot) -> u64 {
        self.psk_accepted[slot as usize].load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn gossip_accepted(&self, slot: KeySlot) -> u64 {
        self.gossip_accepted[slot as usize].load(Ordering::Acquire)
    }

    pub(super) fn render(&self, out: &mut String) {
        by_key(
            out,
            "kxed_fabric_psk_accepted_total",
            "Inbound Fabric TCP handshakes authenticated, by the key that verified them.",
            &self.psk_accepted,
        );
        by_key(
            out,
            "kxed_fabric_gossip_accepted_total",
            "Gossip datagrams for this cluster authenticated, by the key that verified them.",
            &self.gossip_accepted,
        );
        let _ = writeln!(
            out,
            "# HELP kxed_fabric_psk_accept_configured 1 when fabric.psk_accept is configured on this node."
        );
        let _ = writeln!(out, "# TYPE kxed_fabric_psk_accept_configured gauge");
        let _ = writeln!(
            out,
            "kxed_fabric_psk_accept_configured {}",
            self.accept_configured.load(Ordering::Relaxed)
        );
    }
}

fn by_key(out: &mut String, name: &str, help: &str, values: &[AtomicU64; 2]) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} counter");
    for slot in KeySlot::ALL {
        let _ = writeln!(
            out,
            "{name}{{key=\"{}\"}} {}",
            slot.label(),
            values[slot as usize].load(Ordering::Relaxed)
        );
    }
}
