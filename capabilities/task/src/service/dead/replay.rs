use super::{DeadLetterCursor, DeadLetterQuery, DeadPage};
use crate::durable::DurableRuntime;
use crate::storage::TaskStoreError;
use crate::{TaskControlError, TaskId, TaskService};
use kxed_core::CallFailure;
use serde::Serializer;
use std::time::{Duration, Instant};

/// 一次 `requeue_dead_letters` 的结果，条目数不超过请求的 `limit`。
/// JSON 是 `{"requeued": [{"id", "task_id"}], "failed": [{"id", "code", "message"}], "next", "interrupted": {"code", "message"} | null}`。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct DeadLetterReplay {
    /// 已重放的死信 id 与接纳它的新 TaskId。
    #[serde(serialize_with = "requeued_json")]
    pub requeued: Vec<(TaskId, TaskId)>,
    /// 记录本身解不开（`Storage(CorruptRecord)` 或 `Storage(InvalidRecord)`）而没能重放的死信，它们仍是死信。
    #[serde(serialize_with = "failed_json")]
    pub failed: Vec<(TaskId, TaskControlError)>,
    /// 还有没处理的死信时是下一次调用的 `after`；为 `None` 时这一轮已处理完。
    pub next: Option<DeadLetterCursor>,
    /// 处理过部分条目后遇到的存储、超时或停机错误；`requeued` 仍然有效，`next` 指向第一条没处理的死信。
    #[serde(serialize_with = "interrupted_json")]
    pub interrupted: Option<TaskControlError>,
}

fn requeued_json<S: Serializer>(
    pairs: &[(TaskId, TaskId)],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(serde::Serialize)]
    struct Requeued<'a> {
        id: &'a TaskId,
        task_id: &'a TaskId,
    }
    serializer.collect_seq(pairs.iter().map(|(id, task_id)| Requeued { id, task_id }))
}

fn failed_json<S: Serializer>(
    failures: &[(TaskId, TaskControlError)],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(serde::Serialize)]
    struct Failed<'a> {
        id: &'a TaskId,
        code: &'static str,
        message: String,
    }
    serializer.collect_seq(failures.iter().map(|(id, error)| Failed {
        id,
        code: error.code(),
        message: error.to_string(),
    }))
}

fn interrupted_json<S: Serializer>(
    error: &Option<TaskControlError>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(serde::Serialize)]
    struct Interrupted {
        code: &'static str,
        message: String,
    }
    serde::Serialize::serialize(
        &error.as_ref().map(|error| Interrupted {
            code: error.code(),
            message: error.to_string(),
        }),
        serializer,
    )
}

impl TaskService {
    /// 按 `query` 读一页死信并逐条 `requeue_dead`：记录解不开的进 `failed` 后继续，被别处重放或清理的跳过。
    /// 存储不可用、超时、停机这类不属于单条的错误在处理第一条前出现时返回 `Err`，之后出现时返回已重放部分并记入 `interrupted`，`next` 指向第一条没处理的死信。
    /// 重放部分以一个 `tasks.control_timeout` 为预算，用完时停在已处理的位置并给出 `next`；逐页重放时把 `next` 传给下一次的 `after`。
    pub async fn requeue_dead_letters(
        &self,
        query: DeadLetterQuery,
    ) -> Result<DeadLetterReplay, TaskControlError> {
        let Some(DeadPage {
            durable,
            letters,
            before_unix_millis,
            next,
            first,
        }) = self.dead_page(query).await?
        else {
            return Ok(DeadLetterReplay::default());
        };
        if first {
            self.clock_past(durable, before_unix_millis).await?;
        }
        let budget = Instant::now() + self.inner.settings.control_deadline();
        let mut replay = DeadLetterReplay {
            next,
            ..DeadLetterReplay::default()
        };
        let mut processed = None;
        for letter in letters {
            if processed.is_some() && Instant::now() >= budget {
                replay.next = processed;
                break;
            }
            match self.requeue_dead(letter.id).await {
                Ok(replaced) => replay.requeued.push((letter.id, replaced)),
                Err(TaskControlError::NotFound) => {}
                Err(
                    error @ TaskControlError::Storage(
                        TaskStoreError::CorruptRecord | TaskStoreError::InvalidRecord,
                    ),
                ) => replay.failed.push((letter.id, error)),
                Err(error) if processed.is_none() => return Err(error),
                Err(error) => {
                    replay.next = processed;
                    replay.interrupted = Some(error);
                    break;
                }
            }
            processed = Some(DeadLetterCursor {
                before_unix_millis,
                position: letter.position(),
            });
        }
        Ok(replay)
    }

    /// 这一轮包含死信时刻等于起点毫秒的记录；等存储时钟走过这一毫秒再重放，重放后再次失败的记录才不会落进这一轮。
    async fn clock_past(
        &self,
        durable: &DurableRuntime,
        before_unix_millis: i64,
    ) -> Result<(), TaskControlError> {
        let passed = async {
            while durable.store.clock().await? < before_unix_millis {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            Ok::<(), TaskStoreError>(())
        };
        tokio::time::timeout(self.inner.settings.control_deadline(), passed)
            .await
            .map_err(|_| TaskControlError::Timeout)?
            .map_err(TaskControlError::Storage)
    }
}
