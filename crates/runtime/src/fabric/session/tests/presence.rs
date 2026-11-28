use super::*;

#[test]
fn presence_is_single_owner_lww_and_rejects_an_old_owner_evict() {
    let table = PresenceTable::new();
    let shared = crate::fabric::types::Uid(Bytes::from_static(b"shared"));
    let only_dead = crate::fabric::types::Uid(Bytes::from_static(b"only-dead"));
    table.put(shared.clone(), NodeId(1), 1, 10).unwrap();
    table.put(shared.clone(), NodeId(2), 1, 11).unwrap();
    table.put(only_dead.clone(), NodeId(1), 1, 30).unwrap();

    assert!(!table.evict(&shared, NodeId(1), u64::MAX));
    assert_eq!(
        table.owners(&shared),
        vec![PresenceEntry {
            node: NodeId(2),
            seq: 11,
        }]
    );

    table.put(shared.clone(), NodeId(7), 1, 20).unwrap();
    table.put(shared.clone(), NodeId(3), 1, 20).unwrap();
    table.put(shared.clone(), NodeId(9), 1, 20).unwrap();
    assert_eq!(table.get(&shared).unwrap().node, NodeId(3));

    table.evict_node(NodeId(1));
    assert_eq!(table.get(&shared).unwrap().node, NodeId(3));
    assert!(table.owners(&only_dead).is_empty());
    assert_eq!(table.len(), 1);
}

#[test]
fn authoritative_presence_sync_preserves_newer_and_other_owner_routes() {
    let table = PresenceTable::new();
    let owner = NodeId(1);
    let kept = crate::fabric::types::Uid(Bytes::from_static(b"kept"));
    let stale = crate::fabric::types::Uid(Bytes::from_static(b"stale"));
    let newer = crate::fabric::types::Uid(Bytes::from_static(b"newer"));
    let contested = crate::fabric::types::Uid(Bytes::from_static(b"contested"));
    let other = crate::fabric::types::Uid(Bytes::from_static(b"other"));
    table.put(kept.clone(), owner, 1, 10).unwrap();
    table.put(stale.clone(), owner, 1, 11).unwrap();
    table.put(newer.clone(), owner, 1, 30).unwrap();
    table.put(contested.clone(), NodeId(2), 1, 30).unwrap();
    table.put(other.clone(), NodeId(2), 1, 12).unwrap();

    table
        .sync_owner_entry(kept.clone(), owner, 1, 10, 20)
        .unwrap();
    table
        .sync_owner_entry(contested.clone(), owner, 1, 19, 20)
        .unwrap();
    table.finish_owner_sync(owner, 20);

    assert_eq!(table.get_owner(&kept, owner).unwrap().seq, 10);
    assert!(table.get_owner(&stale, owner).is_none());
    assert_eq!(table.get_owner(&newer, owner).unwrap().seq, 30);
    assert_eq!(table.get(&contested).unwrap().node, NodeId(2));
    assert_eq!(table.get(&other).unwrap().node, NodeId(2));
    assert_eq!(table.owner_entries(owner).len(), 2);
}

#[test]
fn an_older_snapshot_sweep_keeps_routes_confirmed_by_a_newer_snapshot() {
    let table = PresenceTable::new();
    let owner = NodeId(1);
    let confirmed = crate::fabric::types::Uid(Bytes::from_static(b"confirmed"));
    let unconfirmed = crate::fabric::types::Uid(Bytes::from_static(b"unconfirmed"));
    table
        .sync_owner_entry(confirmed.clone(), owner, 1, 5, 10)
        .unwrap();
    table
        .sync_owner_entry(unconfirmed.clone(), owner, 1, 6, 10)
        .unwrap();
    table
        .sync_owner_entry(confirmed.clone(), owner, 1, 5, 20)
        .unwrap();

    table.defer_owner_sync(owner, 10);
    table
        .sync_owner_entry(unconfirmed.clone(), owner, 1, 6, 20)
        .unwrap();
    while table.sweep_owner_sync(usize::MAX) {}

    assert_eq!(table.get_owner(&confirmed, owner).unwrap().seq, 5);
    assert_eq!(table.get_owner(&unconfirmed, owner).unwrap().seq, 6);
    assert_eq!(table.owner_entries(owner).len(), 2);
}

#[test]
fn stored_routes_do_not_retain_the_frame_buffers_their_uids_arrived_in() {
    let table = PresenceTable::new();
    let first = Bytes::from(vec![7u8; 64 * 1024]);
    let second = Bytes::from(vec![7u8; 64 * 1024]);
    let snapshot = Bytes::from(vec![9u8; 64 * 1024]);
    table
        .put(crate::fabric::types::Uid(first.slice(..8)), NodeId(3), 1, 1)
        .unwrap();
    table
        .put(
            crate::fabric::types::Uid(second.slice(..8)),
            NodeId(2),
            1,
            2,
        )
        .unwrap();
    table
        .sync_owner_entry(
            crate::fabric::types::Uid(snapshot.slice(..8)),
            NodeId(4),
            1,
            1,
            1,
        )
        .unwrap();
    assert_eq!(
        table
            .get(&crate::fabric::types::Uid(first.slice(..8)))
            .unwrap()
            .node,
        NodeId(2)
    );
    assert_eq!(table.uid_bytes(), 16);
    assert!(first.is_unique(), "表 key 仍引用首帧缓冲");
    assert!(second.is_unique(), "换 owner 后的索引项仍引用来帧缓冲");
    assert!(snapshot.is_unique(), "snapshot 合并的 route 仍引用来帧缓冲");
}

