#[tokio::test]
async fn incomplete_or_stale_snapshots_never_delete_newer_routes() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone());
    let node = fabric.local_id();
    let generation = fabric.local_generation();
    let existing = Uid(Bytes::from_static(b"existing"));
    let newer = Uid(Bytes::from_static(b"newer"));

    let initial = presence.next_sequence();
    presence
        .apply_put_value(Put {
            uid: existing.clone(),
            node: node.0,
            generation,
            seq: initial,
        })
        .unwrap();

    let incomplete = presence.next_sequence();
    presence
        .apply_sync_frame(SyncFrame::Begin {
            node: node.0,
            generation,
            revision: incomplete,
            count: 1,
        })
        .unwrap();
    // 缺少 Entry 会让 End 不具权威性，因此必须保留现有状态。
    assert_eq!(
        presence.apply_sync_frame(SyncFrame::End {
            node: node.0,
            generation,
            revision: incomplete,
            count: 1,
        }),
        Err(Reject::Busy)
    );
    assert!(fabric.presence().get_owner(&existing, node).is_some());

    let stale_snapshot = presence.next_sequence();
    presence
        .apply_sync_frame(SyncFrame::Begin {
            node: node.0,
            generation,
            revision: stale_snapshot,
            count: 0,
        })
        .unwrap();
    let newer_put = presence.next_sequence();
    presence
        .apply_put_value(Put {
            uid: newer.clone(),
            node: node.0,
            generation,
            seq: newer_put,
        })
        .unwrap();
    // 与较旧空 snapshot 并发的 Put 会阻止旧 End 删除它。
    presence
        .apply_sync_frame(SyncFrame::End {
            node: node.0,
            generation,
            revision: stale_snapshot,
            count: 0,
        })
        .unwrap();
    presence.sweep_owner_routes().await;
    assert_eq!(
        fabric.presence().get_owner(&newer, node).unwrap().seq,
        newer_put
    );

    let pre_evict_snapshot = presence.next_sequence();
    presence
        .apply_sync_frame(SyncFrame::Begin {
            node: node.0,
            generation,
            revision: pre_evict_snapshot,
            count: 1,
        })
        .unwrap();
    presence
        .apply_sync_frame(SyncFrame::Entry {
            node: node.0,
            generation,
            revision: pre_evict_snapshot,
            uid: newer.clone(),
            seq: newer_put,
        })
        .unwrap();
    let newer_evict = presence.next_sequence();
    presence
        .apply_evict_value(Evict {
            uid: newer.clone(),
            node: node.0,
            generation,
            seq: newer_evict,
        })
        .unwrap();
    presence
        .apply_sync_frame(SyncFrame::End {
            node: node.0,
            generation,
            revision: pre_evict_snapshot,
            count: 1,
        })
        .unwrap();
    presence.sweep_owner_routes().await;
    assert!(fabric.presence().get_owner(&newer, node).is_none());

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test]
async fn sync_entry_from_a_departed_owner_never_restores_its_route() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone());
    let departed = NodeId(u128::from(u64::MAX));
    let generation = 7;
    let revision = presence.next_sequence();
    let uid = Uid(Bytes::from_static(b"owned-by-a-dead-node"));
    presence.seed_pending_sync(departed, generation, revision);

    // Begin 之后 owner 才消失，排队中的 Entry 不得把路由重建回一个不再存活的 generation。
    presence
        .apply_sync_frame(SyncFrame::Entry {
            node: departed.0,
            generation,
            revision,
            uid: uid.clone(),
            seq: revision,
        })
        .unwrap();
    assert!(fabric.presence().get(&uid).is_none());

    // 同一 snapshot 的 End 也早退，因此不会累积 recovery 请求。
    presence
        .apply_sync_frame(SyncFrame::End {
            node: departed.0,
            generation,
            revision,
            count: 1,
        })
        .unwrap();
    assert!(fabric.presence().get(&uid).is_none());

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

use super::*;
