use super::{lock_ignoring_poison, ExecutionLease};
use crate::task::storage::TaskStoreError;
use crate::task::TaskStatus;
use bytes::Bytes;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProgressRefused {
    /// 进度连同输入编不进一条存储记录；租约不受影响，handler 可以换更小的进度再写。
    TooLarge,
    Lost,
    Storage(TaskStoreError),
}

impl ExecutionLease {
    /// 这条记录最近一次写下的业务进度，attempt 开始时读一次交给 `TaskCtx`。
    pub fn progress(&self) -> Option<Bytes> {
        lock_ignoring_poison(&self.envelope).progress.clone()
    }

    /// 同一 attempt 保持 Running 与已开始，只把进度写进信封；之后的重试检查点与停机写回都带着它。
    pub async fn save_progress(
        &self,
        attempt: u32,
        progress: Bytes,
    ) -> Result<(), ProgressRefused> {
        if !self.is_live() {
            self.revoke();
            return Err(ProgressRefused::Lost);
        }
        let mut next = self.advance(attempt, true);
        next.progress = Some(progress);
        let due = crate::task::durable::clock::due_now();
        let Ok(checkpoint) = next.checkpoint(due, TaskStatus::Running, self.sequence()) else {
            return Err(ProgressRefused::TooLarge);
        };
        if self.write(next, checkpoint, due, true).await {
            return Ok(());
        }
        match self.failure() {
            Some(error) => Err(ProgressRefused::Storage(error)),
            None if self.is_stalled() => Err(ProgressRefused::Storage(TaskStoreError::Unavailable)),
            None => Err(ProgressRefused::Lost),
        }
    }
}
