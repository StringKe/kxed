use super::*;
use crate::{IdempotencyKey, TaskAffinity, TaskId, TaskOrigin, REQUEST_ENVELOPE_OVERHEAD};
use kxed_core::audit::{Actor, MAX_ACTOR_ID_BYTES, MAX_ACTOR_TYPE_BYTES};

fn request() -> RemoteExecuteRequest {
    RemoteExecuteRequest {
        kind: u16::MAX,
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

#[test]
fn a_version_two_stored_frame_decodes_without_an_attempt_deadline() {
    let mut request = request();
    request.payload = Bytes::from_static(b"payload");
    let token = lease(request.task_id);
    let mut wire = encode(&request, Some(token)).unwrap().to_vec();
    wire[1] = 2;
    let lease_bytes = postcard::to_stdvec(&token).unwrap();
    let tail = 11 + lease_bytes.len();
    wire.truncate(wire.len() - tail);
    wire.extend_from_slice(&lease_bytes);
    let (decoded, received) = decode(&wire).unwrap();
    assert_eq!(received, Some(token));
    assert_eq!(decoded.actor, request.actor);
    assert_eq!(decoded.attempt_deadline_unix_millis, None);
}

#[test]
fn the_actor_tail_keeps_its_wire_bytes() {
    let mut request = request();
    request.payload = Bytes::new();
    request.attempt_deadline_unix_millis = None;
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
        assert!(wire[..wire.len() - 1].ends_with(tail), "{actor:?}");
        assert_eq!(decode(&wire).unwrap().0.actor, actor);
    }
}

#[test]
fn an_unfenced_frame_rejects_a_truncated_or_invalid_actor() {
    let mut request = request();
    request.payload = Bytes::new();
    request.actor = None;
    request.attempt_deadline_unix_millis = None;
    let wire = encode(&request, None).unwrap();
    let without_actor = &wire[..wire.len() - 2];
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
