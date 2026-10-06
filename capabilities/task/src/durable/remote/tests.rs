use super::*;
use crate::{IdempotencyKey, TaskAffinity, TaskId, TaskOrigin, REQUEST_ENVELOPE_OVERHEAD};
use kxed_core::audit::{Actor, MAX_ACTOR_ID_BYTES, MAX_ACTOR_TYPE_BYTES};

fn request() -> RemoteExecuteRequest {
    RemoteExecuteRequest {
        kind: u64::MAX,
        identity: "x".repeat(256),
        version: u32::MAX,
        task_id: TaskId::from_bytes([255; 16]),
        attempt: u32::MAX,
        origin: TaskOrigin::Cron(
            format!("{}:{}:{}", "f".repeat(32), i64::MAX, u32::MAX)
                .parse()
                .unwrap(),
        ),
        context_deadline_unix_millis: Some(u64::MAX),
        idempotency_key: Some(
            IdempotencyKey::new("x".repeat(crate::MAX_IDEMPOTENCY_KEY_BYTES)).unwrap(),
        ),
        result_limit: u32::MAX,
        payload: vec![255; MAX_REMOTE_ENCODED_BYTES - REQUEST_ENVELOPE_OVERHEAD].into(),
        affinity: Some(
            TaskAffinity::new(
                Box::leak(
                    "x".repeat(crate::MAX_AFFINITY_NAMESPACE_BYTES)
                        .into_boxed_str(),
                ),
                vec![b'x'; crate::MAX_AFFINITY_KEY_BYTES],
            )
            .unwrap(),
        ),
        actor: Some(
            Actor::new(
                "a".repeat(MAX_ACTOR_TYPE_BYTES),
                "x".repeat(MAX_ACTOR_ID_BYTES),
            )
            .unwrap(),
        ),
        attempt_deadline_unix_millis: Some(u64::MAX),
        trace: Some([255; kxed_core::trace::TRACE_CONTEXT_LEN]),
    }
}

fn lease(id: TaskId) -> TaskLease {
    TaskLease {
        id,
        incarnation: [255; 16],
        owner: [255; 16],
        generation: u64::MAX,
    }
}

#[test]
fn maximum_request_and_lease_fit_the_same_frame_as_the_declared_input() {
    let request = request();
    let token = lease(request.task_id);
    let wire = encode(&request, Some(token)).unwrap();
    assert_eq!(wire.len(), MAX_REMOTE_ENCODED_BYTES);
    let (decoded, received) = decode(&wire).unwrap();
    assert_eq!(received, Some(token));
    assert_eq!(decoded.payload, request.payload);
    assert_eq!(decoded.affinity, request.affinity);
    assert_eq!(decoded.origin, request.origin);
    assert_eq!(decoded.idempotency_key, request.idempotency_key);
    assert_eq!(decoded.actor, request.actor);
    assert_eq!(
        decoded.attempt_deadline_unix_millis,
        request.attempt_deadline_unix_millis
    );
    assert_eq!(decoded.trace, request.trace);
}

/// fuzz 发现：kind 0 用冗长 varint 写成首字节非 0 的无租约帧，重编码后首字节变 0，被当成 fenced 帧拒收。
#[test]
fn an_unfenced_frame_with_the_reserved_kind_zero_is_rejected() {
    let mut request = request();
    request.kind = 0;
    request.payload = Bytes::new();
    let canonical = encode(&request, None).unwrap();
    assert_eq!(canonical[0], 0);
    let mut padded = vec![0x80, 0x00];
    padded.extend_from_slice(&canonical[1..]);
    assert!(decode(&padded).is_err());
    assert!(decode(&canonical).is_err());
}

#[test]
fn a_stored_frame_cannot_be_downgraded_to_an_unfenced_request() {
    let mut request = request();
    request.payload = Bytes::new();
    let wire = encode(&request, Some(lease(request.task_id))).unwrap();
    if let Ok(old) = crate::codec::decode_optional_tail::<RemoteExecuteRequest>(&wire) {
        assert_eq!(old.kind, 0);
    }
    let mut invalid = wire.to_vec();
    invalid[1] = FENCED_FRAME_VERSION + 1;
    assert!(decode(&invalid).is_err());
    assert!(decode(&wire[..wire.len() - 1]).is_err());
    let mut invalid = wire.to_vec();
    invalid.push(0);
    assert!(decode(&invalid).is_err());
}

