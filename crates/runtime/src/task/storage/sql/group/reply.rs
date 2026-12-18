use super::{Reply, Write};
use crate::task::storage::{StoredTask, TaskStoreError};
use crate::task::TaskId;

/// 单项写入在批次事务里的结果，批次提交结局确定后才交给调用方。
pub(super) enum Outcome {
    Admit(Result<TaskId, TaskStoreError>),
    Admitted(Result<Vec<TaskId>, TaskStoreError>),
    Flag(Result<bool, TaskStoreError>),
    Claim(Result<Vec<StoredTask>, TaskStoreError>),
}

impl Outcome {
    /// 没有执行到或执行成功的写入，在批次未生效时都按未写入处理。
    pub(super) fn error(outcome: Option<&Outcome>) -> TaskStoreError {
        match outcome {
            Some(
                Outcome::Admit(Err(error))
                | Outcome::Admitted(Err(error))
                | Outcome::Flag(Err(error))
                | Outcome::Claim(Err(error)),
            ) => *error,
            _ => TaskStoreError::Unavailable,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Commit {
    Committed,
    Unknown,
    RolledBack,
}

pub(super) fn rejected(error: TaskStoreError) -> Outcome {
    Outcome::Flag(Err(error))
}

/// `outcomes` 比 `batch` 短时，没有执行到的写入按未写入回复。
pub(super) fn settle(batch: Vec<Write>, outcomes: Vec<Outcome>, commit: Commit) {
    let mut outcomes = outcomes.into_iter();
    for write in batch {
        let outcome = outcomes.next();
        match write {
            Write::Admit(task, _, reply, ..) => {
                let result = match outcome {
                    Some(Outcome::Admit(result)) => result,
                    other => Err(Outcome::error(other.as_ref())),
                };
                let unknown = TaskStoreError::CommitUnknown(task.id);
                resolve(reply, result, unknown, commit);
            }
            Write::AdmitAll(all, reply, _) => {
                let result = match outcome {
                    Some(Outcome::Admitted(result)) => result,
                    other => Err(Outcome::error(other.as_ref())),
                };
                let unknown = TaskStoreError::CommitUnknown(all.witness);
                resolve(reply, result, unknown, commit);
            }
            Write::Checkpoint(lease, _, reply) | Write::Release(lease, reply) => {
                let result = match outcome {
                    Some(Outcome::Flag(result)) => result,
                    other => Err(Outcome::error(other.as_ref())),
                };
                let unknown = TaskStoreError::CommitUnknown(lease.id);
                resolve(reply, result, unknown, commit);
            }
            Write::Finish(finish, reply) => {
                let result = match outcome {
                    Some(Outcome::Flag(result)) => result,
                    other => Err(Outcome::error(other.as_ref())),
                };
                let unknown = TaskStoreError::CommitUnknown(finish.lease.id);
                resolve(reply, result, unknown, commit);
            }
            // 领取失败时租约只会自然过期，提交结果未知也按不可用处理。
            Write::Claim(_, reply) => {
                let result = match outcome {
                    Some(Outcome::Claim(result)) => result,
                    other => Err(Outcome::error(other.as_ref())),
                };
                resolve(reply, result, TaskStoreError::Unavailable, commit);
            }
        }
    }
}

fn resolve<T>(
    reply: Reply<T>,
    result: Result<T, TaskStoreError>,
    unknown: TaskStoreError,
    commit: Commit,
) {
    let result = match (result, commit) {
        // 冲突可能来自同批未提交的行；批次未确认提交时该结论不成立，本项自身也没有写入，调用方可重试。
        (Err(TaskStoreError::IdempotencyConflict), Commit::Unknown | Commit::RolledBack) => {
            Err(TaskStoreError::Unavailable)
        }
        (Err(error), _) => Err(error),
        (Ok(value), Commit::Committed) => Ok(value),
        (Ok(_), Commit::Unknown) => Err(unknown),
        (Ok(_), Commit::RolledBack) => Err(TaskStoreError::Unavailable),
    };
    let _ = reply.send(result);
}
