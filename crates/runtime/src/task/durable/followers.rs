use super::envelope::{Envelope, unix_ms};
use super::signals::Signals;
use crate::task::codec::encode_payload;
use crate::task::storage::{
    Exclusive, ExclusivePolicy, MAX_STORED_TASK_BYTES, MAX_UNIQUE_PERIOD, StoredTaskType,
    TaskAdmission, TaskStoreError, UniqueKey,
};
use crate::task::{
    TaskId, TaskMode, TaskOptions, TaskOrigin, TaskPriority, TaskStatus, UniquePolicy,
};
use bytes::Bytes;
use kxed_core::TraceContext;
use kxed_core::audit::Actor;
use std::time::Duration;

/// 一条后继在信封里除接纳记录本身之外的编码开销上限：声明名之外的定长字段、互斥键与唯一键策略。
const FOLLOWER_OVERHEAD: usize = 320;

/// 后继记录落盘携带的唯一键策略；前一环结算时原样还原为 `UniqueKey`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct StoredUnique {
    digest: [u8; 32],
    until_started: bool,
    period_ms: Option<u64>,
    replace_ms: Option<u64>,
}

impl StoredUnique {
    fn from_key(key: UniqueKey) -> Self {
        let millis = |duration: Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        Self {
            digest: key.digest,
            until_started: key.policy == UniquePolicy::UntilStarted,
            period_ms: key.period.map(millis),
            replace_ms: key.replace.map(millis),
        }
    }

    fn into_key(self) -> Result<UniqueKey, TaskStoreError> {
        let period = self
            .period_ms
            .map(|millis| {
                let duration = Duration::from_millis(millis);
                if duration.is_zero() || duration > MAX_UNIQUE_PERIOD {
                    return Err(TaskStoreError::CorruptRecord);
                }
                Ok(duration)
            })
            .transpose()?;
        let replace = self.replace_ms.map(Duration::from_millis);
        Ok(UniqueKey {
            digest: self.digest,
            policy: if self.until_started {
                UniquePolicy::UntilStarted
            } else {
                UniquePolicy::UntilFinished
            },
            period,
            replace,
        })
    }
}

/// 提交时就编好的后继记录，随前一环的信封持久化；前一环结算时与终态在同一次存储写入里接纳。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Follower {
    mode: TaskMode,
    kind: u64,
    name: String,
    version: u32,
    input: Bytes,
    fingerprint: [u8; 32],
    priority: TaskPriority,
    exclusive: Option<(String, bool)>,
    unique: Option<StoredUnique>,
}

/// `.then` 在 `Succeeded` 时接纳，`.catch` 在 `Failed` 或进入死信时接纳；其余终态都不接纳。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Followers {
    pub then: Vec<Follower>,
    pub catch: Vec<Follower>,
}

/// failed 钩子记录的载荷：父记录的业务输入与它最终失败的结果。
#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct HookInput {
    pub task: Bytes,
    pub result: Bytes,
}

impl Follower {
    pub(crate) fn new(mode: TaskMode, admission: TaskAdmission) -> Self {
        Self {
            mode,
            kind: admission.task_type.kind,
            name: admission.task_type.name,
            version: admission.task_type.version,
            input: admission.input,
            fingerprint: admission.fingerprint,
            priority: admission.priority,
            exclusive: admission
                .exclusive
                .map(|exclusive| (exclusive.key().to_owned(), exclusive.skips())),
            unique: admission.unique.map(StoredUnique::from_key),
        }
    }

    fn bytes(&self) -> usize {
        self.input.len() + self.name.len() + FOLLOWER_OVERHEAD
    }

    fn admission(
        &self,
        actor: &Actor,
        trace: Option<TraceContext>,
    ) -> Result<TaskAdmission, TaskStoreError> {
        let exclusive = match &self.exclusive {
            Some((key, skip)) => {
                let policy = if *skip {
                    ExclusivePolicy::Skip
                } else {
                    ExclusivePolicy::Queue
                };
                Some(
                    Exclusive::new(key.clone(), policy)
                        .map_err(|_| TaskStoreError::CorruptRecord)?,
                )
            }
            None => None,
        };
        Ok(TaskAdmission {
            id: crate::task::service::next_id(),
            task_type: StoredTaskType {
                kind: self.kind,
                name: self.name.clone(),
                version: self.version,
            },
            input: self.input.clone(),
            due_unix_ms: unix_ms(super::clock::due_now())?,
            scheduled: false,
            idempotency: None,
            fingerprint: self.fingerprint,
            actor: actor.clone(),
            priority: self.priority,
            trace,
            exclusive,
            unique: self.unique.map(StoredUnique::into_key).transpose()?,
        })
    }
}

