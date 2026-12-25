use super::*;

/// 把这条 session 的出站信用取到扇出地板，之后任何扇出类 kind 都拿不到 permit。
/// permit 必须一直被持有：drop 会把信用还回去。
fn starve_fanout_credit(session: &PeerSession) -> Vec<crate::fabric::session::AppPermit<'_>> {
    let mut held = Vec::new();
    while let Ok(permit) = session.reserve_app(KIND_BROADCAST, 16) {
        held.push(permit);
        assert!(
            held.len() <= crate::fabric::types::INITIAL_CREDIT as usize,
            "信用必须在地板处耗尽"
        );
    }
    held
}

/// 部分 peer Busy 时返回 Ok：整体 Err 会让调用方按失败重发，对已经接纳的 peer 造成重复投递。只有一个 peer 都没接纳时才是 Busy，两种情况都记 partial_busy。
#[tokio::test]
async fn topic_fanout_is_ok_while_any_peer_accepts_and_busy_only_when_none_do() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let accepting = FabricHandle::local_only(CountingHandler::new()).await;
    let starved = FabricHandle::local_only(CountingHandler::new()).await;
    connect_direct(&source, &accepting).await.unwrap();
    connect_direct(&source, &starved).await.unwrap();
    wait_credit(&source, accepting.local_id()).await;
    wait_credit(&source, starved.local_id()).await;

    let starved_session = current_session(&source, starved.local_id()).expect("starved session");
    let accepting_session =
        current_session(&source, accepting.local_id()).expect("accepting session");
    let starved_permits = starve_fanout_credit(&starved_session);

    let topic = TopicId(Bytes::from_static(b"room"));
    assert_eq!(
        source.tell(
            Dest::Topic(topic.clone()),
            KIND_BROADCAST,
            Bytes::from_static(b"partial")
        ),
        Ok(()),
        "还有 peer 接纳时不得报 Busy"
    );
    assert_eq!(
        source.metrics().topic_partial_busy.load(Ordering::Relaxed),
        1,
        "部分失败必须留下计数"
    );

    let accepting_permits = starve_fanout_credit(&accepting_session);
    assert_eq!(
        source.tell(
            Dest::Topic(topic),
            KIND_BROADCAST,
            Bytes::from_static(b"none")
        ),
        Err(Reject::Busy),
        "一个 peer 都没接纳时必须报 Busy"
    );
    assert_eq!(
        source.metrics().topic_partial_busy.load(Ordering::Relaxed),
        2
    );

    drop((starved_permits, accepting_permits));
    source.shutdown().await;
    accepting.shutdown().await;
    starved.shutdown().await;
}

#[tokio::test]
async fn acked_topic_fanout_is_ok_while_any_peer_acks_and_busy_only_when_none_do() {
    let source = FabricHandle::local_only(CountingHandler::new()).await;
    let accepting = FabricHandle::local_only(CountingHandler::new()).await;
    let starved = FabricHandle::local_only(CountingHandler::new()).await;
    connect_direct(&source, &accepting).await.unwrap();
    connect_direct(&source, &starved).await.unwrap();
    wait_credit(&source, accepting.local_id()).await;
    wait_credit(&source, starved.local_id()).await;

    let starved_session = current_session(&source, starved.local_id()).expect("starved session");
    let accepting_session =
        current_session(&source, accepting.local_id()).expect("accepting session");
    let starved_permits = starve_fanout_credit(&starved_session);

    let topic = TopicId(Bytes::from_static(b"room"));
    let deadline = Duration::from_secs(5);
    assert_eq!(
        source
            .tell_acked(
                Dest::Topic(topic.clone()),
                KIND_BROADCAST,
                Bytes::from_static(b"partial"),
                deadline,
            )
            .await,
        Ok(()),
        "已有 peer ack 时整体 Err 会让调用方重发并重复投递"
    );
    assert_eq!(
        source.metrics().topic_partial_busy.load(Ordering::Relaxed),
        1
    );

    let accepting_permits = starve_fanout_credit(&accepting_session);
    assert_eq!(
        source
            .tell_acked(
                Dest::Topic(topic),
                KIND_BROADCAST,
                Bytes::from_static(b"none"),
                deadline,
            )
            .await,
        Err(AckError::Busy)
    );
    assert_eq!(
        source.metrics().topic_partial_busy.load(Ordering::Relaxed),
        2
    );
    let metrics = source.render_metrics();
    assert!(
        metrics.contains("kxed_fabric_tell_busy_total{target=\"topic\"} 1"),
        "全部失败必须与 tell 一样计入 Busy"
    );
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"busy\"} 1"));

    drop((starved_permits, accepting_permits));
    source.shutdown().await;
    accepting.shutdown().await;
    starved.shutdown().await;
}

/// 整帧在扇出前被拒（如超出 wire 上限）时活 peer 全部漏收，broadcast 的本机部分已接纳，所以同样计一次部分投递。
#[tokio::test]
async fn counted_topic_fanout_rejected_before_fanout_counts_missed_peers() {
    let source = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    let topic = TopicId(Bytes::from_static(b"room"));
    let oversized = Bytes::from(vec![0u8; crate::fabric::types::MAX_PAYLOAD + 1]);
    assert_eq!(
        source.tell_topic_counted(topic.clone(), KIND_BROADCAST, [0; 16], oversized.clone()),
        Ok((0, None)),
        "没有活 peer 时不发帧，topic 没有远程成员按 Ok 返回"
    );
    assert_eq!(
        source.metrics().topic_partial_busy.load(Ordering::Relaxed),
        0,
        "没有活 peer 时没有人漏收"
    );
    assert!(
        source
            .render_metrics()
            .contains("kxed_fabric_tell_reject_total{reason=\"too_large\"} 0")
    );
    update_test_members(&source, &[live_peer(20, 1, ProcessCapabilities::ALL)]);
    assert_eq!(
        source.tell_topic_counted(topic, KIND_BROADCAST, [0; 16], oversized),
        Err(Reject::TooLarge)
    );
    assert_eq!(
        source.metrics().topic_partial_busy.load(Ordering::Relaxed),
        1
    );
    source.shutdown().await;
}

/// 成员视图里还在、session 已断的对端不是背压：全部失败要报出真实原因，否则断连期间 `reject{reason="peer_dead"}` 恒为 0，Busy 比告警反而被误触发。
#[tokio::test]
async fn topic_fanout_to_disconnected_peers_reports_peer_dead_not_busy() {
    let source = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    update_test_members(&source, &[live_peer(20, 1, ProcessCapabilities::ALL)]);
    let topic = TopicId(Bytes::from_static(b"room"));
    assert_eq!(
        source.tell(
            Dest::Topic(topic.clone()),
            KIND_BROADCAST,
            Bytes::from_static(b"gone")
        ),
        Err(Reject::PeerDead)
    );
    assert_eq!(
        source
            .tell_acked(
                Dest::Topic(topic),
                KIND_BROADCAST,
                Bytes::from_static(b"gone"),
                Duration::from_secs(1),
            )
            .await,
        Err(AckError::PeerDead)
    );
    let metrics = source.render_metrics();
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"peer_dead\"} 2"));
    assert!(metrics.contains("kxed_fabric_tell_busy_total{target=\"topic\"} 0"));
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"busy\"} 0"));
    assert_eq!(
        source.metrics().topic_partial_busy.load(Ordering::Relaxed),
        2
    );
    source.shutdown().await;
}
