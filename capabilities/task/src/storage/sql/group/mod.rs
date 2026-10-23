use super::claim::PreparedClaim;
use super::settlement::Finish;
use super::SqlTaskStore;
use crate::storage::{StoredTask, TaskAdmission, TaskCheckpoint, TaskLease, TaskStoreError};
use crate::TaskId;
use kxed_core::audit::Stamp;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{oneshot, OwnedMutexGuard};
use tokio::time::Instant;

mod batch;
mod fallback;
mod reply;
#[cfg(all(test, feature = "storage-sqlite"))]
mod tests;

/// 接纳、开始检查点与结算若各自提交，每个 Task 要付多次提交 fsync。合并后一轮只提交一次；
/// 单项的逻辑错误只作用于该项，数据库错误才让整批回滚。
const GROUP_LIMIT: usize = 64;

/// fsync 卡住时调用方超时只丢弃回复端，排队的写入与信封仍占内存；队列按条数与字节封顶，满了直接拒绝。
const QUEUE_ITEMS: usize = 1024;
const QUEUE_BYTES: usize = 16 << 20;
const WRITE_OVERHEAD: usize = 256;
/// 接纳洪泛不能占满队列：结算、检查点与领取至少保留一半条数与字节，并按优先级先于接纳出队。
const ADMIT_ITEMS: usize = QUEUE_ITEMS / 2;
const ADMIT_BYTES: usize = QUEUE_BYTES / 2;

const QUEUED: u8 = 0;
const STARTED: u8 = 1;
const CANCELLED: u8 = 2;

type Reply<T> = oneshot::Sender<Result<T, TaskStoreError>>;

/// `Serial` 用于没有行锁的数据库：同一时刻一个写者，批次在进程内写闸下开 IMMEDIATE 事务，领取也入组。
/// `Server` 用于有行锁的数据库：至多 `lanes` 个批次各占一条池连接并发提交，领取不入组。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::storage::sql) enum GroupMode {
    Serial,
    Server { lanes: usize },
}

impl GroupMode {
    /// 批次至多占连接池的一半，续租、领取与控制面读取总有连接。
    pub(in crate::storage::sql) fn server(max_connections: u32) -> Self {
        Self::Server {
            lanes: (max_connections as usize / 2).max(1),
        }
    }

    fn lanes(self) -> usize {
        match self {
            Self::Serial => 1,
            Self::Server { lanes } => lanes,
        }
    }
}

pub(in crate::storage::sql) struct GroupCommit {
    mode: GroupMode,
    state: Mutex<State>,
    writer: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct State {
    queue: Vec<Write>,
    bytes: usize,
    admit_items: usize,
    admit_bytes: usize,
    running: usize,
    /// 用例的进度见证：drain 已从队列取走的写入总数。
    #[cfg(test)]
    dequeued: usize,
}

enum Write {
    /// 最后一项是调用方的期限。
    Admit(
        Box<TaskAdmission>,
        Stamp,
        Reply<TaskId>,
        Arc<AtomicU8>,
        Option<Instant>,
    ),
    Checkpoint(TaskLease, TaskCheckpoint, Reply<bool>),
    Finish(Box<Finish>, Reply<bool>),
    Claim(PreparedClaim, Reply<Vec<StoredTask>>),
}

impl Write {
    fn weight(&self) -> usize {
        WRITE_OVERHEAD
            + match self {
                Write::Admit(task, ..) => task.input.len(),
                Write::Checkpoint(_, checkpoint, _) => checkpoint.input.len(),
                Write::Finish(finish, _) => finish.bytes,
                Write::Claim(..) => 0,
            }
    }

    /// 出队优先级：结算释放执行槽与结果，检查点与领取推进已接纳的任务，接纳最后。
    fn priority(&self) -> u8 {
        match self {
            Write::Finish(..) => 0,
            Write::Checkpoint(..) => 1,
            Write::Claim(..) => 2,
            Write::Admit(..) => 3,
        }
    }

