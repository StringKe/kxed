use crate::task::capacity::{CapacityLease, CapacityPool};
use crate::task::entry::{Entry, WorkItem};
use crate::task::registry::ErasedReducer;
use crate::task::runtime::RuntimeShared;
use crate::task::{
    ChildKey, IdempotencyKey, MapReport, RetryPolicy, TaskAffinity, TaskCtx, TaskMode, TaskOrigin,
    TaskStatus,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex, Weak};
use std::time::SystemTime;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

mod admission;
pub(crate) mod result;
mod types;
pub(crate) use admission::GraphEmitter;
pub(crate) use result::{store as store_child_result, ChildResult, ChildResultInput};
pub(crate) use types::{tally, ChildFailureClass, ChildId, ChildWork, MapperExecution};
pub(crate) use types::{MapperJob, ReducerJob};

struct RetryChild {
    due: Instant,
    work: ChildWork,
}

struct GraphState {
    sealed: bool,
    closed: bool,
    mapper_done: bool,
    reduce_started: bool,
    reducer: Option<Box<dyn ErasedReducer>>,
    next_ordinal: u32,
    settled_prefix: u32,
    reduce_next: u32,
    keys: HashSet<ChildKey>,
    ready: BTreeMap<u32, ChildWork>,
    retry: Vec<RetryChild>,
    running: HashSet<u32>,
    terminal: BTreeSet<u32>,
    outcomes: BTreeMap<u32, ChildResult>,
    report: MapReport,
}

pub(crate) struct GraphRoot {
    pub entry: Arc<Entry>,
    pub mode: TaskMode,
    pub origin: TaskOrigin,
    pub deadline: Option<Instant>,
    pub context_deadline: Option<SystemTime>,
    pub retry: RetryPolicy,
    pub idempotency_key: Option<IdempotencyKey>,
    /// root 声明的亲和沿用到全部 child，避免同属一个实体的分片状态散回集群。
    pub affinity: Option<TaskAffinity>,
    pub result_limit: usize,
    pub shared: Weak<RuntimeShared>,
    pub app: kxed_core::AppCtx,
    pub drain_token: crate::task::CancellationToken,
    pub actor: kxed_core::audit::Actor,
    in_flight: Arc<Semaphore>,
    root_pool: CapacityPool,
    reorder_window: u32,
    /// root 生命周期内累计接纳的 child 上限；`root_pool` 只约束同时占位的预算，Map child 终态即释放，靠此上限约束 `keys` 大小。
    per_root_children: u32,
    root_payload_lease: Mutex<Option<CapacityLease>>,
    /// mapper 的执行位：emit 等容量时交还，已接纳的 child 才能在同一组执行位上运行。
    mapper_execution: Mutex<Option<OwnedSemaphorePermit>>,
    state: Mutex<GraphState>,
}

impl GraphRoot {
    pub fn new(
        shared: &Arc<RuntimeShared>,
        entry: Arc<Entry>,
        work: WorkItem,
    ) -> (Arc<Self>, MapperJob) {
        let WorkItem {
            payload,
            runner,
            origin,
            deadline,
            context_deadline,
            retry,
            idempotency_key,
            affinity,
            result_limit,
            payload_lease,
            actor,
            ..
        } = work;
        let mode = runner.mode();
        let root = Arc::new(Self {
            entry,
            mode,
            origin,
            deadline,
            context_deadline,
            retry,
            idempotency_key,
            affinity,
            result_limit,
            shared: Arc::downgrade(shared),
            app: shared.app.clone(),
            drain_token: shared.current_drain_token(),
            actor,
            in_flight: Arc::new(Semaphore::new(shared.settings.map_per_root_in_flight)),
            root_pool: CapacityPool::new(
                shared.settings.map_per_root_children,
                shared.settings.map_per_root_bytes,
            ),
            reorder_window: shared.settings.map_reorder_window as u32,
            per_root_children: u32::try_from(shared.settings.map_per_root_children)
                .unwrap_or(u32::MAX),
            root_payload_lease: Mutex::new(Some(payload_lease)),
            mapper_execution: Mutex::new(None),
            state: Mutex::new(GraphState {
                sealed: false,
                closed: false,
                mapper_done: false,
                reduce_started: false,
                reducer: None,
                next_ordinal: 0,
                settled_prefix: 0,
                reduce_next: 0,
                keys: HashSet::new(),
                ready: BTreeMap::new(),
                retry: Vec::new(),
                running: HashSet::new(),
                terminal: BTreeSet::new(),
                outcomes: BTreeMap::new(),
                report: MapReport::default(),
            }),
        });
        let job = MapperJob {
            root: root.clone(),
            runner,
            payload,
        };
        (root, job)
    }

