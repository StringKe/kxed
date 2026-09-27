use crate::storage::sql::claim::PreparedClaim;
use crate::storage::sql::settlement::Finish;
use crate::storage::sql::SqlTaskStore;
use crate::storage::{StoredTask, TaskAdmission, TaskCheckpoint, TaskLease, TaskStoreError};
use crate::TaskId;
use kxed_core::audit::Stamp;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{oneshot, OwnedMutexGuard};

mod batch;

/// SQLite 同一时刻只有一个写者。领取、接纳、开始检查点与结算若各自提交，每个 Task 要付多次 fsync。
/// 合并后一轮只提交一次；单项的逻辑错误只作用于该项，数据库错误才让整批回滚。
const GROUP_LIMIT: usize = 64;

type Reply<T> = oneshot::Sender<Result<T, TaskStoreError>>;

#[derive(Default)]
pub(in crate::storage::sql) struct GroupCommit {
    state: Mutex<State>,
    writer: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct State {
    queue: Vec<Write>,
    running: bool,
}

enum Write {
    Admit(TaskAdmission, Stamp, Reply<TaskId>),
    Checkpoint(TaskLease, TaskCheckpoint, Reply<bool>),
    Finish(Box<Finish>, Reply<bool>),
    Claim(PreparedClaim, Reply<Vec<StoredTask>>),
}

impl GroupCommit {
    /// 进程内写入按 FIFO 排队后再向 SQLite 要写锁；busy handler 的退避轮询会让一方反复错过锁。
    pub(in crate::storage::sql) async fn writer(&self) -> OwnedMutexGuard<()> {
        self.writer.clone().lock_owned().await
    }
}

impl SqlTaskStore {
    pub(in crate::storage::sql) async fn grouped_admit(
        &self,
        group: &Arc<GroupCommit>,
        task: TaskAdmission,
        by: Stamp,
    ) -> Result<TaskId, TaskStoreError> {
        let id = task.id;
        let (reply, outcome) = oneshot::channel();
        self.enqueue(group, Write::Admit(task, by, reply));
        outcome
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
    }

    pub(in crate::storage::sql) async fn grouped_checkpoint(
        &self,
        group: &Arc<GroupCommit>,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> Result<bool, TaskStoreError> {
        let (reply, outcome) = oneshot::channel();
        self.enqueue(group, Write::Checkpoint(lease, checkpoint, reply));
        outcome
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(lease.id)))
    }

    pub(in crate::storage::sql) async fn grouped_finish(
        &self,
        group: &Arc<GroupCommit>,
        finish: Finish,
    ) -> Result<bool, TaskStoreError> {
        let id = finish.lease.id;
        let (reply, outcome) = oneshot::channel();
        self.enqueue(group, Write::Finish(Box::new(finish), reply));
        outcome
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
    }

    pub(in crate::storage::sql) async fn grouped_claim(
        &self,
        group: &Arc<GroupCommit>,
        claim: PreparedClaim,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        let (reply, outcome) = oneshot::channel();
        self.enqueue(group, Write::Claim(claim, reply));
        outcome.await.unwrap_or(Err(TaskStoreError::Unavailable))
    }

    /// 批次在独立 task 中执行：调用方超时或被取消不会中断已经开始的事务，也不会连累同批写入。
    fn enqueue(&self, group: &Arc<GroupCommit>, write: Write) {
        let start = {
            let mut state = group.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.queue.push(write);
            !std::mem::replace(&mut state.running, true)
        };
        if start {
            tokio::spawn(drain(self.clone(), group.clone()));
        }
    }
}

async fn drain(store: SqlTaskStore, group: Arc<GroupCommit>) {
    let mut running = Running {
        group: group.clone(),
        armed: true,
    };
    loop {
        let batch = {
            let mut state = group.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.queue.is_empty() {
                state.running = false;
                running.armed = false;
                return;
            }
            let take = state.queue.len().min(GROUP_LIMIT);
            state.queue.drain(..take).collect::<Vec<_>>()
        };
        store.commit_group(batch).await;
    }
}

/// drain 因 panic 或 runtime 关闭被丢弃时清除运行标记，下一次写入会重新拉起 drain。
struct Running {
    group: Arc<GroupCommit>,
    armed: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.armed {
            self.group
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .running = false;
        }
    }
}
