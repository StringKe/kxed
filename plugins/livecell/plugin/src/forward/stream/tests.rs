use super::super::{LcReply, LivecellForward, LivecellInbound};
use crate::mesh::{
    LivecellMesh, LocalLivecellMesh, MeshAskError, MeshAskFuture, MeshInbound, OwnerId, PinnedTag,
};
use bytes::Bytes;
use kxed_core::Reject;
use kxed_livecell::{Layout, LivecellRuntime, Viewer};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

const OWNER: OwnerId = OwnerId::new(1);

/// 把接入侧的 ask 直接交给 owner 侧真实的 LivecellInbound，回程是 owner 实际写出的字节。
struct OwnerLoop {
    owner: Arc<LivecellInbound>,
    membership: watch::Sender<u64>,
}

impl LivecellMesh for OwnerLoop {
    fn local_owner(&self) -> OwnerId {
        OwnerId::new(2)
    }

    fn local_pinned_tag(&self) -> PinnedTag {
        [2; 8]
    }

    fn live_owners(&self) -> Vec<OwnerId> {
        vec![OWNER, self.local_owner()]
    }

    fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)> {
        vec![([1; 8], OWNER), ([2; 8], self.local_owner())]
    }

    fn subscribe_membership(&self) -> watch::Receiver<u64> {
        self.membership.subscribe()
    }

    fn cluster_configured(&self) -> bool {
        true
    }

    fn cluster_observed(&self) -> bool {
        true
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
        header: Bytes,
        payload: Bytes,
        _timeout: Duration,
    ) -> MeshAskFuture {
        let owner = self.owner.clone();
        Box::pin(async move {
            owner
                .on_ask_parts(MeshInbound::new(Some(OwnerId::new(2)), header, payload))
                .await
                .map_err(|_| MeshAskError::Interrupted)
        })
    }
}

fn forward(mesh: Arc<dyn LivecellMesh>) -> LivecellForward {
    LivecellForward::new(
        mesh,
        Arc::new(LivecellRuntime::default()),
        Layout::new(),
        Duration::from_secs(1),
        Duration::from_secs(1),
        4,
        1024 * 1024,
        8,
        32,
        Default::default(),
        8,
        8,
        Duration::from_secs(30),
        false,
    )
}

fn stream_reply(stream: u64, chunks: u32) -> LcReply {
    LcReply::Stream {
        http_status: 200,
        session: None,
        stream,
        chunks,
        bytes: 0,
    }
}

/// owner 的暂存条目已过期时回的是 Busy 加错误 JSON：接入侧必须报失败，
/// 不能把错误文本当作分块拼进 200 响应体。
#[tokio::test]
async fn an_expired_stream_fails_instead_of_splicing_the_error_body() {
    let owner = forward(Arc::new(LocalLivecellMesh::new()));
    let payload = Bytes::from(vec![b'x'; super::super::LC_INLINE_BYTES * 2]);
    let (live, chunks, _) = owner.stage().stage(payload.clone()).expect("stage");
    let access = forward(Arc::new(OwnerLoop {
        owner: Arc::new(owner.inbound()),
        membership: watch::channel(0).0,
    }));
    let viewer = Viewer::anonymous();

    let (status, _, body) = access
        .fetch_stream(OWNER, &stream_reply(live, chunks), &viewer)
        .await
        .unwrap_or_else(|_| panic!("a live stream is fetched whole"));
    assert_eq!((status, body), (200, payload));

    let expired = access
        .fetch_stream(OWNER, &stream_reply(live + 100, chunks), &viewer)
        .await;
    assert!(
        expired.is_err(),
        "an expired stream must not assemble into a 200 body"
    );
}
