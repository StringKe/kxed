use super::TaskService;
use crate::durable::envelope::{unix_millis, Envelope};
use crate::storage::{
    DeadLetterCursor, DeadLetterScan, TaskAdmission, TaskStoreError, MAX_DEAD_LETTER_PAGE,
};
use crate::{TaskControlError, TaskFuture, TaskId, TaskMode, TaskStatus};
use std::time::{Duration, SystemTime};

/// 死信列表的一页请求；`identity` 为 `None` 时列出全部声明的死信。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetterQuery {
    pub identity: Option<String>,
    pub after: Option<DeadLetterCursor>,
    /// 1..=256。
    pub limit: usize,
}

impl Default for DeadLetterQuery {
    fn default() -> Self {
        Self {
            identity: None,
            after: None,
            limit: 64,
        }
    }
}

/// 一条死信的定位信息；类型化的失败结果用 `TaskService::lookup` 取回 handle 后读 `result()`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetter {
    pub id: TaskId,
    pub identity: String,
    pub version: u32,
    pub dead_at: SystemTime,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetterPage {
    pub letters: Vec<DeadLetter>,
    /// 本页满额时下一页的起点；为 `None` 时已读完。
    pub next: Option<DeadLetterCursor>,
}

impl TaskService {
    /// 内存模式不产生死信，返回空页。
    pub async fn dead_letters(
        &self,
        query: DeadLetterQuery,
    ) -> Result<DeadLetterPage, TaskControlError> {
        let scan = DeadLetterScan {
            identity: query.identity,
            after: query.after,
            limit: query.limit,
        };
        scan.validate().map_err(TaskControlError::Storage)?;
        let Some(durable) = self.inner.durable.get() else {
            return Ok(DeadLetterPage {
                letters: Vec::new(),
                next: None,
            });
        };
        let stored = self.controlled(durable.store.list_dead(scan)).await?;
        let next = (stored.len() == query.limit)
            .then(|| stored.last().map(|letter| letter.cursor()))
            .flatten();
        let letters = stored
            .into_iter()
            .map(|letter| DeadLetter {
                id: letter.id,
                identity: letter.task_type.identity,
                version: letter.task_type.version,
                dead_at: SystemTime::UNIX_EPOCH
                    + Duration::from_millis(u64::try_from(letter.dead_unix_millis).unwrap_or(0)),
            })
            .collect();
        Ok(DeadLetterPage { letters, next })
    }

    /// 用同一声明与输入接纳一条新 Task 并删除死信，返回新 TaskId；旧 TaskId 此后读作不存在。
    /// 新记录从第一次 attempt 开始，不带原截止时刻；死信上的幂等键改指新记录。
    pub async fn requeue_dead(&self, id: TaskId) -> Result<TaskId, TaskControlError> {
        let durable = self.inner.durable.get().ok_or(TaskControlError::NotFound)?;
        let stored = self
            .controlled(durable.store.get(id))
            .await?
            .filter(|stored| stored.status == TaskStatus::Dead)
            .ok_or(TaskControlError::NotFound)?;
        let mut envelope =
            Envelope::decode(&stored.admission.input).map_err(TaskControlError::Storage)?;
        envelope.attempt = 0;
        envelope.started = false;
        envelope.handoffs = 0;
        envelope.deadline = None;
        let replacement = TaskAdmission {
            id: super::next_id(),
            input: envelope.encode().map_err(TaskControlError::Storage)?,
            due_unix_millis: unix_millis(SystemTime::now()).map_err(TaskControlError::Storage)?,
            scheduled: false,
            actor: kxed_core::audit::current_actor(),
            ..stored.admission
        };
        let replaced = replacement.id;
        if !self
            .controlled(durable.store.requeue_dead(id, replacement))
            .await?
        {
            return Err(TaskControlError::NotFound);
        }
        durable.signals.admitted(TaskMode::Normal);
        Ok(replaced)
    }

    /// 让仍是死信的记录立即过期，由终态记录的回收路径删除；返回作用的条数，至多 256 个 id。
    pub async fn purge_dead(&self, ids: Vec<TaskId>) -> Result<u64, TaskControlError> {
        if ids.len() > MAX_DEAD_LETTER_PAGE {
            return Err(TaskControlError::Storage(TaskStoreError::InvalidRecord));
        }
        let Some(durable) = self.inner.durable.get() else {
            return Ok(0);
        };
        let actor = kxed_core::audit::current_actor();
        self.controlled(durable.store.purge_dead(ids, actor)).await
    }

    async fn controlled<T>(
        &self,
        call: TaskFuture<'_, Result<T, TaskStoreError>>,
    ) -> Result<T, TaskControlError> {
        tokio::time::timeout(self.inner.settings.control_deadline(), call)
            .await
            .map_err(|_| TaskControlError::Timeout)?
            .map_err(TaskControlError::Storage)
    }
}
