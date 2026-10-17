mod census;
mod cursor;
mod failure;
mod replay;
#[cfg(test)]
mod tests;

pub use census::DeadCensus;
pub(in crate::service) use failure::describe;

use super::TaskService;
use crate::durable::envelope::{unix_millis, Envelope};
use crate::durable::DurableRuntime;
use crate::storage::{
    DeadLetterScan, StoredDeadLetter, TaskAdmission, TaskStoreError, MAX_DEAD_LETTER_PAGE,
};
use crate::{IntoTaskId, TaskControlError, TaskFuture, TaskId, TaskMode, TaskStatus};
pub use cursor::{DeadLetterCursor, ParseDeadLetterCursorError};
pub use failure::DeadLetterFailure;
use futures_util::{future, stream, StreamExt};
pub use replay::DeadLetterReplay;
use std::time::{Duration, SystemTime};

/// 一页死信与这一轮的边界；`first` 表示边界是这一次调用读存储时钟定下的。
struct DeadPage<'a> {
    durable: &'a DurableRuntime,
    letters: Vec<StoredDeadLetter>,
    before_unix_millis: i64,
    next: Option<DeadLetterCursor>,
    first: bool,
}

/// SQL 存储的 `get` 另受控制面闸门约束（至多连接池的一半），这里的并发不会挤占续租、领取与结算的连接。
const FAILURE_READS: usize = 16;

/// 死信列表与批量重放的一页请求；`name` 为 `None` 时取全部声明的死信。第一页不带 `after`，
/// 由存储时钟定下这一轮：之后才进死信的记录（包括这一轮重放后再次失败的）不在其中，后续页传上一页的 `next`。
/// 运维路由直接用 `Query<DeadLetterQuery>` 取 `?name=..&after=..&limit=..`，省略的字段取缺省值。
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct DeadLetterQuery {
    pub name: Option<String>,
    pub after: Option<DeadLetterCursor>,
    /// 1..=`MAX_DEAD_LETTER_PAGE`（256），越界返回 `TaskControlError::InvalidLimit`。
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

/// 一条死信与它最后一次失败的 code 和文本；类型化的失败结果用 `TaskService::lookup_task` 取回 handle 后读 `outcome()`。
/// JSON 是 `{"id", "name", "failed_at_ms", "failure"}`，`id` 是文本形式，`failed_at_ms` 是 Unix 毫秒。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DeadLetter {
    pub id: TaskId,
    pub name: String,
    #[serde(rename = "failed_at_ms", serialize_with = "millis_of")]
    pub failed_at: SystemTime,
    /// 结果已被回收、读不出来、类型不在本 binary，或整页读取超过 `tasks.control_timeout` 时为 `None`；后者重读该页即可。
    pub failure: Option<DeadLetterFailure>,
}

fn millis_of<S: serde::Serializer>(at: &SystemTime, serializer: S) -> Result<S::Ok, S::Error> {
    let millis = at.duration_since(std::time::UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    });
    serializer.serialize_u64(millis)
}

/// JSON 是 `{"letters", "next"}`，`next` 原样作为下一次请求的 `after`。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DeadLetterPage {
    pub letters: Vec<DeadLetter>,
    /// 这一轮后面还有死信时下一页的起点；为 `None` 时已读完，`next` 不指向空页。
    pub next: Option<DeadLetterCursor>,
}

