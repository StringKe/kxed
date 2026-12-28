//! Pinned 归址：token 铸造与 owner 判定全部发生在 facade，engine 只拿 mint 出的字符串。

use super::mesh::{LivecellMesh, OwnerId, PinnedTag};
use super::metrics::LivecellMetrics;
use kxed_livecell::{AddressError, LocalAddressing, PageAddressing};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const PINNED_TOKEN_LEN: usize = 48;

/// 归址判定是三态加一个未定态。按 page 归址得到 Unsettled 时不产出 Remount：
/// HTTP 命令与上传回可重试的 503，WebSocket 与 SSE 直接结束连接。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locality {
    Local,
    Foreign(OwnerId),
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

/// token 形状判定：48 位十六进制且前 16 字符为集群铸造的 tag 才参与归址；非 48 位十六进制或畸形 token 一律判 Local，由本地 engine 按 `PageNotFound` 处理。
pub(crate) fn pinned_tag_of(token: &str) -> Option<PinnedTag> {
    // 整串必须是十六进制字符：const-hex 会剥掉 `0x` 前缀，先锁定字符集，前 16 字符解出的 tag 才确定等于铸造时写入的值。
    if token.len() != PINNED_TOKEN_LEN || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    const_hex::decode_to_array(&token.as_bytes()[..16]).ok()
}

/// 集群归址铸造：tag 指向本机 incarnation，随机半段复用 engine 的熵源，与本地归址逐字节同源。
pub(crate) struct MeshAddressing {
    mesh: Arc<dyn LivecellMesh>,
    random: LocalAddressing,
}

impl MeshAddressing {
    pub(crate) fn new(mesh: Arc<dyn LivecellMesh>) -> Self {
        Self {
            mesh,
            random: LocalAddressing,
        }
    }

    pub(crate) fn local_tag(&self) -> PinnedTag {
        self.mesh.local_pinned_tag()
    }
}

impl PageAddressing for MeshAddressing {
    fn mint(&self) -> Result<String, AddressError> {
        let tag = const_hex::encode(self.local_tag());
        let random = self.random.mint()?;
        Ok(format!("{tag}{random}"))
    }
}

struct PlacementSnapshot {
    epoch: u64,
    verified_since: Instant,
    tags: HashMap<PinnedTag, OwnerId>,
}

/// owner 判定：tag 表仅在 membership epoch 变化时重建；`verified_since` 记录当前 tag 集合首次被观察到的时刻，`gone_grace` 内缺席一律判 `Unsettled`，避免新节点就绪窗口内误判存活对端的页面失效。
pub(crate) struct MeshPlacement {
    mesh: Arc<dyn LivecellMesh>,
    gone_grace: Duration,
    watch: tokio::sync::watch::Receiver<u64>,
    snapshot: Mutex<PlacementSnapshot>,
    metrics: Arc<LivecellMetrics>,
}

