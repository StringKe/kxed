use super::reply::{rejected, settle, Commit, Outcome};
use super::{GroupMode, Write};
use crate::storage::sql::outbox::On;
use crate::storage::sql::transaction::SqlTransaction;
use crate::storage::sql::SqlTaskStore;
use crate::storage::TaskStoreError;
use crate::TaskId;
use sea_orm::{
    DatabaseTransaction, DbErr, SqliteTransactionMode, TransactionOptions, TransactionTrait,
};
use std::future::Future;
use std::time::Duration;
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;

/// 与自建池会话设置的锁等待上限（MySQL `innodb_lock_wait_timeout`、PostgreSQL `lock_timeout`）一致。
const STATEMENT_WAIT: Duration = Duration::from_secs(5);

/// savepoint 无法释放或回滚，或单条写入遇到数据库错误时，本批状态不可信，整批回滚。
pub(super) struct Poisoned;

/// `Serial` 的写闸与 IMMEDIATE 事务一起持有到批次结束；`Server` 的事务由池连接与行锁隔离。
enum Open {
    Serial(DatabaseTransaction, OwnedMutexGuard<()>),
    Server(SqlTransaction),
}

impl Open {
    fn transaction(&self) -> &DatabaseTransaction {
        match self {
            Open::Serial(transaction, _) => transaction,
            Open::Server(transaction) => transaction,
        }
    }

    async fn end(self, commit: bool) -> Result<(), DbErr> {
        match (self, commit) {
            (Open::Serial(transaction, _writer), true) => transaction.commit().await,
            (Open::Serial(transaction, _writer), false) => transaction.rollback().await,
            (Open::Server(transaction), true) => transaction.commit().await,
            (Open::Server(transaction), false) => transaction.rollback().await,
        }
    }
}

impl SqlTaskStore {
    pub(super) async fn commit_group(&self, mode: GroupMode, batch: Vec<Write>) {
        let Some((open, mut batch)) = self.open_group(mode, batch).await else {
            return;
        };
        let limit = self.item_limit(mode);
        if matches!(mode, GroupMode::Server { .. }) {
            // 并发批次按同一顺序取行锁，避免互相等待成环；图结算连带的 child 行不在此序内，残余死锁由回退重做兜底。
            batch.sort_by_key(lock_order);
        }
        let mut outcomes = Vec::with_capacity(batch.len());
        for write in &batch {
            let Some((outcome, closed)) =
                bounded(limit, self.apply(open.transaction(), write)).await
            else {
                // 语句超过期限没有回复（连接黑洞）：从未发出 COMMIT，丢弃事务由 Drop 限时回滚，连接由回池探测断开。
                drop(open);
                return settle(batch, outcomes, Commit::RolledBack);
            };
            outcomes.push(outcome);
            if closed.is_err() {
                let _ = bounded(limit, open.end(false)).await;
                return match mode {
                    GroupMode::Serial => settle(batch, outcomes, Commit::RolledBack),
                    GroupMode::Server { .. } => self.redo(batch, outcomes).await,
                };
            }
        }
        let commit = match bounded(limit, open.end(true)).await {
            Some(Ok(())) => Commit::Committed,
            Some(Err(error)) => {
                crate::storage::backend::commit_unknown(error);
                Commit::Unknown
            }
            None => Commit::Unknown,
        };
        settle(batch, outcomes, commit);
    }

    /// 自建网络连接池上每项写入、提交与重做的期限：服务端锁等待上限之外再留一个 `connect_timeout`。
    /// 应用传入的池没有回池清理，截断语句会让连接带着事务回池，与逐项提交的路径一样不设期限。
    fn item_limit(&self, mode: GroupMode) -> Option<Duration> {
        match mode {
            GroupMode::Serial => None,
            GroupMode::Server { .. } => self.server_item_limit(),
        }
    }

    pub(super) fn server_item_limit(&self) -> Option<Duration> {
        self.begin_limit.map(|limit| limit + STATEMENT_WAIT)
    }

