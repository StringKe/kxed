use super::audit::UpdatedBy;
use super::outbox::On;
use super::{SqlTaskStore, TaskAdmission, TaskLease, TaskStatus, TaskStoreError};
use bytes::Bytes;
use std::time::Duration;

impl SqlTaskStore {
    /// 终态与后继在同一个事务里提交：租约已失效时终态不更新，后继也不写入；提交结果未知时整笔交给调用方按 fence 重试。
    pub(super) async fn finish_following(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
        followers: Vec<TaskAdmission>,
    ) -> Result<bool, TaskStoreError> {
        let mut stamped = Vec::with_capacity(followers.len());
        for follower in followers {
            follower.validate()?;
            let by = self.audit.stamp(&follower.actor)?;
            stamped.push((follower, by));
        }
        let statement = self
            .terminal(status, result, retention, UpdatedBy::Creator)?
            .cond_where(self.live_lease(lease)?)
            .to_owned();
        let store = self.clone();
        self.detach(|cutoff| async move {
            let transaction = store.begin_locked_read_until(cutoff).await?;
            let updated = store
                .finish_on(&transaction, &statement, lease, status, retention)
                .await?;
            if updated {
                for (follower, by) in &stamped {
                    store
                        .admit_on(&*transaction, follower, by, On::Store)
                        .await
                        .map_err(|error| match error {
                            TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                            error => error,
                        })?;
                }
            }
            transaction.commit().await.map_err(|error| {
                crate::task::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(lease.id)
            })?;
            Ok(updated)
        })
        .await
    }
}
