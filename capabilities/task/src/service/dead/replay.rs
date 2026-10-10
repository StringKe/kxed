use super::DeadLetterQuery;
use crate::storage::{DeadLetterCursor, TaskStoreError};
use crate::{TaskControlError, TaskId, TaskService};
use std::time::Instant;

/// 一次 `requeue_dead_letters` 的结果，条目数不超过请求的 `limit`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeadLetterReplay {
    /// 已重放的死信 id 与接纳它的新 TaskId。
    pub requeued: Vec<(TaskId, TaskId)>,
    /// 记录本身解不开（`Storage(CorruptRecord)` 或 `Storage(InvalidRecord)`）而没能重放的死信，它们仍是死信。
    pub failed: Vec<(TaskId, TaskControlError)>,
    /// 还有没处理的死信时是下一次调用的 `after`；为 `None` 时这一轮已处理完。
    pub next: Option<DeadLetterCursor>,
}

impl TaskService {
    /// 按 `query` 读一页死信并逐条 `requeue_dead`：记录解不开的进 `failed` 后继续，被别处重放或清理的跳过；
    /// 存储不可用、超时、停机这类不属于单条的错误直接返回，已重放的条目不再是死信，用同一个 `query` 重来不会重复重放。
    /// 重放部分以一个 `tasks.control_timeout` 为预算，用完时停在已处理的位置并给出 `next`；逐页重放时第一页的 `before` 取当前时刻、之后沿用。
    pub async fn requeue_dead_letters(
        &self,
        query: DeadLetterQuery,
    ) -> Result<DeadLetterReplay, TaskControlError> {
        let Some((_, letters, next)) = self.dead_page(query).await? else {
            return Ok(DeadLetterReplay::default());
        };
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
                Err(error) => return Err(error),
            }
            processed = Some(letter.cursor());
        }
        Ok(replay)
    }
}