impl MeshPlacement {
    pub(crate) fn new(
        mesh: Arc<dyn LivecellMesh>,
        gone_grace: Duration,
        metrics: Arc<LivecellMetrics>,
    ) -> Self {
        let watch = mesh.subscribe_membership();
        let epoch = *watch.borrow();
        let tags = mesh.live_owner_tags().into_iter().collect();
        let snapshot = Mutex::new(PlacementSnapshot {
            epoch,
            verified_since: Instant::now(),
            tags,
        });
        Self {
            mesh,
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
        let local_owner = self.mesh.local_owner();
        let _ = self.watch.has_changed();
        let epoch = *self.watch.borrow();
        let refresh = self
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .epoch
            != epoch;
        if refresh {
            let next: HashMap<PinnedTag, OwnerId> =
                self.mesh.live_owner_tags().into_iter().collect();
            let mut snapshot = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            if *self.watch.borrow() != epoch {
                return Locality::Unsettled;
            }
            if snapshot.epoch != epoch {
                if snapshot.tags != next {
                    snapshot.verified_since = Instant::now();
                }
                snapshot.tags = next;
                snapshot.epoch = epoch;
            }
        }
        let snapshot = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        if *self.watch.borrow() != snapshot.epoch {
            return Locality::Unsettled;
        }
        if snapshot
            .tags
            .get(&tag)
            .is_some_and(|owner| *owner == local_owner)
        {
            return Locality::Local;
        }
        if let Some(owner) = snapshot.tags.get(&tag) {
            return Locality::Foreign(*owner);
        }
        let settled = snapshot.verified_since.elapsed() >= self.gone_grace;
        if !settled {
            return Locality::Unsettled;
        }
        Locality::Gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::livecell::mesh::LivecellMesh;
    use bytes::Bytes;
    use kxed_core::Reject;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    struct PanickingPlacementMesh {
        panic_tags: AtomicBool,
        panic_local_owner: AtomicBool,
        advance_membership: AtomicBool,
        membership: tokio::sync::watch::Sender<u64>,
    }

    impl PanickingPlacementMesh {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                panic_tags: AtomicBool::new(false),
                panic_local_owner: AtomicBool::new(false),
                advance_membership: AtomicBool::new(false),
                membership: tokio::sync::watch::channel(0).0,
            })
        }
    }

    impl LivecellMesh for PanickingPlacementMesh {
        fn local_owner(&self) -> OwnerId {
            assert!(!self.panic_local_owner.swap(false, Ordering::SeqCst));
            OwnerId::new(0)
        }

        fn local_pinned_tag(&self) -> PinnedTag {
            [0; 8]
        }

        fn live_owners(&self) -> Vec<OwnerId> {
            vec![OwnerId::new(0)]
        }

        fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)> {
            assert!(!self.panic_tags.swap(false, Ordering::SeqCst));
            if self.advance_membership.swap(false, Ordering::SeqCst) {
                self.membership.send_modify(|epoch| *epoch += 1);
            }
            vec![([0; 8], OwnerId::new(0))]
        }

        fn subscribe_membership(&self) -> tokio::sync::watch::Receiver<u64> {
            self.membership.subscribe()
        }

        fn is_cluster_configured(&self) -> bool {
            false
        }

        fn is_cluster_observed(&self) -> bool {
            false
        }

        fn accepts_public_connections(&self) -> bool {
            true
        }

        fn tell(&self, _target: OwnerId, _header: Bytes, _payload: Bytes) -> Result<(), Reject> {
            Err(Reject::NoRoute)
        }

        fn ask(
            &self,
            _target: OwnerId,
            _header: Bytes,
            _payload: Bytes,
            _timeout: Duration,
        ) -> crate::livecell::mesh::MeshAskFuture {
            Box::pin(async { Err(crate::livecell::mesh::MeshAskError::NoRoute) })
        }
    }

    fn placement(mesh: Arc<dyn LivecellMesh>) -> MeshPlacement {
        MeshPlacement::new(mesh, Duration::ZERO, Arc::new(LivecellMetrics::new()))
    }

    fn local_token() -> String {
        format!(
            "{}0123456789abcdef0123456789abcdef",
            const_hex::encode([0; 8])
        )
    }

    #[test]
    fn mesh_callback_panic_does_not_poison_placement_snapshot() {
        let mesh = PanickingPlacementMesh::new();
        let placement = placement(mesh.clone());
        mesh.panic_tags.store(true, Ordering::SeqCst);
        mesh.membership.send_modify(|epoch| *epoch += 1);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            placement.locate(&local_token());
        }));
        assert!(result.is_err());
        assert_eq!(placement.locate(&local_token()), Locality::Local);
    }

    #[test]
    fn local_owner_callback_panic_does_not_poison_placement_snapshot() {
        let mesh = PanickingPlacementMesh::new();
        let placement = placement(mesh.clone());
        mesh.panic_local_owner.store(true, Ordering::SeqCst);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            placement.locate(&local_token());
        }));
        assert!(result.is_err());
        assert_eq!(placement.locate(&local_token()), Locality::Local);
    }

    #[test]
    fn membership_change_during_refresh_returns_unsettled() {
        let mesh = PanickingPlacementMesh::new();
        let placement = placement(mesh.clone());
        mesh.advance_membership.store(true, Ordering::SeqCst);
        mesh.membership.send_modify(|epoch| *epoch += 1);
        assert_eq!(placement.locate(&local_token()), Locality::Unsettled);
        assert_eq!(placement.locate(&local_token()), Locality::Local);
    }

    #[test]
    fn pinned_token_requires_the_full_shape() {
        let tag = [0xab, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07];
        let token = format!(
            "{}{}",
            const_hex::encode(tag),
            "0123456789abcdef0123456789abcdef"
        );
        assert_eq!(pinned_tag_of(&token), Some(tag));
        assert_eq!(pinned_tag_of(&token[..47]), None);
        assert_eq!(pinned_tag_of(&format!("{token}0")), None);
        assert_eq!(
            pinned_tag_of("zzzzzzzzzzzzzzzz0123456789abcdef0123456789abcdef"),
            None
        );
        assert_eq!(pinned_tag_of("0123456789abcdef0123456789abcdef"), None);
        assert_eq!(pinned_tag_of(""), None);
        assert_eq!(pinned_tag_of("zzzz"), None);
    }
}
