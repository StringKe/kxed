use super::{enqueue_relay, fan_out, RelayEnqueue};
use crate::livecell::forward::{LcRelayBody, RelaySequencer, StreamStage, LC_INLINE_BYTES};
use crate::livecell::mesh::{LivecellMesh, MeshAskError, MeshAskFuture, OwnerId, PinnedTag};
use crate::livecell::metrics::LivecellMetrics;
use bytes::Bytes;
use kxed_core::Reject;
use kxed_livecell::{Effect, EffectDelivery, RelayFrame, RelayTarget};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

const PEERS: u128 = 9;

/// 本机是 0 号，1..=9 号是 peer；`refuse` 号 peer 的 tell 被拒。notify 的 relay 用例同样用它。
pub(crate) struct Recorder {
    refuse: Option<OwnerId>,
    told: Mutex<Vec<(OwnerId, Bytes)>>,
    membership: watch::Sender<u64>,
}

impl Recorder {
    pub(crate) fn new(refuse: Option<OwnerId>) -> Self {
        Self {
            refuse,
            told: Mutex::new(Vec::new()),
            membership: watch::channel(0).0,
        }
    }

    pub(crate) fn bodies(&self) -> Vec<LcRelayBody> {
        let told = self.told.lock().unwrap();
        told.iter()
            .map(|(_, body)| serde_json::from_slice(body).expect("relay body"))
            .collect()
    }
}

impl LivecellMesh for Recorder {
    fn local_owner(&self) -> OwnerId {
        OwnerId::new(0)
    }

    fn local_pinned_tag(&self) -> PinnedTag {
        [0; 8]
    }

    fn live_owners(&self) -> Vec<OwnerId> {
        (0..=PEERS).map(OwnerId::new).collect()
    }

    fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)> {
        (0..=PEERS)
            .map(|raw| ([raw as u8; 8], OwnerId::new(raw)))
            .collect()
    }

    fn subscribe_membership(&self) -> watch::Receiver<u64> {
        self.membership.subscribe()
    }

    fn is_cluster_configured(&self) -> bool {
        true
    }

    fn is_cluster_observed(&self) -> bool {
        true
    }

    fn accepts_public_connections(&self) -> bool {
        true
    }

    fn tell(&self, target: OwnerId, _header: Bytes, payload: Bytes) -> Result<(), Reject> {
        if Some(target) == self.refuse {
            return Err(Reject::NoRoute);
        }
        self.told.lock().unwrap().push((target, payload));
        Ok(())
    }

    fn ask(&self, _: OwnerId, _: Bytes, _: Bytes, _: Duration) -> MeshAskFuture {
        Box::pin(async { Err(MeshAskError::Interrupted) })
    }
}

fn large_frame() -> RelayFrame {
    RelayFrame {
        target: RelayTarget::Topic("room".to_string()),
        delivery: Arc::new(EffectDelivery::new(Effect::Morph {
            target: "#room".to_string(),
            html: "x".repeat(LC_INLINE_BYTES + 1),
        })),
    }
}

/// 一条大载荷装得下、第二份副本装不下的预算：按 peer 重复计账时第二个 peer 就被拒。
fn stage() -> StreamStage {
    StreamStage::new(LC_INLINE_BYTES * 5 / 2, Duration::from_secs(10))
}

fn fan(mesh: &Recorder, stage: &StreamStage) {
    let metrics = LivecellMetrics::new();
    fan_out(
        mesh,
        stage,
        &metrics,
        [7; 8],
        &RelaySequencer::new(8),
        large_frame(),
    );
}

fn streams(mesh: &Recorder) -> Vec<(u64, u32)> {
    mesh.bodies()
        .into_iter()
        .map(|body| match body {
            LcRelayBody::Stream { stream, chunks } => (stream, chunks),
            _ => panic!("超过内联上限的扇出必须走暂存"),
        })
        .collect()
}

#[test]
fn a_large_fanout_stages_one_shared_stream_and_leaves_the_reply_budget_intact() {
    let mesh = Recorder::new(None);
    let stage = stage();
    fan(&mesh, &stage);

    let streams = streams(&mesh);
    assert_eq!(streams.len(), PEERS as usize, "每个 peer 都收到扇出");
    assert!(streams.iter().all(|entry| *entry == streams[0]));
    assert_eq!(stage.staged_entries(), 1);

    let reply = Bytes::from(vec![b'r'; LC_INLINE_BYTES * 2]);
    stage
        .stage(reply)
        .expect("未拉取的扇出不能挤掉首屏与命令回复的暂存");
}

#[test]
fn a_refused_peer_does_not_pin_the_staged_fanout() {
    let mesh = Recorder::new(Some(OwnerId::new(4)));
    let stage = stage();
    fan(&mesh, &stage);

    let streams = streams(&mesh);
    assert_eq!(streams.len(), PEERS as usize - 1);
    let (stream, chunks) = streams[0];
    for _ in &streams {
        for index in 0..chunks {
            assert!(stage.fetch(stream, index).is_some());
        }
    }
    assert_eq!(stage.staged_entries(), 0, "送达的 peer 全部取完即释放");
}

#[test]
fn a_full_relay_queue_drops_frames_before_parsing_them() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let source = OwnerId::new(3);
    let retire = serde_json::to_vec(&LcRelayBody::Retire {
        page: "p".to_string(),
        session: "s".to_string(),
    })
    .unwrap();
    assert_eq!(
        enqueue_relay(&tx, source, [1; 8], b"not json"),
        RelayEnqueue::Malformed
    );
    assert_eq!(
        enqueue_relay(&tx, source, [1; 8], &retire),
        RelayEnqueue::Queued,
        "a malformed frame does not keep the slot it reserved"
    );
    assert_eq!(
        enqueue_relay(&tx, source, [1; 8], b"not json"),
        RelayEnqueue::Full,
        "the full queue answers before the payload is parsed"
    );
    let (from, epoch, body) = rx.try_recv().unwrap();
    assert_eq!((from, epoch), (source, [1; 8]));
    assert!(matches!(body, LcRelayBody::Retire { .. }));
}