#[test]
fn a_version_one_stored_frame_decodes_without_an_actor() {
    let mut request = request();
    request.payload = Bytes::from_static(b"payload");
    let token = lease(request.task_id);
    let fields = (
        request.kind,
        &request.identity,
        request.version,
        request.task_id,
        request.attempt,
        &request.origin,
        request.context_deadline_unix_millis,
        &request.idempotency_key,
        request.result_limit,
        &request.payload,
        &request.affinity,
    );
    let wire = postcard::to_stdvec(&(0_u8, 1_u8, fields, token)).unwrap();
    let (decoded, received) = decode(&wire).unwrap();
    assert_eq!(received, Some(token));
    assert_eq!(decoded.actor, None);
    assert_eq!(decoded.payload, request.payload);
    assert_eq!(decoded.affinity, request.affinity);
    let mut trailing = wire;
    trailing.push(0);
    assert!(decode(&trailing).is_err());
}

/// 截掉帧尾的 `removed` 字节后换成旧版本号，模拟旧 coordinator 的 fenced 帧。
fn older_frame(request: &RemoteExecuteRequest, version: u8, removed: usize) -> Vec<u8> {
    let token = lease(request.task_id);
    let mut wire = encode(request, Some(token)).unwrap().to_vec();
    wire[1] = version;
    let lease_bytes = postcard::to_stdvec(&token).unwrap();
    wire.truncate(wire.len() - removed - lease_bytes.len());
    wire.extend_from_slice(&lease_bytes);
    wire
}

#[test]
fn a_version_two_stored_frame_decodes_without_an_attempt_deadline() {
    let mut request = request();
    request.payload = Bytes::from_static(b"payload");
    request.trace = None;
    let (decoded, received) = decode(&older_frame(&request, 2, 11 + 1)).unwrap();
    assert_eq!(received, Some(lease(request.task_id)));
    assert_eq!(decoded.actor, request.actor);
    assert_eq!(decoded.attempt_deadline_unix_millis, None);
}

#[test]
fn a_version_three_stored_frame_decodes_without_a_trace() {
    let mut request = request();
    request.payload = Bytes::from_static(b"payload");
    let removed = 1 + kxed_core::trace::TRACE_CONTEXT_LEN;
    let (decoded, received) = decode(&older_frame(&request, 3, removed)).unwrap();
    assert_eq!(received, Some(lease(request.task_id)));
    assert_eq!(
        decoded.attempt_deadline_unix_millis,
        request.attempt_deadline_unix_millis
    );
    assert_eq!(decoded.trace, None);
}

#[test]
fn the_actor_tail_keeps_its_wire_bytes() {
    let mut request = request();
    request.payload = Bytes::new();
    request.attempt_deadline_unix_millis = None;
    request.trace = None;
    let cases: [(Option<Actor>, &[u8]); 3] = [
        (
            Some(Actor::new("user", "7").unwrap()),
            &[1, 4, b'u', b's', b'e', b'r', 1, 1, b'7'],
        ),
        (
            Some(Actor::anonymous("user").unwrap()),
            &[1, 4, b'u', b's', b'e', b'r', 0],
        ),
        (None, &[0]),
    ];
    for (actor, tail) in cases {
        request.actor = actor.clone();
        let wire = encode(&request, None).unwrap();
        assert!(wire[..wire.len() - 2].ends_with(tail), "{actor:?}");
        assert_eq!(decode(&wire).unwrap().0.actor, actor);
    }
}

