use super::SqlTaskStore;
use super::claim::PreparedClaim;
use super::settlement::Finish;
use crate::task::TaskId;
use crate::task::storage::admit_gate::AdmitGate;
use crate::task::storage::{StoredTask, TaskAdmission, TaskCheckpoint, TaskLease, TaskStoreError};
use crate::task::sync::Arc as SyncArc;
use kxed_core::audit::Stamp;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{OwnedMutexGuard, oneshot};
use tokio::time::Instant;

mod batch;
#[cfg(all(test, feature = "task-sqlite"))]
mod batch_tests;
mod drain;
mod fair;
#[cfg(all(test, feature = "task-sqlite"))]
mod fair_tests;
mod fallback;
mod reply;
#[cfg(all(test, feature = "task-sqlite"))]
mod tests;

/// 每批共用一次事务提交。单项逻辑错误只拒绝该项，数据库错误才回滚整批。
const GROUP_LIMIT: usize = 64;

/// fsync 卡住时调用方超时只丢弃回复端，排队的写入与信封仍占内存；队列按条数与字节封顶，满了直接拒绝。
const QUEUE_ITEMS: usize = 1024;
const QUEUE_BYTES: usize = 16 << 20;
const WRITE_OVERHEAD: usize = 256;
/// 接纳洪泛不能占满队列：结算、检查点与领取至少保留一半条数与字节，并按优先级先于接纳出队。
const ADMIT_ITEMS: usize = QUEUE_ITEMS / 2;
const ADMIT_BYTES: usize = QUEUE_BYTES / 2;

type Reply<T> = oneshot::Sender<Result<T, TaskStoreError>>;

/// `Serial` 用于无行锁后端（进程内写闸下串行开启 `IMMEDIATE` 事务，含领取）；`Server` 用于行锁后端（至多 `lanes` 条连接并发提交，领取不入组）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::task::storage::sql) enum GroupMode {
    Serial,
    Server { lanes: usize },
}

impl GroupMode {
    /// 批次至多占连接池的一半，续租、领取与控制面读取总有连接。
    pub(in crate::task::storage::sql) fn server(max_connections: u32) -> Self {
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

pub(in crate::task::storage::sql) struct GroupCommit {
    mode: GroupMode,
    state: Mutex<State>,
    writer: Arc<tokio::sync::Mutex<()>>,
    fair: fair::Fair,
    pub(super) metrics: Arc<crate::task::storage::GroupCommitMetrics>,
}

struct Queued {
    table_state: Arc<super::TableState>,
    write: Write,
    at: std::time::Instant,
}

#[derive(Default)]
struct State {
    queue: Vec<Queued>,
    bytes: usize,
    admit_items: usize,
    admit_bytes: usize,
    /// 正在锁外分批的条数，避免分批窗口期绕过队列上限。
    in_flight_take_items: usize,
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
        SyncArc<AdmitGate>,
        Option<Instant>,
    ),
    /// 一次 `admit_all` 的全部记录在批次事务里共用一个 savepoint，全成或全不成，提交仍与同批其他写入合并。
    AdmitAll(Box<Admissions>, Reply<Vec<TaskId>>, SyncArc<AdmitGate>),
    Checkpoint(TaskLease, TaskCheckpoint, Reply<bool>),
    Finish(Box<Finish>, Reply<bool>),
    Release(TaskLease, Reply<bool>),
    Claim(PreparedClaim, Reply<Vec<StoredTask>>),
}

/// 一批已校验、已取得写入者的接纳；`witness` 是结果未知时报告的 id。
pub(in crate::task::storage::sql) struct Admissions {
    pub(in crate::task::storage::sql) tasks: Vec<TaskAdmission>,
    pub(in crate::task::storage::sql) stamps: Vec<Stamp>,
    pub(in crate::task::storage::sql) deadline: Instant,
    pub(in crate::task::storage::sql) witness: TaskId,
}

/// 入组的 `admit_all` 至多这么多条：更大的批单独开事务，不在接纳队列里占满字节额度。
pub(in crate::task::storage::sql) const ADMIT_ALL_ROWS: usize = GROUP_LIMIT;

impl Write {
    fn admits(&self) -> bool {
        matches!(self, Write::Admit(..) | Write::AdmitAll(..))
    }

    fn weight(&self) -> usize {
        WRITE_OVERHEAD
            + match self {
                Write::Admit(task, ..) => task.input.len(),
                Write::AdmitAll(all, ..) => all.tasks.iter().map(|task| task.input.len()).sum(),
                Write::Checkpoint(_, checkpoint, _) => checkpoint.input.len(),
                Write::Finish(finish, _) => finish.bytes,
                Write::Claim(..) | Write::Release(..) => 0,
            }
    }

    /// 结算与交还租约优先，其次是检查点和领取，接纳最后。
    fn priority(&self) -> u8 {
        match self {
            Write::Finish(..) | Write::Release(..) => 0,
            Write::Checkpoint(..) => 1,
            Write::Claim(..) => 2,
            Write::Admit(..) | Write::AdmitAll(..) => 3,
        }
    }

