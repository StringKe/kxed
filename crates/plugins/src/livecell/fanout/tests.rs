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

#[cfg(feature = "livecell-sdui")]
#[tokio::test]
async fn first_realtime_form_carries_the_same_compiled_assets_to_both_subscribers() {
    use crate::livecell::mesh::scripted::connect_message;
    use kxed_livecell::sdui::{bundles::FORM_WIDGETS_SCRIPT, NumberInput, SchemaRender};
    use kxed_livecell::{
        AssetDescriptor, AssetDescriptorSource, ClusterRelay, ComponentEvent, ConnectOutcome,
        ConnectedPage, EventCtx, Lazy, LiveComponent, LiveResult, LivecellRuntime, MountCtx,
        RenderCtx, RenderSink, Viewer,
    };

    struct Room;
    impl LiveComponent for Room {
        async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
            ctx.subscribe("public:room");
            Ok(())
        }

        async fn event(&mut self, _: ComponentEvent, _: &mut EventCtx<'_>) -> LiveResult {
            Ok(())
        }

        fn render(&self, _: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
            sink.buf.push_static("<div id=\"lc-room\"></div>");
        }
    }

    async fn open(runtime: &LivecellRuntime, viewer: &Viewer) -> ConnectedPage {
        runtime.page("/room", || Room).unwrap();
        let page = runtime.mount("/room", None, viewer.clone()).await.unwrap();
        let connect = runtime.decode_message(&connect_message(&page)).unwrap();
        let ConnectOutcome::Attached(socket) = runtime.connect(connect, viewer).await.unwrap()
        else {
            panic!("未连接订阅页");
        };
        assert!(socket.response.assets.is_empty());
        socket
    }

    let viewer = Viewer::anonymous();
    let source = LivecellRuntime::default();
    let forward = super::admit_tests::forward();
    let peer = forward.runtime();
    let mut local = open(&source, &viewer).await;
    let mut remote = open(&peer, &viewer).await;
    peer.set_cluster_relay(ClusterRelay::new(|_| panic!("入站消息不得二次扇出")));
    let mesh = Arc::new(Recorder::new(None));
    source.set_cluster_relay(super::relay_closure(
        mesh.clone(),
        Arc::new(stage()),
        Arc::new(LivecellMetrics::new()),
        [9; 8],
        Arc::new(RelaySequencer::new(8)),
    ));
    let form = Lazy(|sink: &mut RenderSink<'_>| {
        RenderCtx::new("room", 0).render(NumberInput::make("amount"), sink);
    });
    assert_eq!(
        source.realtime("public:room", "room", form).await.unwrap(),
        1
    );
    let body = mesh.bodies().into_iter().next().unwrap();
    super::ingress::deliver_relayed(
        forward,
        Arc::new(tokio::sync::Mutex::new(())),
        OwnerId::new(3),
        [9; 8],
        body,
    )
    .await;
    let mut responses = Vec::new();
    for (runtime, socket) in [(&source, &mut local), (peer.as_ref(), &mut remote)] {
        let push = socket.receiver.try_recv().expect("订阅页收到表单");
        let response = runtime
            .push_response(&socket.session, &socket.page, &viewer, &push)
            .await
            .unwrap();
        assert!(
            matches!(&response.effects[..], [Effect::Morph { html, .. }] if html.contains("data-livecell-number-input"))
        );
        assert!(response.assets.iter().any(|asset| matches!(asset,
            AssetDescriptor::Script { source: AssetDescriptorSource::File { url }, .. }
            if runtime.asset(url.strip_prefix("assets/").unwrap()) == Some(FORM_WIDGETS_SCRIPT.source.content())
        )));
        responses.push((response.assets, response.effects));
    }
    assert_eq!(responses[0], responses[1]);
}
