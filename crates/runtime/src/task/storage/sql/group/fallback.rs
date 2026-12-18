use super::batch::bounded;
use super::reply::Outcome;
use super::Write;
use crate::task::storage::sql::SqlTaskStore;
use crate::task::storage::TaskStoreError;

impl SqlTaskStore {
    /// 回滚后，已知失败项直接返回对应错误，其余未放弃项按原顺序独立重做。合批交还时没有单项结论，全部重做。
    pub(super) async fn redo(&self, batch: Vec<Write>, outcomes: Vec<Outcome>) {
        let failed = outcomes.len().checked_sub(1);
        let error = Outcome::error(outcomes.last());
        let limit = self.server_item_limit();
        for (index, write) in batch.into_iter().enumerate() {
            match write {
                Write::Admit(task, by, reply, ..) => {
                    let result = if Some(index) == failed {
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
                    let result = if Some(index) == failed {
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
