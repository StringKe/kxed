use crate::storage::{TaskCheckpoint, TaskStoreError, MAX_STORED_TASK_BYTES};
use crate::{
    IdempotencyKey, RetryPolicy, TaskAffinity, TaskMode, TaskOptions, TaskOrigin, TaskStatus,
};
use bytes::Bytes;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

mod previous;
#[cfg(test)]
mod tests;

pub(crate) use previous::{PREVIOUS_ENVELOPE_FORMAT, RETRY_TABLE_FREE_ENVELOPE_FORMAT};

/// 退避表至多 16 项，每项是 postcard 的秒与纳秒两个 varint，至多 15 字节，另加 1 字节项数。
const MAX_RETRY_STEPS_BYTES: usize = 1 + 16 * 15;

pub(crate) const MAX_ENVELOPE_OVERHEAD: usize = 128
    + MAX_RETRY_STEPS_BYTES
    + crate::MAX_AFFINITY_NAMESPACE_BYTES
    + crate::MAX_AFFINITY_KEY_BYTES
    + crate::MAX_IDEMPOTENCY_KEY_BYTES
    + MAX_REQUEST_ID_BYTES;

/// 记进信封的提交方 request id 上限，与 HTTP 入站 `x-request-id` 的上限一致；更长的不记。
pub(crate) const MAX_REQUEST_ID_BYTES: usize = 128;

/// 已开始的 attempt 因 owner 消失被接管时，允许在 `max_attempts` 之外再执行的次数。
pub(crate) const MAX_TAKEOVERS: u32 = 2;

/// 格式号相同却无法解释的记录在第几次领取时结算为失败；之前每次保留租约到期，留给声明可能更新的版本。
pub(crate) const MAX_UNEXPLAINED_CLAIMS: u32 = 5;

/// 同一 attempt 因目标停机或不可达连续交还的上限，延后倍增时合计约 255 个存储重试间隔，覆盖滚动重启窗口；
/// 再次不可达时按确定未执行（被打断的按结果未知）交给 `RetryPolicy`。
pub(crate) const MAX_HANDOFFS: u8 = 8;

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
    pub handoffs: u8,
    pub followers: super::followers::Followers,
    /// 在请求里提交时那次请求的 request id，执行 span 带上它，Task 日志据此关联到发起请求。
    pub request_id: Option<String>,
    /// `TaskCtx::checkpoint` 写下的业务进度，重试与接管后的 attempt 读回。
    pub progress: Option<Bytes>,
}

/// runtime 执行信封的最高格式，是记录输入的第一个字节。本版本读得懂前两个格式，没有业务进度的记录仍写前一个格式；
/// 前一个版本读不懂本格式，写过检查点的记录在混跑期间只有新版本执行。
pub const ENVELOPE_FORMAT: u8 = 7;

/// 本版本读得懂的信封格式，`foreign_format` 与 `task list --foreign-format` 按它判断。
pub(crate) const READABLE_ENVELOPE_FORMATS: &[u8] = &[
    RETRY_TABLE_FREE_ENVELOPE_FORMAT,
    PREVIOUS_ENVELOPE_FORMAT,
    ENVELOPE_FORMAT,
];

/// postcard 把 `format` 原样写成首字节，不解码就能认出另一版本 binary 写入、本版本读不懂的记录。
pub(crate) fn foreign_format(bytes: &[u8]) -> Option<u8> {
    bytes
        .first()
        .copied()
        .filter(|format| !READABLE_ENVELOPE_FORMATS.contains(format))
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
            format: ENVELOPE_FORMAT,
            mode,
            payload,
            origin,
            deadline,
            retry: options.retry(),
            idempotency_key: options.idempotency_key().cloned(),
            affinity: options.affinity().cloned(),
            result_limit: options.result_limit(),
            attempt: 0,
            started: false,
            handoffs: 0,
            followers: options.followers().clone(),
            request_id: kxed_core::audit::current_request_id()
                .filter(|id| id.len() <= MAX_REQUEST_ID_BYTES),
            progress: None,
        }
    }

    /// 没有业务进度的记录仍写前一个格式，上一版 binary 照常读得懂；写过检查点的记录才写本格式。
    pub fn encode(&self) -> Result<Bytes, TaskStoreError> {
        let progress = self.progress.as_ref().map_or(0, Bytes::len);
        let bytes = self.payload.len() + self.followers.bytes() + progress + MAX_ENVELOPE_OVERHEAD;
        let limit = MAX_STORED_TASK_BYTES.min(bytes);
        let encoded = match self.progress {
            None => previous::encode(self, limit),
            Some(_) => crate::codec::encode_bounded(self, limit),
        };
        encoded.map_err(|_| TaskStoreError::InvalidRecord)
    }

    /// 前一个格式的编码，只供测试与 fuzz 种子构造升级前写入的记录。
    #[cfg(any(test, feature = "fuzz"))]
    pub(crate) fn encode_previous(&self) -> Bytes {
        previous::encode(self, MAX_STORED_TASK_BYTES)
            .expect("a valid envelope fits the previous format")
    }

    pub fn checkpoint(
        &self,
        due: SystemTime,
        status: TaskStatus,
        sequence: u64,
    ) -> Result<TaskCheckpoint, TaskStoreError> {
        Ok(TaskCheckpoint {
            input: self.encode()?,
            due_unix_ms: unix_ms(due)?,
            status,
            attempt: self.attempt,
            sequence,
        })
    }

    /// 按首字节的格式号分派：本格式与前两个格式读出，其余格式按损坏处理（运行时先经 `foreign_format` 分流）。
    pub fn decode(bytes: &[u8]) -> Result<Self, TaskStoreError> {
        if bytes.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::CorruptRecord);
        }
        let corrupt = |_| TaskStoreError::CorruptRecord;
        let envelope: Self = match bytes.first() {
            Some(&ENVELOPE_FORMAT) => crate::codec::decode_bounded(bytes).map_err(corrupt)?,
            Some(&PREVIOUS_ENVELOPE_FORMAT | &RETRY_TABLE_FREE_ENVELOPE_FORMAT) => {
                previous::decode(bytes).ok_or(TaskStoreError::CorruptRecord)?
            }
            _ => return Err(TaskStoreError::CorruptRecord),
        };
        // 此时 retry 还没经过 validate，损坏记录里的 max_attempts 可能接近 u32::MAX。
        if envelope.format != ENVELOPE_FORMAT
            || envelope.attempt >= envelope.retry.max_attempts().saturating_add(MAX_TAKEOVERS)
            || envelope
                .request_id
                .as_ref()
                .is_some_and(|id| id.len() > MAX_REQUEST_ID_BYTES)
            || envelope
                .progress
                .as_ref()
                .is_some_and(|progress| progress.len() > crate::MAX_TASK_INPUT_BYTES)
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
        let options = TaskOptions::default().with_max_result(self.result_limit);
        options
            .validate()
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        let mut options = options.with_retry(self.retry);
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

pub(crate) fn unix_ms(time: SystemTime) -> Result<i64, TaskStoreError> {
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
