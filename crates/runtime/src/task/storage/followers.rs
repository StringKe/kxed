use super::{TaskAdmission, TaskLease, TaskStore, TaskStoreError};
use crate::task::TaskStatus;
use bytes::Bytes;
use std::time::Duration;

/// `TaskStore::finish_with` 的缺省实现。结算已提交后接纳失败只记 error：再返回错误会让调用方重试一笔已经赢下的结算。
pub(super) async fn finish_then_admit<S: TaskStore + ?Sized>(
    store: &S,
    lease: TaskLease,
    status: TaskStatus,
    result: Bytes,
    retention: Duration,
    followers: Vec<TaskAdmission>,
) -> Result<bool, TaskStoreError> {
    let won = store.finish(lease, status, result, retention).await?;
    if won {
        for follower in followers {
            if let Err(error) = store.admit(follower).await {
                tracing::error!(task_id = %lease.id, %error, "a follower of the settled Task could not be admitted");
            }
        }
    }
    Ok(won)
}
