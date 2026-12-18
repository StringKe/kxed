use super::*;

/// 容量已满的冷 key 不发起接管握手：握手要向全部前任扇出，最终仍是 `Busy`，白白放大对端压力。
#[tokio::test]
async fn a_cold_key_over_capacity_is_busy_before_any_handshake_starts() {
    let local = NodeId(1);
    let settings = ResidentSettings {
        capacity_id_bytes: 4,
        ..release_settings(Duration::from_millis(100))
    };
    let (service, placement) =
        ResidentService::for_gated_test(settings, AppState::default(), local);
    let service = Arc::new(service);
    placement.publish_single(local, local);

    let call_bytes =
        crate::resident::wire::encode_bounded(&Unit, Fast::MAX_ENCODED_CALL_BYTES).unwrap();
    let reply = accept_call::<Fast>(
        &service,
        ResidentId::new("room-cold").unwrap(),
        call_bytes,
        Fast::MAX_ENCODED_REPLY_BYTES as u32,
        PATIENT,
    )
    .await;

    assert_eq!(reply, ResidentCallReply::Busy);
    assert_eq!(service.metrics_snapshot().activate_reject_capacity, 1);
}

#[tokio::test]
async fn exhausted_fences_release_cold_activation_and_claim_budgets() {
    use crate::resident::table::{ClaimAdmission, ClaimStamp, ResidentKey};

    let local = NodeId(1);
    let settings = ResidentSettings {
        capacity_instances: 1,
        capacity_id_bytes: 1,
        ..release_settings(Duration::from_millis(100))
    };
    let (service, placement) =
        ResidentService::for_gated_test(settings, AppState::default(), local);
    placement.publish_single(local, local);
    let last = u64::from(u32::MAX);
    assert!(service.fence().observe_at(u64::MAX - 1, last));
    assert_eq!(service.fence().next_at(last), Some(u64::MAX));
    let stamp = ClaimStamp {
        epoch: service.placement_epoch(),
        lease_generation: placement.lease_generation(),
    };
    let table = service.table();
    for name in ["a", "a", "b"] {
        let key = ResidentKey {
            kind: Fast::KEY,
            id: ResidentId::new(name).unwrap(),
        };
        let now = tokio::time::Instant::now();
        let ClaimAdmission::Started(round) = table.claim_begin(&key, stamp, now, PATIENT) else {
            panic!("前一轮失败的激活仍占用接管名额");
        };
        table.claim_mark_cleared(&key, round, stamp, now + PATIENT);
        assert!(matches!(
            service.route::<Fast>(&key.id, 1),
            Err(RouteError::Resident(ResidentError::Unavailable))
        ));
        assert!(service.find::<Fast>(&key.id).is_none());
    }
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.instances, 0);
    assert_eq!(metrics.mailbox_bytes, 0);
    assert_eq!(metrics.activate_reject_capacity, 0);
    assert_eq!(metrics.activate_reject_degraded, 3);
}
