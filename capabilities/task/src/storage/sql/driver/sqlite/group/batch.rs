use super::{Reply, Write};
use crate::storage::sql::SqlTaskStore;
use crate::storage::{StoredTask, TaskStoreError};
use crate::TaskId;
use sea_orm::{DatabaseTransaction, SqliteTransactionMode, TransactionOptions, TransactionTrait};

/// `unknown` 是提交结果未知时交给调用方的错误；领取失败时租约只会自然过期，按不可用处理。
struct Pending<T> {
    result: Result<T, TaskStoreError>,
    unknown: TaskStoreError,
    reply: Reply<T>,
}

enum Applied {
    Admit(Pending<TaskId>),
    Flag(Pending<bool>),
    Claim(Pending<Vec<StoredTask>>),
}

#[derive(Clone, Copy)]
enum Commit {
    Committed,
    Unknown,
    RolledBack,
}

/// savepoint 无法释放或回滚，或单条写入遇到数据库错误时，本批状态不可信，整批回滚。
struct Poisoned;

impl SqlTaskStore {
    pub(super) async fn commit_group(&self, batch: Vec<Write>) {
        let options = TransactionOptions {
            sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
            ..TransactionOptions::default()
        };
        let _writer = self.writer().await;
        // 等写锁可能跨过调用方的期限；拿到锁时才判断，放弃的写入不再占这一轮 fsync。
        let batch = batch.into_iter().filter(Write::begin).collect::<Vec<_>>();
        if batch.is_empty() {
            return;
        }
        let transaction = match self.database.begin_with_options(options).await {
            Ok(transaction) => transaction,
            Err(error) => {
                let _ = crate::storage::backend::unavailable(error);
                return settle(
                    batch
                        .into_iter()
                        .map(|write| rejected(write, TaskStoreError::Unavailable))
                        .collect(),
                    Commit::RolledBack,
                );
            }
        };
        let mut applied = Vec::with_capacity(batch.len());
        let mut writes = batch.into_iter();
        while let Some(write) = writes.next() {
            match self.apply(&transaction, write).await {
                (done, Ok(())) => applied.push(done),
                (done, Err(Poisoned)) => {
                    applied.push(done);
                    applied
                        .extend(writes.map(|write| rejected(write, TaskStoreError::Unavailable)));
                    let _ = transaction.rollback().await;
                    return settle(applied, Commit::RolledBack);
                }
            }
        }
        let commit = match transaction.commit().await {
            Ok(()) => Commit::Committed,
            Err(error) => {
                crate::storage::backend::commit_unknown(error);
                Commit::Unknown
            }
        };
        settle(applied, commit);
    }

    async fn apply(
        &self,
        transaction: &DatabaseTransaction,
        write: Write,
    ) -> (Applied, Result<(), Poisoned>) {
        match write {
            Write::Admit(task, by, reply, _) => {
                let (result, closed) = direct(self.admit_on(transaction, &task, &by).await);
                (
                    Applied::Admit(Pending {
                        result,
                        unknown: TaskStoreError::CommitUnknown(task.id),
                        reply,
                    }),
                    closed,
                )
            }
            Write::Checkpoint(lease, checkpoint, reply) => {
                let (result, closed) =
                    direct(self.checkpoint_on(transaction, lease, &checkpoint).await);
                (
                    Applied::Flag(Pending {
                        result,
                        unknown: TaskStoreError::CommitUnknown(lease.id),
                        reply,
                    }),
                    closed,
                )
            }
            // 图 root 的结算会连带关闭子任务，领取会写多条租约，多条语句必须一起生效或一起撤销。
            Write::Finish(finish, reply) => {
                let unknown = TaskStoreError::CommitUnknown(finish.lease.id);
                let lease = finish.lease;
                // 非图任务的结算只有一条 UPDATE，SQLite 会整体撤销失败的单条语句，不需要 savepoint。
                let single = match self
                    .read_graph_record(transaction, lease.id, lease.incarnation)
                    .await
                {
                    Ok(None) => Some(self.finish_update(transaction, &finish.statement).await),
                    Ok(Some(_)) => None,
                    Err(error) => Some(Err(error)),
                };
                if let Some(result) = single {
                    let (result, closed) = direct(result);
                    return (
                        Applied::Flag(Pending {
                            result,
                            unknown,
                            reply,
                        }),
                        closed,
                    );
                }
                let Ok(savepoint) = transaction.begin().await else {
                    return (
                        Applied::Flag(Pending {
                            result: Err(TaskStoreError::Unavailable),
                            unknown,
                            reply,
                        }),
                        Err(Poisoned),
                    );
                };
                let result = self
                    .finish_on(
                        &savepoint,
                        &finish.statement,
                        finish.lease,
                        finish.status,
                        finish.retention,
                    )
                    .await;
                let (result, closed) = close(savepoint, result).await;
                (
                    Applied::Flag(Pending {
                        result,
                        unknown,
                        reply,
                    }),
                    closed,
                )
            }
            Write::Claim(claim, reply) => {
                let unknown = TaskStoreError::Unavailable;
                let Ok(savepoint) = transaction.begin().await else {
                    return (
                        Applied::Claim(Pending {
                            result: Err(TaskStoreError::Unavailable),
                            unknown,
                            reply,
                        }),
                        Err(Poisoned),
                    );
                };
                let result = self.claim_on(&savepoint, &claim).await;
                let (result, closed) = close(savepoint, result).await;
                (
                    Applied::Claim(Pending {
                        result,
                        unknown,
                        reply,
                    }),
                    closed,
                )
            }
        }
    }
}

