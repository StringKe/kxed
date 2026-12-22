use super::{Completed, Dispatcher};
use crate::task::durable::claim;
use crate::task::runtime::{InflightGuard, RuntimeShared};
use crate::task::storage::{TaskClaim, MAX_STORE_CLAIM_BATCH};
use crate::task::DEFAULT_TASK_QUEUE;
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

/// 本进程消费的每个队列（配置过或声明过）一条 lane，未单独配置的 `default` 也是一条；图 root 共用最后一条。
pub(super) fn lanes(shared: &RuntimeShared) -> Vec<Lane> {
    let settings = &shared.settings;
    let normal = if shared.adapter.allows_local_execution() {
        settings
            .concurrency
            .min(settings.ready_items)
            .min(settings.result_items)
    } else {
        0
    };
    let graph = if settings.scheduling_enabled {
        settings.result_items
    } else {
        0
    };
    let mut lanes = Vec::new();
    if settings.queue(DEFAULT_TASK_QUEUE).is_none() {
        lanes.push(Lane::new(Some(DEFAULT_TASK_QUEUE.to_owned()), normal));
    }
    for (queue, _) in shared.queue_slots.consumed() {
        lanes.push(Lane::new(Some(queue), normal));
    }
    lanes.push(Lane::new(None, graph));
    lanes
}

impl Dispatcher {
    pub(super) fn start_claim(&mut self, index: usize) {
        let shared = &self.shared;
        let lane = &self.lanes[index];
        let graph = lane.graph;
        // 队列并发可以在运行期调整，每次领取按当前上限计算；暂停的队列名额为 0，不发起领取。
        let capacity = match &lane.queue {
            Some(queue) => lane.capacity.min(shared.queue_slots.limit(queue)),
            None => lane.capacity,
        };
        let available = capacity.saturating_sub(lane.active).min(match &lane.queue {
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
            && !shared.is_task_draining()
            && !declarations.is_empty()
            && available > 0
        {
            let inflight = InflightGuard::new(shared.inflight.clone(), shared.idle.clone());
            let limit = available.min(MAX_STORE_CLAIM_BATCH);
            let request = TaskClaim {
                owner: self.owner,
                limits: self.registry.claim_limits(&declarations),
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
                    _in_flight: inflight,
                }
            }));
            self.lanes[index].claiming = true;
        }
        drop(admission);
        self.lanes[index].next_claim =
            Instant::now() + self.shared.settings.storage_poll_interval();
    }
}
