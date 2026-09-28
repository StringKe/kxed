use crate::storage::{TaskStoreError, MAX_STORED_TASK_BYTES};
use crate::{IdempotencyKey, RetryPolicy, TaskAffinity, TaskMode, TaskOptions, TaskOrigin};
use bytes::Bytes;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

pub(crate) const MAX_ENVELOPE_OVERHEAD: usize = 128
    + crate::MAX_AFFINITY_NAMESPACE_BYTES
    + crate::MAX_AFFINITY_KEY_BYTES
    + crate::MAX_IDEMPOTENCY_KEY_BYTES;

/// 已开始的 attempt 因 owner 消失被接管时，允许在 `max_attempts` 之外再执行的次数。
pub(crate) const MAX_TAKEOVERS: u32 = 2;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Envelope {
    format: u8,
    pub mode: TaskMode,
    pub payload: Bytes,
    pub origin: TaskOrigin,
    pub deadline: Option<SystemTime>,
    pub retry: RetryPolicy,
    pub idempotency_key: Option<IdempotencyKey>,
    pub affinity: Option<TaskAffinity>,
    pub result_limit: usize,
    pub attempt: u32,
    pub started: bool,
}

impl Envelope {
    pub fn new(
        mode: TaskMode,
        payload: Bytes,
        origin: TaskOrigin,
        deadline: Option<SystemTime>,
        options: &TaskOptions,
    ) -> Self {
        Self {
            format: 2,
            mode,
            payload,
            origin,
            deadline,
            retry: options.retry(),
            idempotency_key: options.idempotency_key().cloned(),
            affinity: options.affinity().cloned(),
            result_limit: options.max_encoded_result_bytes(),
            attempt: 0,
            started: false,
        }
    }

    pub fn encode(&self) -> Result<Bytes, TaskStoreError> {
        crate::codec::encode_bounded(
            self,
            MAX_STORED_TASK_BYTES.min(self.payload.len() + MAX_ENVELOPE_OVERHEAD),
        )
        .map_err(|_| TaskStoreError::InvalidRecord)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, TaskStoreError> {
        if bytes.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::CorruptRecord);
        }
        let envelope: Self =
            postcard::from_bytes(bytes).map_err(|_| TaskStoreError::CorruptRecord)?;
        if envelope.format != 2 || envelope.attempt >= envelope.retry.max_attempts() + MAX_TAKEOVERS
        {
            return Err(TaskStoreError::CorruptRecord);
        }
        envelope
            .options()?
            .validate()
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        Ok(envelope)
    }

    pub fn options(&self) -> Result<TaskOptions, TaskStoreError> {
        let mut options = TaskOptions::new(self.result_limit)
            .map_err(|_| TaskStoreError::CorruptRecord)?
            .with_retry(self.retry);
        if let Some(key) = &self.idempotency_key {
            options = options.with_idempotency_key(key.clone());
        }
        if let Some(affinity) = &self.affinity {
            options = options.with_affinity(affinity.clone());
        }
        if let Some(deadline) = self.deadline {
            options = options.with_deadline(deadline);
        }
        Ok(options)
    }
}

pub(crate) fn unix_millis(time: SystemTime) -> Result<i64, TaskStoreError> {
    let duration = time
        .duration_since(UNIX_EPOCH)
        .map_err(|_| TaskStoreError::InvalidRecord)?;
    i64::try_from(duration.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)
}

pub(crate) fn due_instant(millis: i64) -> Result<Instant, TaskStoreError> {
    let duration =
        Duration::from_millis(u64::try_from(millis).map_err(|_| TaskStoreError::CorruptRecord)?);
    let system = UNIX_EPOCH
        .checked_add(duration)
        .ok_or(TaskStoreError::CorruptRecord)?;
    system_instant(system)
}

pub(crate) fn system_instant(time: SystemTime) -> Result<Instant, TaskStoreError> {
    Instant::now()
        .checked_add(time.duration_since(SystemTime::now()).unwrap_or_default())
        .ok_or(TaskStoreError::CorruptRecord)
}
