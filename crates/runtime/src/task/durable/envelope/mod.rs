use crate::task::storage::{TaskCheckpoint, TaskStoreError, MAX_STORED_TASK_BYTES};
use crate::task::{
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
    + crate::task::MAX_AFFINITY_NAMESPACE_BYTES
    + crate::task::MAX_AFFINITY_KEY_BYTES
    + crate::task::MAX_IDEMPOTENCY_KEY_BYTES
    + MAX_REQUEST_ID_BYTES;

/// 记进信封的提交方 request id 上限，与 HTTP 入站 `x-request-id` 的上限一致；更长的不记。
pub(crate) const MAX_REQUEST_ID_BYTES: usize = 128;

/// 已开始的 attempt 因 owner 消失被接管时，允许在 `max_attempts` 之外再执行的次数。
pub(crate) const MAX_TAKEOVERS: u32 = 2;

/// 信封格式受支持但无法按本地声明解释的记录在达到该领取次数时结算为失败；未达上限时保留租约至自然到期。
pub(crate) const MAX_UNEXPLAINED_CLAIMS: u32 = 5;

/// 同一 attempt 因目标停机或不可达连续交还的上限（退避倍增合计约 255 个存储重试间隔）；超出上限后交由 `RetryPolicy` 处置。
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

/// 执行信封当前最高格式号（记录输入首字节）。读取支持格式 5、格式 6 与格式 7；未携带业务检查点进度时按格式 6 编码写出，携带检查点进度时按格式 7 编码写出。
pub const ENVELOPE_FORMAT: u8 = 7;

/// 当前支持的执行信封格式集合，供 `foreign_format` 与 `task list --foreign-format` 判定。
pub(crate) const READABLE_ENVELOPE_FORMATS: &[u8] = &[
    RETRY_TABLE_FREE_ENVELOPE_FORMAT,
    PREVIOUS_ENVELOPE_FORMAT,
    ENVELOPE_FORMAT,
];

/// 读取输入首字节识别不在 `READABLE_ENVELOPE_FORMATS` 内的外部信封格式号。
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

    /// 未携带业务检查点进度时按格式 6 编码写出，携带检查点进度时按格式 7 编码写出。
    pub fn encode(&self) -> Result<Bytes, TaskStoreError> {
        let progress = self.progress.as_ref().map_or(0, Bytes::len);
        let bytes = self.payload.len() + self.followers.bytes() + progress + MAX_ENVELOPE_OVERHEAD;
        let limit = MAX_STORED_TASK_BYTES.min(bytes);
        let encoded = match self.progress {
            None => previous::encode(self, limit),
            Some(_) => crate::task::codec::encode_bounded(self, limit),
        };
        encoded.map_err(|_| TaskStoreError::InvalidRecord)
    }

    /// 按格式 6 编码执行信封，仅供测试与模糊测试构造格式 6 样本。
    #[cfg(any(test, feature = "fuzz"))]
    pub(crate) fn encode_previous(&self) -> Bytes {
        previous::encode(self, MAX_STORED_TASK_BYTES)
            .expect("a valid envelope fits the format 6 encoding")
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

    /// 按首字节格式号分派解码格式 5、格式 6 或格式 7 执行信封；其余格式返回 `CorruptRecord`（运行时先经 `foreign_format` 分流）。
    pub fn decode(bytes: &[u8]) -> Result<Self, TaskStoreError> {
        if bytes.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::CorruptRecord);
        }
        let corrupt = |_| TaskStoreError::CorruptRecord;
        let envelope: Self = match bytes.first() {
            Some(&ENVELOPE_FORMAT) => crate::task::codec::decode_bounded(bytes).map_err(corrupt)?,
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
                .is_some_and(|progress| progress.len() > crate::task::MAX_TASK_INPUT_BYTES)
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
    // 记录的 due 按应用时间写：与应用时钟比较，`TestClock` 前移后已到期的记录不会在进程内再等一遍。
    Instant::now()
        .checked_add(
            system
                .duration_since(kxed_core::clock::now())
                .unwrap_or_default(),
        )
        .ok_or(TaskStoreError::CorruptRecord)
}

pub(crate) fn system_instant(time: SystemTime) -> Result<Instant, TaskStoreError> {
    Instant::now()
        .checked_add(time.duration_since(SystemTime::now()).unwrap_or_default())
        .ok_or(TaskStoreError::CorruptRecord)
}
