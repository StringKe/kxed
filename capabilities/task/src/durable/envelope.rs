use crate::storage::{TaskCheckpoint, TaskStoreError, MAX_STORED_TASK_BYTES};
use crate::{
    IdempotencyKey, RetryPolicy, TaskAffinity, TaskMode, TaskOptions, TaskOrigin, TaskStatus,
};
use bytes::Bytes;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

pub(crate) const MAX_ENVELOPE_OVERHEAD: usize = 128
    + crate::MAX_AFFINITY_NAMESPACE_BYTES
    + crate::MAX_AFFINITY_KEY_BYTES
    + crate::MAX_IDEMPOTENCY_KEY_BYTES;

/// 已开始的 attempt 因 owner 消失被接管时，允许在 `max_attempts` 之外再执行的次数。
pub(crate) const MAX_TAKEOVERS: u32 = 2;

/// 已领到租约却无法解释的记录在第几次领取时结算为失败；之前每次保留租约到期，留给可能更新的版本。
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
    /// 尾部追加字段：旧进程解码时忽略它，旧记录缺它时按 0 补齐。
    pub handoffs: u8,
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
            result_limit: options.result_limit(),
            attempt: 0,
            started: false,
            handoffs: 0,
        }
    }

    pub fn encode(&self) -> Result<Bytes, TaskStoreError> {
        crate::codec::encode_bounded(
            self,
            MAX_STORED_TASK_BYTES.min(self.payload.len() + MAX_ENVELOPE_OVERHEAD),
        )
        .map_err(|_| TaskStoreError::InvalidRecord)
    }

    pub fn checkpoint(
        &self,
        due: SystemTime,
        status: TaskStatus,
        sequence: u64,
    ) -> Result<TaskCheckpoint, TaskStoreError> {
        Ok(TaskCheckpoint {
            input: self.encode()?,
            due_unix_millis: unix_millis(due)?,
            status,
            attempt: self.attempt,
            sequence,
        })
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, TaskStoreError> {
        if bytes.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::CorruptRecord);
        }
        let envelope: Self =
            crate::codec::decode_optional_tail(bytes).map_err(|_| TaskStoreError::CorruptRecord)?;
        // 此时 retry 还没经过 validate，损坏记录里的 max_attempts 可能接近 u32::MAX。
        if envelope.format != 2
            || envelope.attempt >= envelope.retry.max_attempts().saturating_add(MAX_TAKEOVERS)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_written_before_the_handoff_count_decode_with_zero_handoffs() {
        let mut envelope = Envelope::new(
            TaskMode::Normal,
            Bytes::from_static(b"payload"),
            TaskOrigin::Instance(crate::InstanceTrigger::Now),
            None,
            &TaskOptions::default().with_max_result(1024),
        );
        envelope.handoffs = MAX_HANDOFFS;
        let current = envelope.encode().unwrap();
        assert_eq!(current.last(), Some(&MAX_HANDOFFS));
        assert_eq!(Envelope::decode(&current).unwrap().handoffs, MAX_HANDOFFS);
        let before = Envelope::decode(&current[..current.len() - 1]).unwrap();
        assert_eq!(before.handoffs, 0);
        assert_eq!(before.payload, envelope.payload);
    }

    #[test]
    fn a_record_with_max_attempts_near_the_integer_limit_is_corrupt_not_a_panic() {
        let record = [
            0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x0f, 0x0d, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x26, 0x0d, 0x00,
        ];
        assert!(matches!(
            Envelope::decode(&record),
            Err(TaskStoreError::CorruptRecord)
        ));
    }

    proptest::proptest! {
        #[test]
        fn stored_envelopes_reencode_to_the_same_record(
            mode in proptest::sample::select(vec![TaskMode::Normal, TaskMode::Map, TaskMode::MapReduce]),
            payload in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048),
            deadline_millis in proptest::option::of(proptest::prelude::any::<u32>()),
            result_limit in crate::MIN_ENCODED_RESULT_BYTES..65_536,
            key in proptest::option::of("[A-Za-z0-9-]{1,32}"),
            attempt in 0..MAX_TAKEOVERS,
            handoffs in 0..=MAX_HANDOFFS,
        ) {
            let mut options = TaskOptions::default().with_max_result(result_limit);
            if let Some(key) = key {
                options = options.with_idempotency_key(IdempotencyKey::new(key).unwrap());
            }
            let deadline = deadline_millis.map(|millis| UNIX_EPOCH + Duration::from_millis(u64::from(millis)));
            let mut envelope = Envelope::new(mode, Bytes::from(payload), TaskOrigin::Instance(crate::InstanceTrigger::Now), deadline, &options);
            envelope.attempt = attempt;
            envelope.handoffs = handoffs;
            let record = envelope.encode().unwrap();
            proptest::prop_assert_eq!(Envelope::decode(&record).unwrap().encode().unwrap(), record);
        }

        #[test]
        fn arbitrary_records_never_panic(record in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..4096)) {
            let _ = Envelope::decode(&record);
        }
    }
}
