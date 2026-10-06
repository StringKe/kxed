use super::{Completed, Dispatcher};
use crate::durable::claim;
use crate::runtime::{InflightGuard, RuntimeShared};
use crate::storage::{TaskClaim, MAX_STORE_CLAIM_BATCH};
use crate::DEFAULT_TASK_QUEUE;
use std::sync::atomic::Ordering;
use tokio::time::Instant;

/// 一条领取 lane：一个队列的 Normal 声明或全部图 root 声明，各自的执行容量、在飞数与下次领取时刻。
pub(super) struct Lane {
    pub graph: bool,
    /// Normal lane 领取的队列；图 lane 为 `None`。
    queue: Option<String>,
    pub capacity: usize,
    pub active: usize,
    pub claiming: bool,
    pub next_claim: Instant,
    pub backoff_until: Instant,
}

impl Lane {
    fn new(queue: Option<String>, capacity: usize) -> Self {
        Self {
            graph: queue.is_none(),
            queue,
            capacity,
            active: 0,
            claiming: false,
            next_claim: Instant::now(),
            backoff_until: Instant::now(),
        }
    }

    /// 跨进程提示位图里的 lane 编号：0 是普通声明，1 是图 root。
    pub fn signal(&self) -> usize {
        usize::from(self.graph)
    }

    pub fn back_off(&mut self, backoff: std::time::Duration) {
        self.backoff_until = Instant::now() + backoff;
        self.next_claim = self.backoff_until;
    }
}

/// 本进程消费的每个队列一条 lane，未单独配置的 `default` 也是一条；图 root 共用最后一条。
pub(super) fn lanes(shared: &RuntimeShared) -> Vec<Lane> {
    let settings = &shared.settings;
    let normal = if shared.adapter.local_execution_allowed() {
        settings
            .running_concurrency
            .min(settings.ready_items)
            .min(settings.result_items)
    } else {
        0
    };
    let mut lanes = Vec::new();
    if settings.queue(DEFAULT_TASK_QUEUE).is_none() {
        lanes.push(Lane::new(Some(DEFAULT_TASK_QUEUE.to_owned()), normal));
    }
    for queue in settings.queues.iter().filter(|queue| queue.consume) {
        let capacity = normal.min(queue.concurrency);
        lanes.push(Lane::new(Some(queue.name.clone()), capacity));
    }
    lanes.push(Lane::new(None, settings.result_items));
    lanes
}

impl Dispatcher {
    pub(super) fn start_claim(&mut self, index: usize) {
        let shared = &self.shared;
        let lane = &self.lanes[index];
        let graph = lane.graph;
        let available = lane
            .capacity
            .saturating_sub(lane.active)
            .min(match &lane.queue {
                Some(queue) => shared
                    .available_execution()
                    .min(shared.queue_slots.available(queue)),
                None if shared.settings.scheduling_enabled => MAX_STORE_CLAIM_BATCH,
                None => 0,
            });
        if lane.claiming || available == 0 || Instant::now() < lane.next_claim {
            return;
        }
        let (declarations, reserved_bytes) = match &lane.queue {
            Some(queue) => (self.registry.queue_declarations(queue), 0),
            None => self.registry.stored_graph_claim(&shared.settings),
        };
        let memory: Vec<_> = if graph && !declarations.is_empty() {
            (0..available.min(MAX_STORE_CLAIM_BATCH))
                .map_while(|_| shared.graph_bytes_pool.try_acquire(reserved_bytes))
                .collect()
        } else {
            Vec::new()
        };
        let available = if graph { memory.len() } else { available };
        let admission = shared
            .admission
            .read()
            .unwrap_or_else(|error| error.into_inner());
        if shared.is_activated()
            && shared.external_open.load(Ordering::Acquire)
            && !declarations.is_empty()
            && available > 0
        {
            let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
            let limit = available.min(MAX_STORE_CLAIM_BATCH);
            let request = TaskClaim {
                owner: self.owner,
                declarations,
                limit,
                lease_for: shared.settings.storage_lease_duration,
            };
            let store = self.store.clone();
            let shared = shared.clone();
            let releases = self.releases.clone();
            self.pending.push(Box::pin(async move {
                let started = Instant::now();
                let result = claim::claim(&shared, &store, request, &releases).await;
                Completed::Claimed {
                    lane: index,
                    limit,
                    memory,
                    result,
                    started,
                    _inflight: inflight,
                }
            }));
            self.lanes[index].claiming = true;
        }
        drop(admission);
        self.lanes[index].next_claim =
            Instant::now() + self.shared.settings.storage_poll_interval();
    }
}
