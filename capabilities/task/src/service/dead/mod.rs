mod failure;

use super::TaskService;
use crate::durable::envelope::{unix_millis, Envelope};
use crate::storage::{
    DeadLetterCursor, DeadLetterScan, TaskAdmission, TaskStoreError, MAX_DEAD_LETTER_PAGE,
};
use crate::{TaskControlError, TaskFuture, TaskId, TaskMode, TaskStatus};
pub use failure::DeadLetterFailure;
use futures_util::{future, stream, StreamExt};
use std::time::{Duration, SystemTime};

/// SQL 存储的 `get` 另受控制面闸门约束（至多连接池的一半），这里的并发不会挤占续租、领取与结算的连接。
const FAILURE_READS: usize = 16;

/// 死信列表的一页请求；`name` 为 `None` 时列出全部声明的死信。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeadLetterQuery {
    pub name: Option<String>,
    pub after: Option<DeadLetterCursor>,
    /// 1..=256。
    pub limit: usize,
}

impl Default for DeadLetterQuery {
    fn default() -> Self {
        Self {
            name: None,
            after: None,
            limit: 64,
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
        let scan = DeadLetterScan {
            identity: query.name,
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

    /// 先列完 `name` 声明（`None` 为全部声明）的死信再逐条 `requeue_dead`，返回新 TaskId；边列边放会把重放后
    /// 再次失败、以更晚时刻进入死信的记录也算进这一轮。列完之后被别处重放或清理的条目跳过。
    pub async fn requeue_all_dead(
        &self,
        name: Option<&str>,
    ) -> Result<Vec<TaskId>, TaskControlError> {
        let Some(durable) = self.inner.durable.get() else {
            return Ok(Vec::new());
        };
        let mut scan = DeadLetterScan {
            identity: name.map(str::to_owned),
            after: None,
            limit: MAX_DEAD_LETTER_PAGE,
        };
        let mut dead = Vec::new();
        loop {
            let page = self
                .controlled(durable.store.list_dead(scan.clone()))
                .await?;
            let full = page.len() == scan.limit;
            scan.after = page.last().map(|letter| letter.cursor());
            dead.extend(page.into_iter().map(|letter| letter.id));
            if !full {
                break;
            }
        }
        let mut requeued = Vec::with_capacity(dead.len());
        for id in dead {
            match self.requeue_dead(id).await {
                Ok(replaced) => requeued.push(replaced),
                Err(TaskControlError::NotFound) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(requeued)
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
