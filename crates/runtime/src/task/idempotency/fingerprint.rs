use super::chain::followers_digest;
use crate::task::{RetryPolicy, TaskAffinity, TaskMode, TaskOptions, TaskOrigin};
use bytes::Bytes;
use std::time::SystemTime;

const PAYLOAD_DIGEST_DOMAIN: &str = "kxed.task.idempotency.payload.v1";
const ADMISSION_DIGEST_DOMAIN: &str = "kxed.task.storage.admission.v1";
const ADMISSION_CHAIN_DIGEST_DOMAIN: &str = "kxed.task.storage.admission.chain.v1";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Fingerprint {
    kind: u64,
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
    /// 不直接进入基础序列化字节，保证无后继任务与旧版本逐字节兼容；有后继链时经 `admission_digest` 纳入最终摘要。
    #[serde(skip)]
    chain_digest: Option<[u8; 32]>,
}

impl Fingerprint {
    pub fn from_parts(
        kind: u64,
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
            result_limit: options.result_limit(),
            linked: options.cancellation().is_some(),
            chain_digest: followers_digest(options.followers()),
        }
    }

    pub fn admission_digest(&self) -> Result<[u8; 32], postcard::Error> {
        let bytes = postcard::to_stdvec(self)?;
        let base = blake3::derive_key(ADMISSION_DIGEST_DOMAIN, &bytes);
        let Some(chain) = self.chain_digest else {
            return Ok(base);
        };
        let mut combined = [0u8; 64];
        combined[..32].copy_from_slice(&base);
        combined[32..].copy_from_slice(&chain);
        Ok(blake3::derive_key(ADMISSION_CHAIN_DIGEST_DOMAIN, &combined))
    }
}