    /// 拿到事务后决定是否执行。调用方已放弃的写入不再执行：领取若照常写入租约，没有人会释放它们；
    /// 接纳以 CAS 抢占开始标记，抢到后调用方只能得到 `CommitUnknown`，抢不到说明调用方已按“未写入”返回。
    fn begin(&self) -> bool {
        match self {
            Write::Admit(_, _, reply, state, _) => {
                !reply.is_closed()
                    && state
                        .compare_exchange(QUEUED, STARTED, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
            }
            Write::Checkpoint(_, _, reply) | Write::Finish(_, reply) => !reply.is_closed(),
            Write::Claim(_, reply) => !reply.is_closed(),
        }
    }
}

/// 等待期间被丢弃或到期时，若写入仍未开始就标记取消；已取消的写入出队时被跳过。
struct Waiting(Arc<AtomicU8>);

impl Waiting {
    fn cancel(&self) -> bool {
        self.0
            .compare_exchange(QUEUED, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl GroupCommit {
    pub(in crate::storage::sql) fn new(mode: GroupMode) -> Self {
        Self {
            mode,
            state: Mutex::default(),
            writer: Arc::default(),
        }
    }

    /// 没有行锁的数据库在进程内按 FIFO 排队后再向数据库要写锁；busy handler 的退避轮询会让一方反复错过锁。
    /// 有行锁的数据库由行锁互斥，不经进程内写闸。
    pub(in crate::storage::sql) async fn serial_writer(&self) -> Option<OwnedMutexGuard<()>> {
        match self.mode {
            GroupMode::Serial => Some(self.writer.clone().lock_owned().await),
            GroupMode::Server { .. } => None,
        }
    }

    /// 有行锁时领取按 `SKIP LOCKED` 跳过并发领取者，入组会让领取排在整批写入之后。
    pub(in crate::storage::sql) fn claims(&self) -> bool {
        self.mode == GroupMode::Serial
    }
}

impl SqlTaskStore {
    pub(in crate::storage::sql) async fn grouped_admit(
        &self,
        group: &Arc<GroupCommit>,
        task: TaskAdmission,
        by: Stamp,
        deadline: Option<Instant>,
    ) -> Result<TaskId, TaskStoreError> {
        let id = task.id;
        let (reply, mut outcome) = oneshot::channel();
        let state = Arc::new(AtomicU8::new(QUEUED));
        self.enqueue(
            group,
            Write::Admit(Box::new(task), by, reply, state.clone(), deadline),
        )?;
        let waiting = Waiting(state);
        let result = match deadline {
            None => outcome.await,
            Some(deadline) => match tokio::time::timeout_at(deadline, &mut outcome).await {
                Ok(result) => result,
                // 到期时写入若还没出队，它不会再被执行，可以确定未写入；已开始的写入结果只能按未知处理。
                Err(_) if waiting.cancel() => return Err(TaskStoreError::Overloaded),
                Err(_) => return Err(TaskStoreError::CommitUnknown(id)),
            },
        };
        result.unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
    }

    pub(in crate::storage::sql) async fn grouped_checkpoint(
        &self,
        group: &Arc<GroupCommit>,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> Result<bool, TaskStoreError> {
        let (reply, outcome) = oneshot::channel();
        self.enqueue(group, Write::Checkpoint(lease, checkpoint, reply))?;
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
        self.enqueue(group, Write::Finish(Box::new(finish), reply))?;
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
        self.enqueue(group, Write::Claim(claim, reply))?;
        outcome.await.unwrap_or(Err(TaskStoreError::Unavailable))
    }

    /// 批次在独立 task 中执行：调用方超时或被取消不会中断已经开始的事务，也不会连累同批写入。
    /// 空队列总接纳一条写入，单条上限的信封不会因字节上限永远被拒。
    fn enqueue(&self, group: &Arc<GroupCommit>, write: Write) -> Result<(), TaskStoreError> {
        let weight = write.weight();
        let admit = matches!(write, Write::Admit(..));
        let start = {
            let mut state = group.state.lock().unwrap_or_else(PoisonError::into_inner);
            let queue_full = state.queue.len() >= QUEUE_ITEMS
                || (!state.queue.is_empty() && state.bytes + weight > QUEUE_BYTES);
            let admit_full = admit
                && (state.admit_items >= ADMIT_ITEMS
                    || (state.admit_items > 0 && state.admit_bytes + weight > ADMIT_BYTES));
            if queue_full || admit_full {
                // 后台执行面把 `Unavailable` 当作可重试的存储故障；只有提交方能感知的接纳才用 `Overloaded`。
                return Err(if admit {
                    TaskStoreError::Overloaded
                } else {
                    TaskStoreError::Unavailable
                });
            }
            state.bytes += weight;
            if admit {
                state.admit_items += 1;
                state.admit_bytes += weight;
            }
            state.queue.push(write);
            let start = state.running < group.mode.lanes();
            state.running += usize::from(start);
            start
        };
        if start {
            tokio::spawn(drain(self.clone(), group.clone()));
        }
        Ok(())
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
                state.running -= 1;
                running.armed = false;
                return;
            }
            // 稳定排序：同优先级仍按入队顺序。
            state.queue.sort_by_key(Write::priority);
            let take = state.queue.len().min(GROUP_LIMIT);
            let batch = state.queue.drain(..take).collect::<Vec<_>>();
            #[cfg(test)]
            {
                state.dequeued += take;
            }
            state.bytes -= batch.iter().map(Write::weight).sum::<usize>();
            for write in &batch {
                if matches!(write, Write::Admit(..)) {
                    state.admit_items -= 1;
                    state.admit_bytes -= write.weight();
                }
            }
            batch
        };
        store.commit_group(group.mode, batch).await;
    }
}

/// drain 因 panic 或 runtime 关闭被丢弃时归还运行名额，下一次写入会重新拉起 drain。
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
                .running -= 1;
        }
    }
}
