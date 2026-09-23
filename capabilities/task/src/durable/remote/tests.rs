use super::*;
use crate::{IdempotencyKey, TaskAffinity, TaskId, TaskOrigin, REQUEST_ENVELOPE_OVERHEAD};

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
        affinity: Some(TaskAffinity::new("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", vec![b'x'; 256]).unwrap()),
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
    invalid[1] = 2;
    assert!(decode(&invalid).is_err());
    assert!(decode(&wire[..wire.len() - 1]).is_err());
    let mut invalid = wire.to_vec();
    invalid.push(0);
    assert!(decode(&invalid).is_err());
}
