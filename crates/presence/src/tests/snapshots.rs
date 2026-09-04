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
use super::*;
