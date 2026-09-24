use super::*;

/// 扇出类应用帧必须给点对点控制面留地板：一次 topic/event 广播对每个活成员各占
/// 一条信用，耗尽 256 条后连 Presence 控制帧和 Resident 调用都会 Busy。
#[tokio::test]
async fn bulk_fanout_cannot_starve_point_to_point_credit() {
    for kind in [
        crate::types::KIND_BROADCAST,
        crate::types::KIND_BROADCAST_EVENT,
        crate::types::KIND_EVENT,
        crate::types::KIND_TASK_SETTLE,
    ] {
        assert_reserved_credit(kind);
    }
}

fn assert_reserved_credit(kind: u16) {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    // permit 必须一直持有：drop 会把信用还回去，边取边放永远走不到地板。
    let mut held = Vec::new();
    while let Ok(permit) = session.reserve_app(kind, 16) {
        held.push(permit);
        assert!(
            held.len() <= INITIAL_CREDIT as usize,
            "扇出必须在地板处停下"
        );
    }
    assert_eq!(held.len(), (INITIAL_CREDIT - BULK_CREDIT_FLOOR) as usize);
    assert!(
        session
            .reserve_app(crate::types::KIND_RESIDENT_CALL, 16)
            .is_ok(),
        "点对点调用仍然拿得到地板内的信用"
    );
    drop(held);
}