/// 接纳与检查点只写一条记录，SQLite 会撤销失败的单条语句，逻辑错误不影响同批写入。
fn direct<T>(
    result: Result<T, TaskStoreError>,
) -> (Result<T, TaskStoreError>, Result<(), Poisoned>) {
    match result {
        Err(TaskStoreError::Unavailable | TaskStoreError::CommitUnknown(_)) => {
            (Err(TaskStoreError::Unavailable), Err(Poisoned))
        }
        result => (result, Ok(())),
    }
}

/// 成功项释放 savepoint，失败项回滚到 savepoint；回滚后的写入确定没有生效。
async fn close<T>(
    savepoint: DatabaseTransaction,
    result: Result<T, TaskStoreError>,
) -> (Result<T, TaskStoreError>, Result<(), Poisoned>) {
    match result {
        Ok(value) => match savepoint.commit().await {
            Ok(()) => (Ok(value), Ok(())),
            Err(error) => (
                Err(crate::storage::backend::unavailable(error)),
                Err(Poisoned),
            ),
        },
        Err(error) => {
            let error = match error {
                TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                other => other,
            };
            let closed = savepoint.rollback().await.map_err(|_| Poisoned);
            (Err(error), closed)
        }
    }
}

fn rejected(write: Write, error: TaskStoreError) -> Applied {
    match write {
        Write::Admit(_, _, reply, _) => Applied::Admit(Pending {
            result: Err(error),
            unknown: error,
            reply,
        }),
        Write::Checkpoint(_, _, reply) | Write::Finish(_, reply) => Applied::Flag(Pending {
            result: Err(error),
            unknown: error,
            reply,
        }),
        Write::Claim(_, reply) => Applied::Claim(Pending {
            result: Err(error),
            unknown: error,
            reply,
        }),
    }
}

fn settle(applied: Vec<Applied>, commit: Commit) {
    for done in applied {
        match done {
            Applied::Admit(pending) => pending.resolve(commit),
            Applied::Flag(pending) => pending.resolve(commit),
            Applied::Claim(pending) => pending.resolve(commit),
        }
    }
}

impl<T> Pending<T> {
    fn resolve(self, commit: Commit) {
        let result = match (self.result, commit) {
            // 冲突可能来自同批未提交的行；批次未确认提交时该结论不成立，本项自身也没有写入，调用方可重试。
            (Err(TaskStoreError::IdempotencyConflict), Commit::Unknown | Commit::RolledBack) => {
                Err(TaskStoreError::Unavailable)
            }
            (Err(error), _) => Err(error),
            (Ok(value), Commit::Committed) => Ok(value),
            (Ok(_), Commit::Unknown) => Err(self.unknown),
            (Ok(_), Commit::RolledBack) => Err(TaskStoreError::Unavailable),
        };
        let _ = self.reply.send(result);
    }
}