    /// 等写闸或池连接可能跨过调用方的期限，到这时才判断，调用方已放弃的写入不再占这一轮提交。SQLite 在 BEGIN IMMEDIATE 之前判断，
    /// 之后等 SQLite 写锁的写入已算开始；有行锁时拿到事务之后才判断，等池连接期间到期的写入仍能确定未写入。
    async fn open_group(&self, mode: GroupMode, batch: Vec<Write>) -> Option<(Open, Vec<Write>)> {
        let begun = match mode {
            GroupMode::Serial => {
                let writer = self
                    .serial_writer()
                    .await
                    .expect("serial group commit holds the process write gate");
                let batch = started(batch);
                if batch.is_empty() {
                    return None;
                }
                let options = TransactionOptions {
                    sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
                    ..TransactionOptions::default()
                };
                let begun = self.database.begin_with_options(options).await;
                let begun = begun.map(|transaction| Open::Serial(transaction, writer));
                (
                    begun.map_err(|error| self.acquire_or_unavailable(error)),
                    batch,
                )
            }
            // 整批都是带期限的接纳时 BEGIN 最晚等到其中最晚的期限，调用方都已放弃后不再占着池的排队位置。
            GroupMode::Server { .. } => {
                let deadline = admissions_deadline(&batch);
                let begun = self.begin_gated(None, deadline).await.map(Open::Server);
                (begun, batch)
            }
        };
        let (open, batch) = match begun {
            (Ok(open), batch) => (open, batch),
            (Err(error), batch) => {
                let failed = batch.iter().map(|_| rejected(error)).collect();
                settle(batch, failed, Commit::RolledBack);
                return None;
            }
        };
        let batch = match mode {
            GroupMode::Serial => batch,
            GroupMode::Server { .. } => started(batch),
        };
        if batch.is_empty() {
            let _ = bounded(self.item_limit(mode), open.end(false)).await;
            return None;
        }
        Some((open, batch))
    }

    async fn apply(
        &self,
        transaction: &DatabaseTransaction,
        write: &Write,
    ) -> (Outcome, Result<(), Poisoned>) {
        match write {
            // MySQL 的接纳是清理过期行、插入与读回多条语句；逻辑错误时前面的清理只删改已过期的行，与任何后续接纳的清理相同，随批提交无害。
            Write::Admit(task, by, ..) => {
                let (result, closed) =
                    direct(self.admit_on(transaction, task, by, On::Store).await);
                (Outcome::Admit(result), closed)
            }
            Write::Checkpoint(lease, checkpoint, _) => {
                let (result, closed) =
                    direct(self.checkpoint_on(transaction, *lease, checkpoint).await);
                (Outcome::Flag(result), closed)
            }
            // 图 root 的结算会连带关闭子任务，领取会写多条租约，多条语句必须一起生效或一起撤销。
            Write::Finish(finish, _) => {
                let lease = finish.lease;
                // 非图任务的结算只有一条 UPDATE，数据库会整体撤销失败的单条语句，不需要 savepoint。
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
                    return (Outcome::Flag(result), closed);
                }
                let Ok(savepoint) = transaction.begin().await else {
                    return (
                        Outcome::Flag(Err(TaskStoreError::Unavailable)),
                        Err(Poisoned),
                    );
                };
                let result = self
                    .finish_on(
                        &savepoint,
                        &finish.statement,
                        lease,
                        finish.status,
                        finish.retention,
                    )
                    .await;
                let (result, closed) = close(savepoint, result).await;
                (Outcome::Flag(result), closed)
            }
            Write::Claim(claim, _) => {
                let Ok(savepoint) = transaction.begin().await else {
                    return (
                        Outcome::Claim(Err(TaskStoreError::Unavailable)),
                        Err(Poisoned),
                    );
                };
                let result = self.claim_on(&savepoint, claim).await;
                let (result, closed) = close(savepoint, result).await;
                (Outcome::Claim(result), closed)
            }
        }
    }
}

pub(super) async fn bounded<T>(
    limit: Option<Duration>,
    work: impl Future<Output = T>,
) -> Option<T> {
    match limit {
        None => Some(work.await),
        Some(limit) => tokio::time::timeout(limit, work).await.ok(),
    }
}

fn started(batch: Vec<Write>) -> Vec<Write> {
    batch.into_iter().filter(Write::begin).collect()
}

fn admissions_deadline(batch: &[Write]) -> Option<Instant> {
    batch
        .iter()
        .map(|write| match write {
            Write::Admit(.., deadline) => *deadline,
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .and_then(|deadlines| deadlines.into_iter().max())
}

/// 同一 store 的写入 scope 相同：接纳按幂等键与 id 排在其余写入之后，其余按 task id。
pub(super) fn lock_order(write: &Write) -> (bool, Option<[u8; 32]>, TaskId) {
    match write {
        Write::Admit(task, ..) => (true, task.idempotency, task.id),
        Write::Checkpoint(lease, ..) => (false, None, lease.id),
        Write::Finish(finish, _) => (false, None, finish.lease.id),
        Write::Claim(..) => (false, None, TaskId::from_bytes([0; 16])),
    }
}

/// 失败的单条语句由数据库撤销，逻辑错误只作用于本项；数据库错误后事务状态不可信。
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
