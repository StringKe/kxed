//! `kxed::testing::TestApp` 的提交记录：准入成功后把 Task 名、已编码的输入与提交选项交给本进程装上的记录器。

use crate::task::storage::{Exclusive, Unique};
use crate::task::{TaskId, TaskOptions, TaskPriority};
use bytes::Bytes;
use serde::de::DeserializeOwned;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::SystemTime;

/// 一次准入成功的提交。队列是类型级常量 `TaskSpec::QUEUE`，不随提交变化，这里不记。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submitted {
    /// `TaskSpec::NAME`。
    pub name: &'static str,
    /// CBOR 编码的输入，用 [`decode_input`] 解回 Task 类型。
    pub input: Bytes,
    /// 提交未写 `.priority(..)` 时是声明的优先级。
    pub priority: TaskPriority,
    /// `.at(..)` 或 `.after(..)` 定下的执行时刻；立即执行的提交为 `None`。
    pub run_at: Option<SystemTime>,
    /// `.key(..)` 的幂等键。
    pub key: Option<String>,
    /// `.deadline(..)` 的绝对截止时刻；`.timeout(..)` 是相对时限，不记在这里。
    pub deadline: Option<SystemTime>,
    /// `.exclusive(..)` 或声明的互斥键。
    pub exclusive: Option<Exclusive>,
    /// `.unique(..)`、`.unique_until_started(..)`、`.unique_until_finished(..)` 或声明的唯一键与阶段。
    pub unique: Option<Unique>,
}

impl Submitted {
    pub(crate) fn new(
        name: &'static str,
        input: &Bytes,
        options: &TaskOptions,
        run_at: Option<SystemTime>,
    ) -> Self {
        Self {
            name,
            input: input.clone(),
            priority: options.priority().unwrap_or_default(),
            run_at,
            key: options.idempotency_key().map(|key| key.as_str().to_owned()),
            deadline: options.deadline(),
            exclusive: options.exclusive().cloned(),
            unique: options.unique().cloned(),
        }
    }

    /// 按 Task 的编码规则解回 `T`，形状不符时返回 `None`。
    pub fn decode<T: DeserializeOwned>(&self) -> Option<T> {
        decode_input(&self.input)
    }
}

pub type SubmissionRecorder = Arc<dyn Fn(&Submitted) + Send + Sync>;

static RECORDER: RwLock<Option<SubmissionRecorder>> = RwLock::new(None);

/// `.within(..)` 的提交写在调用方事务里，本进程看不到提交还是回滚：先挂在这里，领取到这条记录说明事务已提交。
static WITHIN: Mutex<Vec<(TaskId, Submitted)>> = Mutex::new(Vec::new());

/// 装上本进程的记录器，`None` 卸下；同一时刻只有一个，后装的替换先装的。
pub fn record_submissions(recorder: Option<SubmissionRecorder>) {
    *RECORDER.write().unwrap_or_else(PoisonError::into_inner) = recorder;
    within().clear();
}

/// 把记录到的输入按 Task 的编码规则解回 `T`，形状不符时返回 `None`。
pub fn decode_input<T: DeserializeOwned>(payload: &[u8]) -> Option<T> {
    crate::task::codec::decode_payload(payload).ok()
}

pub(crate) fn submitted(submission: &Submitted) {
    if let Some(recorder) = recorder() {
        recorder(submission);
    }
}

#[cfg(feature = "task-sql")]
pub(crate) fn submitted_within(id: TaskId, submission: Submitted) {
    if recorder().is_some() {
        within().push((id, submission));
    }
}

/// 回滚的提交永远领取不到，留在挂起表里直到下一次装卸记录器。
pub(crate) fn claimed(id: TaskId) {
    let committed = {
        let mut entries = within();
        let index = entries.iter().position(|(pending, _)| *pending == id);
        index.map(|index| entries.swap_remove(index))
    };
    if let Some((_, submission)) = committed {
        submitted(&submission);
    }
}

fn recorder() -> Option<SubmissionRecorder> {
    RECORDER
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn within() -> std::sync::MutexGuard<'static, Vec<(TaskId, Submitted)>> {
    WITHIN.lock().unwrap_or_else(PoisonError::into_inner)
}