/// stale sweep 必须在 entry 写锁内摘 owner 索引：先放锁会让并发 put 重建的 entry 被摘掉，evict_node 之后这条路由永远指向死节点。
#[test]
fn a_stale_sweep_never_orphans_a_concurrently_written_route() {
    let table = Arc::new(PresenceTable::new());
    let node = NodeId(7);
    let writer = table.clone();
    let sweeper = table.clone();
    let uids: Vec<crate::fabric::types::Uid> = (0..64u8)
        .map(|index| crate::fabric::types::Uid(Bytes::from(vec![index])))
        .collect();
    let written = uids.clone();
    let write_thread = std::thread::spawn(move || {
        for round in 1..=200u64 {
            for uid in &written {
                let _ = writer.put(uid.clone(), node, 1, round);
            }
        }
    });
    for revision in 1..=200u64 {
        sweeper.finish_owner_sync(node, revision);
    }
    write_thread.join().expect("presence writer thread");
    let indexed: HashSet<crate::fabric::types::Uid> = table
        .owner_entries(node)
        .into_iter()
        .map(|(uid, _)| uid)
        .collect();
    for uid in &uids {
        if table.get(uid).is_some() {
            assert!(
                indexed.contains(uid),
                "活路由必须留在 owner 索引里，否则 evict_node 漏掉它"
            );
        }
    }
}

fn sized_uid(id: usize, len: usize) -> crate::fabric::types::Uid {
    let mut bytes = vec![b'u'; len];
    bytes[..8].copy_from_slice(&(id as u64).to_le_bytes());
    crate::fabric::types::Uid(Bytes::from(bytes))
}

#[test]
fn presence_route_slots_admit_exactly_their_capacity_and_recover_after_eviction() {
    use crate::fabric::session::presence::PRESENCE_ROUTE_CAPACITY;
    let table = PresenceTable::new();
    for id in 0..PRESENCE_ROUTE_CAPACITY {
        table.put(sized_uid(id, 8), NodeId(1), 1, 1).unwrap();
    }
    assert_eq!(table.len(), PRESENCE_ROUTE_CAPACITY);
    let overflow = sized_uid(PRESENCE_ROUTE_CAPACITY, 8);
    assert_eq!(
        table.put(overflow.clone(), NodeId(2), 1, 1),
        Err(Reject::Busy)
    );
    assert_eq!(table.admission_reject_total(), 1);
    assert!(table.get(&overflow).is_none());

    table.put(sized_uid(0, 8), NodeId(2), 1, 2).unwrap();
    assert_eq!(table.get(&sized_uid(0, 8)).unwrap().node, NodeId(2));
    assert!(table.evict(&sized_uid(0, 8), NodeId(2), 2));
    table.put(overflow.clone(), NodeId(2), 1, 1).unwrap();
    assert_eq!(
        table.put(sized_uid(0, 8), NodeId(2), 1, 3),
        Err(Reject::Busy)
    );

    table.evict_node(NodeId(1));
    assert_eq!(table.len(), 1);
    assert_eq!(table.owner_count(NodeId(1)), 0);
    for id in 1..PRESENCE_ROUTE_CAPACITY {
        table.put(sized_uid(id, 8), NodeId(3), 1, 1).unwrap();
    }
    assert_eq!(table.len(), PRESENCE_ROUTE_CAPACITY);
    assert_eq!(table.admission_reject_total(), 2);
}

#[test]
fn presence_uid_bytes_admit_exactly_their_budget_and_return_on_eviction() {
    use crate::fabric::session::presence::{PRESENCE_ROUTE_CAPACITY, PRESENCE_UID_BYTES};
    const UID_LEN: usize = 1024;
    let routes = PRESENCE_UID_BYTES / UID_LEN;
    assert!(routes < PRESENCE_ROUTE_CAPACITY);
    let table = PresenceTable::new();
    for id in 0..routes {
        table.put(sized_uid(id, UID_LEN), NodeId(1), 1, 1).unwrap();
    }
    assert_eq!(table.uid_bytes(), PRESENCE_UID_BYTES);
    assert_eq!(
        table.put(sized_uid(routes, 8), NodeId(1), 1, 1),
        Err(Reject::Busy)
    );
    assert_eq!(table.admission_reject_total(), 1);

    table.evict_node(NodeId(1));
    assert!(table.is_empty());
    assert_eq!(table.uid_bytes(), 0);
    for id in 0..routes {
        table.put(sized_uid(id, UID_LEN), NodeId(2), 1, 1).unwrap();
    }
    assert_eq!(table.uid_bytes(), PRESENCE_UID_BYTES);
}
