use crate::fabric::TopicId;

fn envelope(
    kind: u16,
    payload: Vec<u8>,
    source: Option<NodeId>,
    generation: Option<u64>,
) -> Envelope {
    Envelope {
        id: 1,
        corr: 0,
        kind,
        dest: Dest::Topic(TopicId(Bytes::from_static(PRESENCE_TOPIC))),
        payload: Bytes::from(payload),
        want_ack: false,
        source,
        source_generation: generation,
        route_applied: false,
        trace: None,
    }
}

/// 帧自称的 owner 就是本机的活身份：一旦身份绑定放行，这些帧都会改写本机名下的路由。
fn frames_claiming(presence: &PresenceRuntime, held: &Uid, forged: &Uid) -> Vec<(u16, Vec<u8>)> {
    let node = presence.fabric.local_id().0;
    let generation = presence.fabric.local_generation();
    let revision = presence.next_sequence();
    let sync = |frame: SyncFrame| (KIND_PRESENCE_SYNC, postcard::to_allocvec(&frame).unwrap());
    vec![
        (
            KIND_PRESENCE_PUT,
            postcard::to_allocvec(&Put {
                uid: forged.clone(),
                node,
                generation,
                seq: presence.next_sequence(),
            })
            .unwrap(),
        ),
        (
            KIND_PRESENCE_EVICT,
            postcard::to_allocvec(&Evict {
                uid: held.clone(),
                node,
                generation,
                seq: presence.next_sequence(),
            })
            .unwrap(),
        ),
        sync(SyncFrame::Begin {
            node,
            generation,
            revision,
            count: 1,
        }),
        sync(SyncFrame::Entry {
            node,
            generation,
            revision,
            uid: forged.clone(),
            seq: revision,
        }),
        sync(SyncFrame::End {
            node,
            generation,
            revision,
            count: 1,
        }),
        sync(SyncFrame::Empty {
            node,
            generation,
            revision: presence.next_sequence(),
        }),
    ]
}

/// SPEC 的身份绑定：Put、Evict 与 Sync 声明的 node 和 generation 必须等于承载它的 Fabric session 身份，本地投递没有 session 身份，同样不能冒充任何节点。
#[tokio::test]
async fn presence_frames_not_bound_to_the_session_identity_are_refused() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::managed(fabric.clone()).unwrap();
    let handler = crate::presence::PresenceHandler::wrap(presence.clone(), CountingHandler::new());
    let node = fabric.local_id();
    let generation = fabric.local_generation();
    let held = Uid(Bytes::from_static(b"held-by-the-claimed-node"));
    let forged = Uid(Bytes::from_static(b"forged-for-the-claimed-node"));
    let (sender, _receiver) = mpsc::channel(1);
    presence
        .bind_user(held.clone(), presence.conns.alloc(), sender)
        .unwrap();
    let held_route = fabric.presence().get(&held);

    let identities = [
        (Some(NodeId(node.0.wrapping_add(1))), Some(generation)),
        (Some(node), Some(generation.wrapping_add(1))),
        (Some(node), None),
        (None, None),
    ];
    for (source, source_generation) in identities {
        for (kind, payload) in frames_claiming(&presence, &held, &forged) {
            let mut applied = envelope(kind, payload.clone(), source, source_generation);
            assert_eq!(
                handler.admit_envelope(InboundMode::RemoteTell, &mut applied),
                Err(Reject::NoRoute),
                "remote kind {kind} from {source:?}/{source_generation:?}"
            );
            assert!(!applied.route_applied);
            for mode in [InboundMode::LocalTell, InboundMode::RemoteTell] {
                let admitted = envelope(kind, payload.clone(), source, source_generation);
                assert_eq!(handler.admit(mode, &admitted), Err(Reject::NoRoute));
            }
            let routed = envelope(kind, payload, source, source_generation);
            assert_eq!(handler.route_tell(routed), Err(Reject::NoRoute));
        }
    }
    presence.sweep_owner_routes().await;

    assert_eq!(fabric.presence().get(&held), held_route);
    assert!(fabric.presence().get(&forged).is_none());
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

/// 快照 count 的接收端上限取 `presence.max_owner_routes` 的配置值，而不是固定常量。
#[tokio::test]
async fn snapshot_counts_are_bounded_by_the_configured_owner_route_limit() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::managed(fabric.clone()).unwrap();
    presence.set_max_owner_routes(4);
    let node = fabric.local_id();
    let generation = fabric.local_generation();
    let begin = |count: u64| {
        let frame = SyncFrame::Begin {
            node: node.0,
            generation,
            revision: presence.next_sequence(),
            count,
        };
        let payload = postcard::to_allocvec(&frame).unwrap();
        envelope(KIND_PRESENCE_SYNC, payload, Some(node), Some(generation))
    };

    assert_eq!(presence.validate_sync(&begin(4)), Ok(()));
    assert_eq!(presence.validate_sync(&begin(5)), Err(Reject::TooLarge));
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

/// 解不开的对端帧与身份不符一样回 `NoRoute`，运维只能从按帧种类的计数里分辨出格式拒绝。
#[tokio::test]
async fn undecodable_peer_frames_are_counted_by_kind() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::managed(fabric.clone()).unwrap();
    let node = fabric.local_id();
    let generation = fabric.local_generation();
    let garbage = |kind: u16| envelope(kind, vec![0xff; 3], Some(node), Some(generation));

    assert_eq!(
        presence.validate_put(&garbage(KIND_PRESENCE_PUT)),
        Err(Reject::NoRoute)
    );
    assert_eq!(
        presence.apply_put(&garbage(KIND_PRESENCE_PUT)),
        Err(Reject::NoRoute)
    );
    assert_eq!(
        presence.apply_sync(&garbage(KIND_PRESENCE_SYNC)),
        Err(Reject::NoRoute)
    );
    let rendered = presence.render_metrics();
    for line in [
        "kxed_presence_peer_decode_reject_total{operation=\"put\"} 2\n",
        "kxed_presence_peer_decode_reject_total{operation=\"evict\"} 0\n",
        "kxed_presence_peer_decode_reject_total{operation=\"sync\"} 1\n",
    ] {
        assert!(rendered.contains(line), "{rendered}");
    }
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

use super::*;
