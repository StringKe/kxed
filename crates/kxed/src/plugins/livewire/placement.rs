//! Pinned 归址：token 铸造与 owner 判定全部发生在 facade，engine 只拿 mint 出的字符串。

use crate::runtime::metrics::livewire::LivewireMetrics;
use kxed_fabric::placement::pinned_tag;
use kxed_fabric::{FabricHandle, NodeId};
use kxed_livewire::{AddressError, LocalAddressing, PageAddressing};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const PINNED_TOKEN_LEN: usize = 48;

/// 归址判定是三态加一个未定态：Unsettled 绝不产出 Remount，只产出可重试的 503。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locality {
    Local,
    Foreign(NodeId),
    Gone,
    Unsettled,
}

impl Locality {
    pub(crate) fn metric_label(self) -> &'static str {
        match self {
            Locality::Local => "local",
            Locality::Foreign(_) => "foreign",
            Locality::Gone => "gone",
            Locality::Unsettled => "unsettled",
        }
    }
}

/// token 形状判定：48 hex 且前 16 字符是本设计铸造的 tag 才参与归址，
/// 旧格式与畸形 token 一律判 Local，由本地 engine 走既有的 PageNotFound 语义。
pub(crate) fn pinned_tag_of(token: &str) -> Option<[u8; 8]> {
    if token.len() != PINNED_TOKEN_LEN {
        return None;
    }
    let mut tag = [0u8; 8];
    for (index, pair) in token.as_bytes().chunks(2).enumerate() {
        if index >= 8 {
            break;
        }
        let high = hex_value(pair[0])?;
        let low = hex_value(pair[1])?;
        tag[index] = high * 16 + low;
    }
    if !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(tag)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// 集群归址铸造：tag 指向本机 incarnation，随机半段复用 engine 的熵源，
/// 保证 token 的随机性与今天逐字节同源。
pub(crate) struct FabricAddressing {
    fabric: FabricHandle,
    random: LocalAddressing,
}

impl FabricAddressing {
    pub(crate) fn new(fabric: FabricHandle) -> Self {
        Self {
            fabric,
            random: LocalAddressing,
        }
    }

    pub(crate) fn local_tag(&self) -> [u8; 8] {
        pinned_tag(self.fabric.local_id(), self.fabric.local_generation())
    }
}

impl PageAddressing for FabricAddressing {
    fn mint(&self) -> Result<String, AddressError> {
        let tag = hex_encode(&self.local_tag());
        let random = self.random.mint()?;
        Ok(format!("{tag}{random}"))
    }
}

struct PlacementSnapshot {
    epoch: u64,
    digest: u64,
    verified_since: Instant,
    tags: HashMap<[u8; 8], NodeId>,
}

/// owner 判定。tag 表只在 membership epoch 变化时重建；verified_since 是当前
/// membership digest 首次被观察到的时刻，`gone_grace` 内缺席一律判 Unsettled，
/// 封死「新 pod 就绪时把存活 peer 的页面判死」的窗口。
pub(crate) struct FabricPlacement {
    fabric: FabricHandle,
    gone_grace: Duration,
    watch: tokio::sync::watch::Receiver<u64>,
    snapshot: Mutex<PlacementSnapshot>,
    metrics: Arc<LivewireMetrics>,
}

impl FabricPlacement {
    pub(crate) fn new(
        fabric: FabricHandle,
        gone_grace: Duration,
        metrics: Arc<LivewireMetrics>,
    ) -> Self {
        let watch = fabric.subscribe_membership();
        let epoch = *watch.borrow();
        let digest = fabric.local_projection_digest();
        let tags = fabric
            .live_node_generations()
            .into_iter()
            .map(|(node, generation)| (pinned_tag(node, generation), node))
            .collect();
        let snapshot = Mutex::new(PlacementSnapshot {
            epoch,
            digest,
            verified_since: Instant::now(),
            tags,
        });
        Self {
            fabric,
            gone_grace,
            watch,
            snapshot,
            metrics,
        }
    }

    pub(crate) fn locate(&self, token: &str) -> Locality {
        let locality = self.resolve(token);
        self.metrics.record_locate(locality.metric_label());
        locality
    }

    fn resolve(&self, token: &str) -> Locality {
        let Some(tag) = pinned_tag_of(token) else {
            return Locality::Local;
        };
        let mut snapshot = self.snapshot.lock().expect("Livewire placement snapshot");
        let _ = self.watch.has_changed();
        let epoch = *self.watch.borrow();
        if snapshot.epoch != epoch {
            let digest = self.fabric.local_projection_digest();
            if snapshot.digest != digest {
                snapshot.verified_since = Instant::now();
                snapshot.digest = digest;
            }
            snapshot.tags = self
                .fabric
                .live_node_generations()
                .into_iter()
                .map(|(node, generation)| (pinned_tag(node, generation), node))
                .collect();
            snapshot.epoch = epoch;
        }
        if snapshot
            .tags
            .get(&tag)
            .is_some_and(|owner| *owner == self.fabric.local_id())
        {
            return Locality::Local;
        }
        if let Some(owner) = snapshot.tags.get(&tag) {
            return Locality::Foreign(*owner);
        }
        let degraded = !self.fabric.placement_agreement().holds();
        let settled = snapshot.verified_since.elapsed() >= self.gone_grace;
        if degraded || !settled {
            return Locality::Unsettled;
        }
        Locality::Gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_token_requires_the_full_shape() {
        let tag = [0xab, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07];
        let token = format!("{}{}", hex_encode(&tag), "0123456789abcdef0123456789abcdef");
        assert_eq!(pinned_tag_of(&token), Some(tag));
        assert_eq!(pinned_tag_of(&token[..47]), None);
        assert_eq!(pinned_tag_of(&format!("{token}0")), None);
        assert_eq!(
            pinned_tag_of("zzzzzzzzzzzzzzzz0123456789abcdef0123456789abcdef"),
            None
        );
        assert_eq!(pinned_tag_of("0123456789abcdef0123456789abcdef"), None);
    }

    #[test]
    fn short_and_legacy_tokens_are_always_local_shape() {
        assert_eq!(pinned_tag_of(""), None);
        assert_eq!(pinned_tag_of("zzzz"), None);
    }
}