    /// 取得事务后判定写入项是否执行，跳过调用方已放弃的项；接纳通过 CAS 抢占开始标记，抢占成功则后续仅可能返回 `CommitUnknown`，失败说明调用方已按「未写入」返回。
    fn begin(&self) -> bool {
        match self {
            Write::Admit(_, _, reply, gate, _) => !reply.is_closed() && gate.begin(),
            Write::AdmitAll(_, reply, gate) => !reply.is_closed() && gate.begin(),
            Write::Checkpoint(_, _, reply) | Write::Finish(_, reply) | Write::Release(_, reply) => {
                !reply.is_closed()
            }
            Write::Claim(_, reply) => !reply.is_closed(),
        }
    }
}

/// 等待期间被丢弃或到期时，若写入仍未开始就标记取消；已取消的写入出队时被跳过。
struct Waiting(SyncArc<AdmitGate>);

impl Waiting {
    fn cancel(&self) -> bool {
        self.0.cancel()
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl GroupCommit {
    pub(in crate::task::storage::sql) fn new(mode: GroupMode) -> Self {
        let metrics = Arc::<crate::task::storage::GroupCommitMetrics>::default();
        metrics.set_lanes(mode.lanes());
        Self {
            mode,
            state: Mutex::default(),
            writer: Arc::default(),
            fair: fair::Fair::default(),

            metrics,
        }
    }

    /// 有行锁的数据库由行锁排队，只有 SQLite 的单写锁需要让出。
    pub(in crate::task::storage::sql) fn share_file(&self) {
        if self.mode == GroupMode::Serial {
            self.fair.share();
        }
    }

    /// 无行锁后端先在进程内按 FIFO 排队获取写闸再申请数据库写锁，避免 busy handler 退避轮询饿死；行锁后端直接由行锁互斥。
    pub(in crate::task::storage::sql) async fn serial_writer(&self) -> Option<OwnedMutexGuard<()>> {
        match self.mode {
            GroupMode::Serial => Some(self.writer.clone().lock_owned().await),
            GroupMode::Server { .. } => None,
        }
    }

    /// 有行锁时领取按 `SKIP LOCKED` 跳过并发领取者，入组会让领取排在整批写入之后。
    pub(in crate::task::storage::sql) fn claims(&self) -> bool {
        self.mode == GroupMode::Serial
    }
}

impl SqlTaskStore {
    pub(in crate::task::storage::sql) async fn grouped_admit(
        &self,
        group: &Arc<GroupCommit>,
        task: TaskAdmission,
        by: Stamp,
        deadline: Option<Instant>,
    ) -> Result<TaskId, TaskStoreError> {
        let id = task.id;
        let (reply, mut outcome) = oneshot::channel();
        let state = AdmitGate::new();
        self.enqueue(
            group,
            Write::Admit(Box::new(task), by, reply, state.clone(), deadline),
        )?;
        let waiting = Waiting(state);
        let result = match deadline {
            None => outcome.await,
            Some(deadline) => match tokio::time::timeout_at(deadline, &mut outcome).await {
                Ok(result) => result,
                // 到期时写入若尚未出队则直接取消并确认未写入；已开始执行的写入按 CommitUnknown 返回。
                Err(_) if waiting.cancel() => return Err(TaskStoreError::Overloaded),
                Err(_) => return Err(TaskStoreError::CommitUnknown(id)),
            },
        };
        result.unwrap_or(Err(TaskStoreError::CommitUnknown(id)))
    }

    pub(in crate::task::storage::sql) async fn grouped_admit_all(
        &self,
        group: &Arc<GroupCommit>,
        all: Admissions,
    ) -> Result<Vec<TaskId>, TaskStoreError> {
        let (witness, deadline) = (all.witness, all.deadline);
        let (reply, mut outcome) = oneshot::channel();
        let state = AdmitGate::new();
        self.enqueue(group, Write::AdmitAll(Box::new(all), reply, state.clone()))?;
        let waiting = Waiting(state);
        match tokio::time::timeout_at(deadline, &mut outcome).await {
            Ok(result) => result.unwrap_or(Err(TaskStoreError::CommitUnknown(witness))),
            Err(_) if waiting.cancel() => Err(TaskStoreError::Overloaded),
            Err(_) => Err(TaskStoreError::CommitUnknown(witness)),
        }
    }

    pub(in crate::task::storage::sql) async fn grouped_checkpoint(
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

    pub(super) async fn release_record(&self, lease: TaskLease) -> Result<bool, TaskStoreError> {
        let Some(group) = self
            .driver
            .release_group()
            .filter(|group| matches!(group.mode, GroupMode::Server { .. }))
        else {
            return self.release_lease(lease).await;
        };
        let (reply, outcome) = oneshot::channel();
        if self.enqueue(group, Write::Release(lease, reply)).is_err() {
            return self.release_lease(lease).await;
        }
        outcome
            .await
            .unwrap_or(Err(TaskStoreError::CommitUnknown(lease.id)))
    }

    pub(in crate::task::storage::sql) async fn grouped_finish(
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

    pub(in crate::task::storage::sql) async fn grouped_claim(
        &self,
        group: &Arc<GroupCommit>,
        claim: PreparedClaim,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        let (reply, outcome) = oneshot::channel();
        self.enqueue(group, Write::Claim(claim, reply))?;
        outcome.await.unwrap_or(Err(TaskStoreError::Unavailable))
    }

    /// 批次在独立任务中执行，避免调用方超时取消中断在途事务；空队列始终放行单条写入，使达单条上限的信封不被队列字节上限永久拒绝。
    fn enqueue(&self, group: &Arc<GroupCommit>, write: Write) -> Result<(), TaskStoreError> {
        let weight = write.weight();
        let admit = write.admits();
        let start = {
            let mut state = group.state.lock().unwrap_or_else(PoisonError::into_inner);
            let total_items = state.queue.len() + state.in_flight_take_items;
            let queue_full = total_items >= QUEUE_ITEMS
                || (total_items > 0 && state.bytes + weight > QUEUE_BYTES);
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
            state.queue.push(Queued {
                table_state: self.table_state.clone(),
                write,
                at: std::time::Instant::now(),
            });
            let start = state.running < group.mode.lanes();
            state.running += usize::from(start);
            group.metrics.set_busy(state.running);
            start
        };
        if start {
            tokio::spawn(drain::drain(self.clone(), group.clone()));
        }
        Ok(())
    }
}
