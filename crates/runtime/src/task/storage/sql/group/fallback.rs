use super::Write;
use super::batch::bounded;
use super::reply::Outcome;
use crate::task::storage::TaskStoreError;
use crate::task::storage::sql::SqlTaskStore;
use sea_orm::DatabaseTransaction;

/// savepoint 无法释放或回滚，或单条写入遇到数据库错误时，本批状态不可信，整批回滚。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Poisoned {
    Failed,
    Deadlock,
}

/// 失败的单条语句由数据库撤销，逻辑错误只作用于本项；数据库错误后事务状态不可信。
pub(super) fn direct<T>(
    result: Result<T, TaskStoreError>,
    deadlock: bool,
) -> (Result<T, TaskStoreError>, Result<(), Poisoned>) {
    match result {
        Err(TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)) => {
            let reason = if deadlock {
                Poisoned::Deadlock
            } else {
                Poisoned::Failed
            };
            (Err(TaskStoreError::Unavailable), Err(reason))
        }
        result => (result, Ok(())),
    }
}

/// 成功项释放 savepoint，失败项回滚到 savepoint；回滚后的写入确定没有生效。
pub(super) async fn close<T>(
    savepoint: DatabaseTransaction,
    result: Result<T, TaskStoreError>,
    deadlock: bool,
) -> (Result<T, TaskStoreError>, Result<(), Poisoned>) {
    match result {
        Ok(value) => match savepoint.commit().await {
            Ok(()) => (Ok(value), Ok(())),
            Err(error) => (
                Err(crate::task::storage::backend::unavailable(error)),
                Err(Poisoned::Failed),
            ),
        },
        Err(error) => {
            let error = match error {
                TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                other => other,
            };
            let reason = if deadlock {
                Poisoned::Deadlock
            } else {
                Poisoned::Failed
            };
            let closed = savepoint.rollback().await.map_err(|_| reason);
            (Err(error), closed)
        }
    }
}

impl SqlTaskStore {
    /// 回滚后，已知失败项直接返回对应错误（死锁受害的接纳按 ID 与幂等键可重入，单独重做一次），其余未放弃项按原顺序独立重做。
    pub(super) async fn redo(&self, batch: Vec<Write>, outcomes: Vec<Outcome>, retry_failed: bool) {
        let failed = outcomes.len().checked_sub(1);
        let error = Outcome::error(outcomes.last());
        let limit = self.server_item_limit();
        for (index, write) in batch.into_iter().enumerate() {
            match write {
                Write::Admit(task, by, reply, ..) => {
                    let result = if Some(index) == failed && !retry_failed {
                        Err(error)
                    } else if reply.is_closed() {
                        continue;
                    } else {
                        let redone = bounded(limit, self.admit_alone(&task, &by)).await;
                        redone.unwrap_or(Err(TaskStoreError::CommitUnknown(task.id)))
                    };
                    let _ = reply.send(result);
                }
                Write::AdmitAll(all, reply, _) => {
                    let witness = all.witness;
                    let result = if Some(index) == failed && !retry_failed {
                        Err(error)
                    } else if reply.is_closed() {
                        continue;
                    } else {
                        let redone = bounded(limit, self.admit_together(*all)).await;
                        redone.unwrap_or(Err(TaskStoreError::CommitUnknown(witness)))
                    };
                    let _ = reply.send(result);
                }
                Write::Release(lease, reply) => {
                    let result = if Some(index) == failed {
                        Err(error)
                    } else if reply.is_closed() {
                        continue;
                    } else {
                        bounded(limit, self.release_lease(lease))
                            .await
                            .unwrap_or(Err(TaskStoreError::CommitUnknown(lease.id)))
                    };
                    let _ = reply.send(result);
                }
                Write::Checkpoint(lease, checkpoint, reply) => {
                    let result = if Some(index) == failed {
                        Err(error)
                    } else if reply.is_closed() {
                        continue;
                    } else {
                        let redone = bounded(
                            limit,
                            self.checkpoint_on(&self.database, lease, &checkpoint),
                        )
                        .await;
                        redone.unwrap_or(Err(TaskStoreError::CommitUnknown(lease.id)))
                    };
                    let _ = reply.send(result);
                }
                Write::Finish(finish, reply) => {
                    let id = finish.lease.id;
                    let result = if Some(index) == failed {
                        Err(error)
                    } else if reply.is_closed() {
                        continue;
                    } else {
                        let redone = bounded(limit, self.finish_alone(*finish)).await;
                        redone.unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
                    };
                    let _ = reply.send(result);
                }
                // 有行锁的数据库不把领取放进组提交。
                Write::Claim(_, reply) => {
                    let _ = reply.send(Err(TaskStoreError::Unavailable));
                }
            }
        }
    }
}
