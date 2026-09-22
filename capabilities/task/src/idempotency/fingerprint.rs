use crate::{RetryPolicy, TaskAffinity, TaskMode, TaskOptions, TaskOrigin};
use bytes::Bytes;
use std::time::SystemTime;

const PAYLOAD_DIGEST_DOMAIN: &str = "kxed.task.idempotency.payload.v1";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Fingerprint {
    kind: u16,
    version: u32,
    mode: TaskMode,
    payload_digest: [u8; 32],
    origin: TaskOrigin,
    deadline: Option<SystemTime>,
    timeout: Option<std::time::Duration>,
    retry: RetryPolicy,
    affinity: Option<TaskAffinity>,
    result_limit: usize,
    linked: bool,
}

impl Fingerprint {
    pub fn from_parts(
        kind: u16,
        version: u32,
        mode: TaskMode,
        payload: &Bytes,
        origin: TaskOrigin,
        options: &TaskOptions,
    ) -> Self {
        Self {
            kind,
            version,
            mode,
            payload_digest: blake3::derive_key(PAYLOAD_DIGEST_DOMAIN, payload),
            origin,
            deadline: options.deadline(),
            timeout: options.timeout(),
            retry: options.retry(),
            affinity: options.affinity().cloned(),
            result_limit: options.max_encoded_result_bytes(),
            linked: options.cancellation().is_some(),
        }
    }
}
