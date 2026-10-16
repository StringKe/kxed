use super::*;
use crate::types::{AckError, ACK_SLOTS, PEER_ACK_SLOTS, PEER_ASK_SLOTS};

fn session(peer: u128, route: u64) -> AskOwner {
    AskOwner::Session {
        peer: NodeId(peer),
        route,
    }
}

#[tokio::test]
async fn failing_one_session_keeps_other_asks() {
    let metrics = Arc::new(Metrics::default());
    let table = AskTable::new(metrics);
    let a = table
        .insert(1, session(1, 7), Duration::from_secs(1))
        .unwrap();
    let b = table
        .insert(2, session(2, 9), Duration::from_secs(1))
        .unwrap();
    table.fail_session(NodeId(1), 7, AskError::PeerDead);
    assert_eq!(a.await.unwrap(), Err(AskError::PeerDead));
    assert_eq!(
        table.complete_from(
            NodeId(2),
            9,
            2,
            Ok(ReplyParts::plain(bytes::Bytes::from_static(b"ok")).unwrap()),
        ),
        Settle::Completed
    );
    assert_eq!(
        b.await.unwrap().unwrap().payload(),
        &bytes::Bytes::from_static(b"ok")
    );
}

#[tokio::test]
async fn shutdown_closes_unstarted_local_asks_and_interrupts_the_rest() {
    let table = AskTable::new(Arc::new(Metrics::default()));
    let second = Duration::from_secs(1);
    let queued = table.insert(1, AskOwner::Local, second).unwrap();
    let running = table.insert(2, AskOwner::Local, second).unwrap();
    let remote = table.insert(3, session(1, 7), second).unwrap();
    assert!(table.local_handler_cancellation(2).is_some());
    table.fail_unstarted_local(AskError::Closed);
    table.fail_all(AskError::Interrupted);
    assert_eq!(queued.await.unwrap(), Err(AskError::Closed));
    assert_eq!(running.await.unwrap(), Err(AskError::Interrupted));
    assert_eq!(remote.await.unwrap(), Err(AskError::Interrupted));
}

/// 同 peer 的另一条 session 被退休时，健康 session 上的在途 ask 必须存活。
#[tokio::test]
async fn retiring_a_duplicate_session_keeps_the_healthy_session_asks() {
    let metrics = Arc::new(Metrics::default());
    let table = AskTable::new(metrics);
    let mut healthy = table
        .insert(1, session(5, 1), Duration::from_secs(5))
        .unwrap();
    table.fail_session(NodeId(5), 2, AskError::Interrupted);
    assert!(healthy.try_recv().is_err());
    assert_eq!(
        table.complete_from(
            NodeId(5),
            1,
            1,
            Ok(ReplyParts::plain(bytes::Bytes::from_static(b"late")).unwrap()),
        ),
        Settle::Completed
    );
    assert_eq!(
        healthy.await.unwrap().unwrap().payload(),
        &bytes::Bytes::from_static(b"late")
    );
}

/// 另一条 session 的对端伪造 Reply 不得结算发往第三节点或本机的 ask。
#[tokio::test]
async fn a_foreign_session_cannot_settle_another_asks() {
    let metrics = Arc::new(Metrics::default());
    let table = AskTable::new(metrics);
    let mut remote = table
        .insert(1, session(3, 4), Duration::from_secs(5))
        .unwrap();
    let mut local = table
        .insert(2, AskOwner::Local, Duration::from_secs(5))
        .unwrap();
    let forged = Ok(ReplyParts::plain(bytes::Bytes::from_static(b"forged")).unwrap());
    assert_eq!(
        table.complete_from(NodeId(9), 1, 1, forged.clone()),
        Settle::Foreign
    );
    assert_eq!(
        table.complete_from(NodeId(9), 1, 2, forged),
        Settle::Foreign
    );
    assert_eq!(
        table.complete_from(NodeId(9), 1, 77, Err(AskError::Busy)),
        Settle::Unknown
    );
    assert!(remote.try_recv().is_err());
    assert!(local.try_recv().is_err());
}

