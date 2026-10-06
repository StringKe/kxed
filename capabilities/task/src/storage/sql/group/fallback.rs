use super::batch::bounded;
use super::reply::Outcome;
use super::Write;
use crate::storage::sql::SqlTaskStore;
use crate::storage::TaskStoreError;

impl SqlTaskStore {
    /// 批次因数据库错误整体回滚（含死锁 1213 与锁等待超时）后，本批写入确定没有生效。出错的一项按逐项提交时的结局返回错误，
    /// 重做只会再等一轮同一把锁；其余项按原顺序各开事务重做，不再被它连累。提交结果未知的批次可能已生效，不走这里。
    pub(super) async fn redo(&self, batch: Vec<Write>, outcomes: Vec<Outcome>) {
        let failed = outcomes.len() - 1;
        let error = Outcome::error(outcomes.last());
        let limit = self.server_item_limit();
        for (index, write) in batch.into_iter().enumerate() {
            match write {
                Write::Admit(task, by, reply, ..) => {
                    let result = if index == failed {
                        Err(error)
                    } else if reply.is_closed() {
                        continue;
                    } else {
                        let redone = bounded(limit, self.admit_alone(&task, &by)).await;
                        redone.unwrap_or(Err(TaskStoreError::CommitUnknown(task.id)))
                    };
                    let _ = reply.send(result);
                }
                Write::Checkpoint(lease, checkpoint, reply) => {
                    let result = if index == failed {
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
                    let result = if index == failed {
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