impl Followers {
    pub(crate) fn is_empty(&self) -> bool {
        self.then.is_empty() && self.catch.is_empty()
    }

    /// 信封编码上限按它累加：嵌套的下一环已经编在每条后继的 `input` 里。
    pub(crate) fn bytes(&self) -> usize {
        self.then
            .iter()
            .chain(&self.catch)
            .map(Follower::bytes)
            .sum()
    }
}

/// 声明了 `failed` 的 Normal Task 最终失败时接纳的钩子记录：同一声明，来源是 `TaskOrigin::Failed(父 id)`。
pub(crate) struct Hook {
    pub parent: TaskId,
    pub task_type: StoredTaskType,
    pub payload: Bytes,
    pub priority: TaskPriority,
}

impl Hook {
    fn admission(
        &self,
        result: &Bytes,
        actor: &Actor,
        trace: Option<TraceContext>,
    ) -> Result<TaskAdmission, TaskStoreError> {
        let input = HookInput {
            task: self.payload.clone(),
            result: result.clone(),
        };
        let payload = encode_payload(&input, MAX_STORED_TASK_BYTES)
            .map_err(|_| TaskStoreError::InvalidRecord)?;
        let origin = TaskOrigin::Failed(self.parent);
        let options = TaskOptions::default();
        let envelope = Envelope::new(TaskMode::Normal, payload, origin, None, &options);
        Ok(TaskAdmission {
            id: crate::task::service::next_id(),
            task_type: self.task_type.clone(),
            input: envelope.encode()?,
            due_unix_ms: unix_ms(super::clock::due_now())?,
            scheduled: false,
            idempotency: None,
            fingerprint: blake3::derive_key(
                "kxed.task.storage.failed-hook.v1",
                self.parent.to_string().as_bytes(),
            ),
            actor: actor.clone(),
            priority: self.priority,
            trace,
            exclusive: None,
            unique: None,
        })
    }
}

/// 一条记录结算时随终态接纳的全部后继，在领取时从信封与声明算好。
pub(crate) struct Successors {
    followers: Followers,
    hook: Option<Hook>,
    actor: Actor,
    trace: Option<TraceContext>,
}

/// 赢得结算后要唤醒的领取通道，与交给 `finish_with` 的记录一一对应。
pub(crate) struct Admitted {
    pub admissions: Vec<TaskAdmission>,
    modes: Vec<TaskMode>,
}

impl Admitted {
    pub(crate) fn wake(&self, signals: &Signals) {
        for mode in &self.modes {
            signals.admitted(*mode);
        }
    }
}

impl Successors {
    pub(crate) fn new(
        followers: Followers,
        hook: Option<Hook>,
        actor: Actor,
        trace: Option<TraceContext>,
    ) -> Self {
        Self {
            followers,
            hook,
            actor,
            trace,
        }
    }

    /// `status` 是写成 `Dead` 之前的结局。编不出的后继记一条 error 后跳过，不能让它卡住父记录的结算。
    pub(crate) fn admissions(
        &self,
        parent: TaskId,
        status: TaskStatus,
        result: &Bytes,
    ) -> Admitted {
        let mut admitted = Admitted {
            admissions: Vec::new(),
            modes: Vec::new(),
        };
        let followers = match status {
            TaskStatus::Succeeded => &self.followers.then,
            TaskStatus::Failed => &self.followers.catch,
            _ => return admitted,
        };
        let hook = self.hook.as_ref().filter(|_| status == TaskStatus::Failed);
        let built = followers
            .iter()
            .map(|follower| (follower.mode, follower.admission(&self.actor, self.trace)))
            .chain(hook.map(|hook| {
                let admission = hook.admission(result, &self.actor, self.trace);
                (TaskMode::Normal, admission)
            }));
        for (mode, admission) in built {
            match admission {
                Ok(admission) => {
                    admitted.admissions.push(admission);
                    admitted.modes.push(mode);
                }
                Err(error) => {
                    tracing::error!(task_id = %parent, %error, "a .then, .catch or failed follower could not be encoded and is skipped");
                }
            }
        }
        admitted
    }
}
