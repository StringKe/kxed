//! N=1 的 mesh 实现与注入位。远端操作在这里终止，不进任何 socket，
//! 单进程部署因此不需要为一条永远打不通的路径付出连接与编码开销。

use super::{LivecellMesh, MeshAskError, MeshAskFuture, OwnerId, PinnedTag};
use bytes::Bytes;
use kxed_core::Reject;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// N=1 的本机标识。进程只有一个，plugin 又只比较相等，常量取值即可。
const LOCAL_OWNER: OwnerId = OwnerId::new(0);

/// N=1 的本机归址标签。没有第二个 incarnation 可归址，本机铸造的 token 前缀恒为它。
const LOCAL_TAG: PinnedTag = [0; 8];

/// 单进程 mesh。持有成员视图的发送端，订阅者因此永远看不到变化，也不会因为
/// 发送端被丢弃就立刻收到一次关闭而误判成员已变。
pub struct LocalLivecellMesh {
    membership: watch::Sender<u64>,
}

impl Default for LocalLivecellMesh {
    fn default() -> Self {
        Self {
            membership: watch::channel(0).0,
        }
    }
}

impl LocalLivecellMesh {
    pub fn new() -> Self {
        Self::default()
    }
}

impl LivecellMesh for LocalLivecellMesh {
    fn local_owner(&self) -> OwnerId {
        LOCAL_OWNER
    }

    fn local_pinned_tag(&self) -> PinnedTag {
        LOCAL_TAG
    }

    fn live_owners(&self) -> Vec<OwnerId> {
        vec![LOCAL_OWNER]
    }

    fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)> {
        vec![(LOCAL_TAG, LOCAL_OWNER)]
    }

    fn subscribe_membership(&self) -> watch::Receiver<u64> {
        self.membership.subscribe()
    }

    fn is_cluster_configured(&self) -> bool {
        false
    }

    fn is_cluster_observed(&self) -> bool {
        false
    }

    /// N=1 只有这一个进程在服务浏览器，公开连接必然由它承接。
    fn accepts_public_connections(&self) -> bool {
        true
    }

    /// 没有远端可投递。回 `NoRoute` 而不是 `Ok`：调用方据此记 rejected，
    /// 不会把一次静默丢弃当成送达。
    fn tell(&self, _target: OwnerId, _header: Bytes, _payload: Bytes) -> Result<(), Reject> {
        Err(Reject::NoRoute)
    }

    fn ask(
        &self,
        _target: OwnerId,
        _header: Bytes,
        _payload: Bytes,
        _timeout: Duration,
    ) -> MeshAskFuture {
        Box::pin(async { Err(MeshAskError::NoRoute) })
    }
}

/// 注入位。host 在 assembly 期放进 plugin state，plugin 从状态里取出实现；
/// 没有 host 注入时它就是单进程实现，plugin 不需要分支。
#[derive(Clone)]
pub struct InstalledLivecellMesh {
    inner: Arc<dyn LivecellMesh>,
}

impl InstalledLivecellMesh {
    pub fn new(mesh: Arc<dyn LivecellMesh>) -> Self {
        Self { inner: mesh }
    }

    pub fn local() -> Self {
        Self::new(Arc::new(LocalLivecellMesh::new()))
    }

    pub fn inner(&self) -> Arc<dyn LivecellMesh> {
        self.inner.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{InstalledLivecellMesh, LivecellMesh, LocalLivecellMesh, MeshAskError};
    use bytes::Bytes;
    use kxed_core::Reject;
    use std::time::Duration;

    #[test]
    fn n1_mesh_only_ever_reports_the_local_process() {
        let mesh = LocalLivecellMesh::new();
        let local = mesh.local_owner();
        assert_eq!(mesh.live_owners(), vec![local]);
        assert_eq!(
            mesh.live_owner_tags(),
            vec![(mesh.local_pinned_tag(), local)]
        );
        assert!(!mesh.is_cluster_configured());
        assert!(!mesh.is_cluster_observed());
    }

    #[test]
    fn n1_membership_never_changes_and_never_closes() {
        let mesh = LocalLivecellMesh::new();
        let receiver = mesh.subscribe_membership();
        assert!(!receiver.has_changed().expect("membership stays open"));
    }

    #[tokio::test]
    async fn n1_remote_delivery_fails_without_touching_a_socket() {
        let mesh = InstalledLivecellMesh::local().inner();
        let target = mesh.local_owner();
        assert_eq!(
            mesh.tell(target, Bytes::new(), Bytes::new()),
            Err(Reject::NoRoute)
        );
        let reply = mesh
            .ask(target, Bytes::new(), Bytes::new(), Duration::from_secs(1))
            .await;
        assert_eq!(reply, Err(MeshAskError::NoRoute));
    }
}