#[test]
fn an_unfenced_frame_rejects_a_truncated_or_invalid_actor() {
    let mut request = request();
    request.payload = Bytes::new();
    request.actor = None;
    request.attempt_deadline_unix_millis = None;
    request.trace = None;
    let wire = encode(&request, None).unwrap();
    let without_actor = &wire[..wire.len() - 3];
    assert_eq!(decode(without_actor).unwrap().0.actor, None);
    let tails: [&[u8]; 3] = [
        &[1],
        &[1, 5, b'a', b'd', b'm'],
        &[1, 5, b'A', b'd', b'm', b'i', b'n', 0],
    ];
    for tail in tails {
        let mut frame = without_actor.to_vec();
        frame.extend_from_slice(tail);
        assert!(decode(&frame).is_err(), "{tail:?}");
    }
}

fn arbitrary_request() -> impl proptest::strategy::Strategy<Value = RemoteExecuteRequest> {
    use proptest::prelude::*;
    let origin = prop_oneof![
        Just(TaskOrigin::Instance(crate::InstanceTrigger::Now)),
        any::<u32>().prop_map(|millis| TaskOrigin::Instance(crate::InstanceTrigger::at(
            std::time::UNIX_EPOCH + std::time::Duration::from_millis(u64::from(millis))
        ))),
        ("[0-9a-f]{32}", any::<i64>(), any::<u32>()).prop_map(|(schedule, at, sequence)| {
            TaskOrigin::Cron(format!("{schedule}:{at}:{sequence}").parse().unwrap())
        }),
    ];
    let identity = (
        "\\PC{1,32}",
        any::<u64>(),
        any::<u32>(),
        any::<[u8; 16]>(),
        any::<u32>(),
        origin,
    );
    let options = (
        proptest::option::of(any::<u64>()),
        proptest::option::of(
            "[A-Za-z0-9-]{1,32}".prop_map(|key| IdempotencyKey::new(key).unwrap()),
        ),
        any::<u32>(),
        proptest::collection::vec(any::<u8>(), 0..2048),
        proptest::option::of(
            "\\PC{1,8}".prop_map(|key| TaskAffinity::new("room", key.into_bytes()).unwrap()),
        ),
        proptest::option::of(
            ("[a-z]{1,8}", "[a-z0-9]{1,16}").prop_map(|(kind, id)| Actor::new(kind, id).unwrap()),
        ),
        proptest::option::of(any::<u64>()),
        proptest::option::of(any::<[u8; kxed_core::trace::TRACE_CONTEXT_LEN]>()),
    );
    (identity, options).prop_map(
        |(
            (identity, kind, version, task_id, attempt, origin),
            (
                context_deadline_unix_millis,
                idempotency_key,
                result_limit,
                payload,
                affinity,
                actor,
                attempt_deadline_unix_millis,
                trace,
            ),
        )| RemoteExecuteRequest {
            kind,
            identity,
            version,
            task_id: TaskId::from_bytes(task_id),
            attempt,
            origin,
            context_deadline_unix_millis,
            idempotency_key,
            result_limit,
            payload: payload.into(),
            affinity,
            actor,
            attempt_deadline_unix_millis,
            trace,
        },
    )
}

proptest::proptest! {
    #[test]
    fn requests_with_and_without_a_lease_reencode_to_the_same_frame(
        request in arbitrary_request(),
        fenced in proptest::prelude::any::<bool>(),
        incarnation in proptest::prelude::any::<[u8; 16]>(),
        generation in 1u64..,
    ) {
        let lease = fenced.then_some(TaskLease { id: request.task_id, incarnation, owner: incarnation, generation });
        let wire = encode(&request, lease).unwrap();
        let (decoded, received) = decode(&wire).unwrap();
        proptest::prop_assert_eq!(received, lease);
        proptest::prop_assert_eq!(encode(&decoded, received).unwrap(), wire);
    }

    #[test]
    fn arbitrary_frames_never_panic(
        prefix in proptest::sample::select(vec![&[][..], &[0, 1][..], &[0, 2][..], &[0, 3][..], &[0, FENCED_FRAME_VERSION][..]]),
        body in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..4096),
    ) {
        let mut wire = prefix.to_vec();
        wire.extend_from_slice(&body);
        let _ = decode(&wire);
    }
}