impl TaskService {
    /// 内存模式不产生死信，返回空页。
    pub async fn dead_letters(
        &self,
        query: DeadLetterQuery,
    ) -> Result<DeadLetterPage, TaskControlError> {
        let Some(DeadPage {
            durable,
            letters: stored,
            next,
            ..
        }) = self.dead_page(query).await?
        else {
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
        // 整页结果共用一个 control_timeout：列表已读完，没赶上期限的条目只缺失败原因。
        let _ = tokio::time::timeout(self.inner.settings.control_timeout(), reads).await;
        let letters = stored
            .into_iter()
            .zip(failures)
            .map(|(letter, failure)| DeadLetter {
                id: letter.id,
                name: letter.task_type.name,
                failed_at: SystemTime::UNIX_EPOCH
                    + Duration::from_millis(u64::try_from(letter.dead_unix_millis).unwrap_or(0)),
                failure,
            })
            .collect();
        Ok(DeadLetterPage { letters, next })
    }

    /// 用同一声明与输入接纳一条新 Task 并删除死信，返回新 TaskId；旧 TaskId 此后读作不存在。
    /// 新记录从第一次 attempt 开始，不带原截止时刻；死信上的幂等键改指新记录。
    /// 与 `lookup_task` 一样收 `TaskId` 或它的文本，文本不合法返回 `InvalidId`（400）。
    pub async fn requeue_dead(&self, id: impl IntoTaskId) -> Result<TaskId, TaskControlError> {
        let id = id.into_task_id().map_err(TaskControlError::InvalidId)?;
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
    /// id 收 `TaskId` 或它的文本，任一文本不合法时整批返回 `InvalidId`（400），不作用任何记录。
    pub async fn purge_dead<I: IntoTaskId>(
        &self,
        ids: impl IntoIterator<Item = I>,
    ) -> Result<u64, TaskControlError> {
        let ids = ids
            .into_iter()
            .map(IntoTaskId::into_task_id)
            .collect::<Result<Vec<_>, _>>()
            .map_err(TaskControlError::InvalidId)?;
        if ids.len() > MAX_DEAD_LETTER_PAGE {
            return Err(TaskControlError::InvalidLimit);
        }
        let Some(durable) = self.inner.durable.get() else {
            return Ok(0);
        };
        let actor = kxed_core::audit::current_actor();
        self.controlled(durable.store.purge_dead(ids, actor)).await
    }

    /// 读一页死信并按这一轮的边界截断；内存模式返回 `None`。截断说明这一轮已到头，`next` 随之为 `None`。
    /// 边界与死信时刻都取存储时钟，应用主机的时钟偏差不影响哪些记录属于这一轮。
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
        let first = query.after.is_none();
        let (before_unix_millis, after) = match query.after {
            Some(cursor) => (cursor.before_unix_millis, Some(cursor.position)),
            None => {
                let now = self.controlled(durable.store.clock()).await?;
                (now.saturating_add(1), None)
            }
        };
        let scan = DeadLetterScan {
            name: query.name.clone(),
            after,
            limit: query.limit,
        };
        let mut letters = self.controlled(durable.store.list_dead(scan)).await?;
        let mut full = letters.len() == query.limit;
        if let Some(cut) = letters
            .iter()
            .position(|letter| letter.dead_unix_millis >= before_unix_millis)
        {
            letters.truncate(cut);
            full = false;
        }
        // 读满一页不等于后面还有：再探一条，`next` 只在这一轮确有下一页时给出，不会指向空页。
        if let Some(last) = letters.last().filter(|_| full) {
            let probe = DeadLetterScan {
                name: query.name,
                after: Some(last.position()),
                limit: 1,
            };
            let rest = self.controlled(durable.store.list_dead(probe)).await?;
            full = rest
                .first()
                .is_some_and(|letter| letter.dead_unix_millis < before_unix_millis);
        }
        let next = full
            .then(|| letters.last())
            .flatten()
            .map(|letter| DeadLetterCursor {
                before_unix_millis,
                position: letter.position(),
            });
        Ok(Some(DeadPage {
            durable,
            letters,
            before_unix_millis,
            next,
            first,
        }))
    }

    async fn controlled<T>(
        &self,
        call: TaskFuture<'_, Result<T, TaskStoreError>>,
    ) -> Result<T, TaskControlError> {
        tokio::time::timeout(self.inner.settings.control_timeout(), call)
            .await
            .map_err(|_| TaskControlError::Timeout)?
            .map_err(TaskControlError::Storage)
    }
}