    pub fn task_context(&self, mode: TaskMode, attempt: u32) -> TaskCtx {
        TaskCtx {
            id: self.entry.id,
            attempt,
            mode,
            origin: self.origin.clone(),
            deadline: self.context_deadline,
            cancellation: self.entry.cancellation.clone(),
            drain: self.drain_token.clone(),
            idempotency_key: self.idempotency_key.clone(),
            app: crate::task::context::deadline::app_until(&self.app, self.context_deadline),
            actor: self.actor.clone(),
            attempt_control: None,
            heartbeat_suppressed: self.entry.heartbeat_suppressed_flag(),
        }
    }

    pub fn is_sealed(&self) -> bool {
        self.lock().sealed
    }

    pub fn in_flight_children(&self) -> usize {
        let state = self.lock();
        state.running.len() + state.ready.len() + state.retry.len()
    }

    pub fn mapper_done(&self, reducer: Option<Box<dyn ErasedReducer>>) {
        self.root_payload_lease
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        let mut state = self.lock();
        if state.closed {
            return;
        }
        state.mapper_done = true;
        state.reducer = reducer;
        drop(state);
        self.entry.begin_waiting_children();
        self.notify();
    }

    pub fn take_child(&self, now: Instant) -> Option<ChildWork> {
        let mut state = self.lock();
        if state.closed {
            return None;
        }
        let mut index = 0;
        while index < state.retry.len() {
            if state.retry[index].due <= now {
                let retry = state.retry.swap_remove(index);
                state.ready.insert(retry.work.id.ordinal, retry.work);
            } else {
                index += 1;
            }
        }
        let ordinal = *state.ready.first_key_value()?.0;
        let limit = state.settled_prefix.saturating_add(self.reorder_window);
        if ordinal >= limit {
            return None;
        }
        let permit = self.in_flight.clone().try_acquire_owned().ok()?;
        let mut work = state.ready.remove(&ordinal)?;
        state.running.insert(ordinal);
        work.in_flight = Some(permit);
        Some(work)
    }

    pub fn retry_child(&self, due: Instant, mut work: ChildWork) {
        work.in_flight.take();
        let mut state = self.lock();
        state.running.remove(&work.id.ordinal);
        if !state.closed {
            state.retry.push(RetryChild { due, work });
        }
        drop(state);
        self.notify();
    }

    pub fn finish_child(
        &self,
        id: ChildId,
        attempt: u32,
        status: TaskStatus,
        failure: ChildFailureClass,
        result: ChildResult,
    ) {
        let mut state = self.lock();
        state.running.remove(&id.ordinal);
        if state.closed {
            return;
        }
        state.report.attempts = state
            .report
            .attempts
            .saturating_add(attempt.saturating_add(1));
        if !types::tally(&mut state.report, status, failure) {
            debug_assert!(false, "graph child completion must be terminal");
            let _ = types::tally(&mut state.report, TaskStatus::Lost, failure);
        }
        let ordinal = id.ordinal;
        state.terminal.insert(ordinal);
        if self.mode == TaskMode::MapReduce {
            state.outcomes.insert(ordinal, result);
        }
        loop {
            let prefix = state.settled_prefix;
            if !state.terminal.remove(&prefix) {
                break;
            }
            state.settled_prefix += 1;
        }
        drop(state);
        self.notify();
    }

    pub fn take_reducer(self: &Arc<Self>) -> Option<ReducerJob> {
        let mut state = self.lock();
        if state.closed
            || !state.mapper_done
            || !state.sealed
            || !all_terminal(&state)
            || self.mode != TaskMode::MapReduce
            || state.reduce_started
        {
            return None;
        }
        let reducer = state.reducer.take()?;
        state.reduce_started = true;
        drop(state);
        self.entry.begin_reducing();
        Some(ReducerJob {
            root: self.clone(),
            reducer,
        })
    }

    pub fn map_report_if_ready(&self) -> Option<MapReport> {
        let state = self.lock();
        (!state.closed
            && state.mapper_done
            && state.sealed
            && self.mode == TaskMode::Map
            && all_terminal(&state))
        .then_some(state.report)
    }

    pub fn next_timer(&self) -> Option<Instant> {
        let state = self.lock();
        let retry = state.retry.iter().map(|retry| retry.due).min();
        [self.deadline, retry].into_iter().flatten().min()
    }

    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.ready.clear();
        state.retry.clear();
        state.outcomes.clear();
        state.reducer.take();
        drop(state);
        self.root_payload_lease
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        self.release_execution();
        self.entry.cancellation.cancel();
    }

    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    fn notify(&self) {
        if let Some(shared) = self.shared.upgrade() {
            shared.notify.notify_one();
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, GraphState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }
}

fn all_terminal(state: &GraphState) -> bool {
    let terminal = state.report.succeeded
        + state.report.failed
        + state.report.cancelled
        + state.report.deadline_exceeded
        + state.report.lost;
    terminal == state.report.accepted
}
