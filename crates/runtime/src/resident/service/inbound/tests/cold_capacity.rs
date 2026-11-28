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