#[tokio::test]
async fn ack_batch_only_completes_the_registering_session() {
    let metrics = Arc::new(Metrics::default());
    let table = AckTable::new(metrics);
    let mut a = table
        .insert(NodeId(1), 3, 7, Duration::from_secs(1))
        .unwrap();
    let mut b = table
        .insert(NodeId(2), 4, 7, Duration::from_secs(1))
        .unwrap();
    assert_eq!(table.complete_batch(NodeId(1), 99, [7, 8]), 1);
    assert!(a.try_recv().is_err());
    assert_eq!(table.complete_batch(NodeId(1), 3, [7]), 0);
    assert_eq!(a.await.unwrap(), Ok(()));
    table.fail_session(NodeId(2), 5, AckError::PeerDead);
    assert!(b.try_recv().is_err());
    table.fail_session(NodeId(2), 4, AckError::PeerDead);
    assert_eq!(b.await.unwrap(), Err(AckError::PeerDead));
}

#[tokio::test]
async fn ack_reject_from_a_foreign_session_is_ignored() {
    let metrics = Arc::new(Metrics::default());
    let table = AckTable::new(metrics);
    let mut pending = table
        .insert(NodeId(1), 3, 7, Duration::from_secs(1))
        .unwrap();
    assert_eq!(
        table.remove_from(NodeId(1), 8, 7, AckError::PeerDead),
        Settle::Foreign
    );
    assert!(pending.try_recv().is_err());
    assert_eq!(
        table.remove_from(NodeId(1), 3, 7, AckError::PeerDead),
        Settle::Completed
    );
    assert_eq!(pending.await.unwrap(), Err(AckError::PeerDead));
}

#[tokio::test]
async fn ack_deadline_completes_without_a_per_ack_timer() {
    let metrics = Arc::new(Metrics::default());
    let table = AckTable::new(metrics);
    let receiver = table
        .insert(NodeId(1), 1, 9, Duration::from_millis(1))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(2)).await;
    table.sweep();
    assert_eq!(receiver.await.unwrap(), Err(AckError::Timeout));
}

#[test]
fn cancelled_ask_releases_capacity_immediately() {
    let metrics = Arc::new(Metrics::default());
    let table = AskTable::new(metrics.clone());
    let mut receivers = Vec::new();
    for corr in 0..ASK_SLOTS as u128 {
        receivers.push(
            table
                .insert(corr, AskOwner::Local, Duration::from_secs(60))
                .unwrap(),
        );
    }
    assert!(matches!(
        table.insert(u128::MAX, AskOwner::Local, Duration::from_secs(60)),
        Err(AskError::Overloaded)
    ));
    assert!(metrics
        .render(&[])
        .contains("kxed_fabric_ask_table_full_total 1"));
    table.cancel(0);
    table
        .insert(u128::MAX, AskOwner::Local, Duration::from_secs(60))
        .unwrap();
    drop(receivers);
}

#[test]
fn ack_slots_are_bounded() {
    let metrics = Arc::new(Metrics::default());
    let table = AckTable::new(metrics.clone());
    let mut receivers = Vec::new();
    for id in 0..ACK_SLOTS as u128 {
        let peer = NodeId(1 + id / PEER_ACK_SLOTS as u128);
        receivers.push(table.insert(peer, 1, id, Duration::from_secs(60)).unwrap());
    }
    assert!(matches!(
        table.insert(NodeId(1), 1, u128::MAX, Duration::from_secs(60)),
        Err(AckError::Overloaded)
    ));
    assert!(metrics
        .render(&[])
        .contains("kxed_fabric_ack_table_full_total 1"));
    drop(receivers);
}

