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
}

/// runtime 执行信封的格式，是记录输入的第一个字节；新旧值不同的两个 binary 不能混跑，须整批替换。
pub const ENVELOPE_FORMAT: u8 = 5;

/// postcard 把 `format` 原样写成首字节，不解码就能认出另一版本 binary 写入、本版本读不懂的记录。
pub(crate) fn foreign_format(bytes: &[u8]) -> Option<u8> {
    bytes
        .first()
        .copied()
        .filter(|format| *format != ENVELOPE_FORMAT)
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
        }
    }

    pub fn encode(&self) -> Result<Bytes, TaskStoreError> {
        let bytes = self.payload.len() + self.followers.bytes() + MAX_ENVELOPE_OVERHEAD;
        crate::codec::encode_bounded(self, MAX_STORED_TASK_BYTES.min(bytes))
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
            crate::codec::decode_bounded(bytes).map_err(|_| TaskStoreError::CorruptRecord)?;
        // 此时 retry 还没经过 validate，损坏记录里的 max_attempts 可能接近 u32::MAX。
        if envelope.format != ENVELOPE_FORMAT
            || envelope.attempt >= envelope.retry.max_attempts().saturating_add(MAX_TAKEOVERS)
            || envelope
                .request_id
                .as_ref()
                .is_some_and(|id| id.len() > MAX_REQUEST_ID_BYTES)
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
    fn a_truncated_or_older_format_record_is_corrupt() {
        let mut envelope = Envelope::new(
            TaskMode::Normal,
            Bytes::from_static(b"payload"),
            TaskOrigin::Instance(crate::InstanceTrigger::Now),
            None,
            &TaskOptions::default().with_max_result(1024),
        );
        envelope.handoffs = MAX_HANDOFFS;
        let current = envelope.encode().unwrap();
        assert_eq!(Envelope::decode(&current).unwrap().handoffs, MAX_HANDOFFS);
        assert!(Envelope::decode(&current[..current.len() - 1]).is_err());
        assert_eq!(foreign_format(&current), None);
        assert_eq!(foreign_format(&[]), None);
        let mut older = current.to_vec();
        older[0] = ENVELOPE_FORMAT - 1;
        assert!(Envelope::decode(&older).is_err());
        assert_eq!(foreign_format(&older), Some(ENVELOPE_FORMAT - 1));
        older[0] = ENVELOPE_FORMAT + 1;
        assert_eq!(foreign_format(&older), Some(ENVELOPE_FORMAT + 1));
    }

    /// 请求里提交的信封带上 request id 并随记录读回；请求外与超长的 id 不记。
    #[tokio::test]
    async fn the_submitting_request_id_survives_the_stored_envelope() {
        let build = || {
            let options = TaskOptions::default().with_max_result(1024);
            let origin = TaskOrigin::Instance(crate::InstanceTrigger::Now);
            let envelope = Envelope::new(TaskMode::Normal, Bytes::new(), origin, None, &options);
            Envelope::decode(&envelope.encode().unwrap())
                .unwrap()
                .request_id
        };
        let state = kxed_core::plugin::AppState::default;
        let request = kxed_core::RequestContext::new("req-42", state());
        let inside = kxed_core::audit::within_request(request, async { build() }).await;
        assert_eq!(inside.as_deref(), Some("req-42"));
        assert_eq!(build(), None);
        let long = kxed_core::RequestContext::new("r".repeat(MAX_REQUEST_ID_BYTES + 1), state());
        assert_eq!(
            kxed_core::audit::within_request(long, async { build() }).await,
            None
        );
    }

    /// 后继随信封持久化：检查点与重领后读回的信封仍带着同一条链，编码上限按后继字节放宽。
    #[test]
    fn followers_survive_the_stored_envelope() {
        use super::super::followers::{Follower, Followers};
        let origin = || TaskOrigin::Instance(crate::InstanceTrigger::Now);
        let options = TaskOptions::default().with_max_result(1024);
        let next = Envelope::new(
            TaskMode::Normal,
            Bytes::from(vec![7; 4096]),
            origin(),
            None,
            &options,
        );
        let admission = crate::storage::TaskAdmission {
            id: crate::service::next_id(),
            task_type: crate::storage::StoredTaskType {
                kind: 4_096,
                name: "envelope.next".into(),
                version: 1,
            },
            input: next.encode().unwrap(),
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
            fingerprint: [3; 32],
            actor: kxed_core::audit::Actor::system(),
            priority: crate::TaskPriority::High,
            trace: None,
            exclusive: None,
            unique: None,
        };
        let followers = Followers {
            then: vec![Follower::new(TaskMode::Normal, admission.clone())],
            catch: vec![Follower::new(TaskMode::Map, admission)],
        };
        let parent = Envelope::new(
            TaskMode::Normal,
            Bytes::from_static(b"payload"),
            origin(),
            None,
            &options.with_followers(followers.clone()),
        );
        let decoded = Envelope::decode(&parent.encode().unwrap()).unwrap();
        assert_eq!(decoded.followers, followers);
    }

    #[test]
    fn a_record_with_max_attempts_near_the_integer_limit_is_corrupt_not_a_panic() {
        let record = [
            ENVELOPE_FORMAT,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0xff,
            0xff,
            0xff,
            0xff,
            0x0f,
            0x0d,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0xff,
            0xff,
            0xff,
            0xff,
            0x26,
            0x0d,
            0x00,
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
