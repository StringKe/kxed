mod failure;
mod replay;

use super::TaskService;
use crate::durable::envelope::{unix_millis, Envelope};
use crate::durable::DurableRuntime;
use crate::storage::{
    DeadLetterCursor, DeadLetterScan, StoredDeadLetter, TaskAdmission, TaskStoreError,
    MAX_DEAD_LETTER_PAGE,
};
use crate::{TaskControlError, TaskFuture, TaskId, TaskMode, TaskStatus};
pub use failure::DeadLetterFailure;
use futures_util::{future, stream, StreamExt};
pub use replay::DeadLetterReplay;
use std::time::{Duration, SystemTime};

type DeadPage<'a> = (
    &'a DurableRuntime,
    Vec<StoredDeadLetter>,
    Option<DeadLetterCursor>,
);

/// SQL 存储的 `get` 另受控制面闸门约束（至多连接池的一半），这里的并发不会挤占续租、领取与结算的连接。
const FAILURE_READS: usize = 16;

/// 死信列表与批量重放的一页请求；`name` 为 `None` 时取全部声明的死信。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetterQuery {
    pub name: Option<String>,
    pub after: Option<DeadLetterCursor>,
    /// 1..=`MAX_DEAD_LETTER_PAGE`（256），越界返回 `TaskControlError::InvalidLimit`。
    pub limit: usize,
    /// 只取死信时刻早于它的记录，`None` 不设上界；逐页重放时每页传同一个值，重放后再次失败的记录不进这一轮。
    pub before: Option<SystemTime>,
}

impl Default for DeadLetterQuery {
    fn default() -> Self {
        Self {
            name: None,
            after: None,
            limit: 64,
            before: None,
        }
    }
}

/// 一条死信与它最后一次失败的 code 和文本；类型化的失败结果用 `TaskService::lookup` 取回 handle 后读 `outcome()`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetter {
    pub id: TaskId,
    pub name: String,
    pub dead_at: SystemTime,
    /// 结果已被回收、读不出来、类型不在本 binary，或整页读取超过 `tasks.control_timeout` 时为 `None`；后者重读该页即可。
    pub failure: Option<DeadLetterFailure>,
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
        let Some((durable, stored, next)) = self.dead_page(query).await? else {
            return Ok(DeadLetterPage {
                letters: Vec::new(),
                next: None,
            });
        };
        let mut failures = vec![None; stored.len()];
        let ids: Vec<TaskId> = stored.iter().map(|letter| letter.id).collect();
        let reads = stream::iter(ids.into_iter().enumerate())
            .map(|(index, id)| async move {
                let failure = match durable.store.get(id).await {
                    Ok(Some(task)) => task
                        .result
                        .and_then(|wire| failure::describe(&self.inner.registry, &wire)),
                    _ => None,
                };
                (index, failure)
            })
            .buffer_unordered(FAILURE_READS)
            .for_each(|(index, failure)| {
                failures[index] = failure;
                future::ready(())
            });
        // 整页结果共用一个 control_deadline：列表已读完，没赶上期限的条目只缺失败原因。
        let _ = tokio::time::timeout(self.inner.settings.control_deadline(), reads).await;
        let letters = stored
            .into_iter()
            .zip(failures)
            .map(|(letter, failure)| DeadLetter {
                id: letter.id,
                name: letter.task_type.identity,
                dead_at: SystemTime::UNIX_EPOCH
                    + Duration::from_millis(u64::try_from(letter.dead_unix_millis).unwrap_or(0)),
                failure,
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
            return Err(TaskControlError::InvalidLimit);
        }
        let Some(durable) = self.inner.durable.get() else {
            return Ok(0);
        };
        let actor = kxed_core::audit::current_actor();
        self.controlled(durable.store.purge_dead(ids, actor)).await
    }

    /// 读一页死信并按 `before` 截断；内存模式返回 `None`。截断说明这一轮已到头，`next` 随之为 `None`。
    async fn dead_page(
        &self,
        query: DeadLetterQuery,
    ) -> Result<Option<DeadPage<'_>>, TaskControlError> {
        if !(1..=MAX_DEAD_LETTER_PAGE).contains(&query.limit) {
            return Err(TaskControlError::InvalidLimit);
        }
        let Some(durable) = self.inner.durable.get() else {
            return Ok(None);
        };
        let scan = DeadLetterScan {
            identity: query.name,
            after: query.after,
            limit: query.limit,
        };
        let mut stored = self.controlled(durable.store.list_dead(scan)).await?;
        let mut next = (stored.len() == query.limit)
            .then(|| stored.last().map(StoredDeadLetter::cursor))
            .flatten();
        if let Some(before) = query.before {
            let before = before
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |since| {
                    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
                });
            if let Some(cut) = stored
                .iter()
                .position(|letter| letter.dead_unix_millis >= before)
            {
                stored.truncate(cut);
                next = None;
            }
        }
        Ok(Some((durable, stored, next)))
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