/// 一个慢 owner 只能耗尽自己的份额，发往其他 peer 与本机的请求仍有槽位。
#[test]
fn one_peer_cannot_fill_the_ask_table() {
    let metrics = Arc::new(Metrics::default());
    let table = AskTable::new(metrics.clone());
    let slow = NodeId(1);
    let mut held = Vec::new();
    for corr in 0..PEER_ASK_SLOTS as u128 {
        held.push(
            table
                .insert(corr, session(1, 7), Duration::from_secs(60))
                .unwrap(),
        );
    }
    assert!(matches!(
        table.insert(u128::MAX, session(1, 7), Duration::from_secs(60)),
        Err(AskError::Overloaded)
    ));
    assert!(matches!(
        table.insert(u128::MAX, session(1, 8), Duration::from_secs(60)),
        Err(AskError::Overloaded)
    ));
    assert!(metrics
        .render(&[])
        .contains("kxed_fabric_ask_peer_quota_full_total 2"));
    assert!(metrics
        .render(&[])
        .contains("kxed_fabric_ask_table_full_total 0"));
    held.push(
        table
            .insert(u128::MAX - 1, session(2, 1), Duration::from_secs(60))
            .unwrap(),
    );
    held.push(
        table
            .insert(u128::MAX - 2, AskOwner::Local, Duration::from_secs(60))
            .unwrap(),
    );
    assert_eq!(table.quota.used(slow), PEER_ASK_SLOTS);
    table.cancel(0);
    assert_eq!(table.quota.used(slow), PEER_ASK_SLOTS - 1);
    held.push(
        table
            .insert(u128::MAX, session(1, 7), Duration::from_secs(60))
            .unwrap(),
    );
    table.fail_session(slow, 7, AskError::PeerDead);
    assert_eq!(table.quota.used(slow), 0);
}

/// 分片后全表上限与 peer 份额仍是全局精确值：并发登记不超额，gauge 与实际在途一致。
#[test]
fn concurrent_inserts_respect_table_and_peer_limits() {
    let metrics = Arc::new(Metrics::default());
    let table = AskTable::new(metrics.clone());
    let accepted = |owner: AskOwner, base: u128| {
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8u128)
                .map(|worker| {
                    let table = &table;
                    scope.spawn(move || {
                        (0..256u128)
                            .filter_map(|n| {
                                table
                                    .insert(base + worker * 256 + n, owner, Duration::from_secs(60))
                                    .ok()
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|worker| worker.join().unwrap())
                .collect::<Vec<_>>()
        })
    };
    let remote = accepted(session(1, 7), 0);
    assert_eq!(remote.len(), PEER_ASK_SLOTS);
    let local = accepted(AskOwner::Local, 1 << 20);
    assert_eq!(remote.len() + local.len(), ASK_SLOTS);
    assert_eq!(
        metrics.ask_in_flight.load(Ordering::Acquire),
        ASK_SLOTS as u64
    );
    table.fail_all(AskError::Closed);
    assert_eq!(metrics.ask_in_flight.load(Ordering::Acquire), 0);
    assert_eq!(table.quota.used(NodeId(1)), 0);
}

#[test]
fn one_peer_cannot_fill_the_ack_table() {
    let metrics = Arc::new(Metrics::default());
    let table = AckTable::new(metrics.clone());
    let mut held = Vec::new();
    for id in 0..PEER_ACK_SLOTS as u128 {
        held.push(
            table
                .insert(NodeId(1), 1, id, Duration::from_secs(60))
                .unwrap(),
        );
    }
    assert!(matches!(
        table.insert(NodeId(1), 1, u128::MAX, Duration::from_secs(60)),
        Err(AckError::Overloaded)
    ));
    assert!(metrics
        .render(&[])
        .contains("kxed_fabric_ack_peer_quota_full_total 1"));
    held.push(
        table
            .insert(NodeId(2), 1, 0, Duration::from_secs(60))
            .unwrap(),
    );
    table.remove(NodeId(1), 0, AckError::PeerDead);
    held.push(
        table
            .insert(NodeId(1), 1, u128::MAX, Duration::from_secs(60))
            .unwrap(),
    );
}
