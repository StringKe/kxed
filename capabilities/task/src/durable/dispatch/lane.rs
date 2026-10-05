use super::{Completed, Dispatcher};
use crate::durable::claim;
use crate::runtime::{InflightGuard, RuntimeShared};
use crate::storage::{TaskClaim, MAX_STORE_CLAIM_BATCH};
use std::sync::atomic::Ordering;
use tokio::time::Instant;

/// 一条领取 lane：普通声明或图 root 声明，各自的执行容量、在飞数与下次领取时刻。
pub(super) struct Lane {
    pub graph: bool,
    pub capacity: usize,
    pub active: usize,
    pub claiming: bool,
    pub next_claim: Instant,
    pub backoff_until: Instant,
}

impl Lane {
    fn new(graph: bool, capacity: usize) -> Self {
        Self {
            graph,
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

pub(super) fn lanes(shared: &RuntimeShared) -> Vec<Lane> {
    let normal = if shared.adapter.local_execution_allowed() {
        shared
            .settings
            .running_concurrency
            .min(shared.settings.ready_items)
            .min(shared.settings.result_items)
    } else {
        0
    };
    vec![
        Lane::new(false, normal),
        Lane::new(true, shared.settings.result_items),
    ]
}

impl Dispatcher {
    pub(super) fn start_claim(&mut self, index: usize) {
        let shared = &self.shared;
        let lane = &self.lanes[index];
        let graph = lane.graph;
        let available = lane.capacity.saturating_sub(lane.active).min(if !graph {
            shared.available_execution()
        } else if shared.settings.scheduling_enabled {
            MAX_STORE_CLAIM_BATCH
        } else {
            0
        });
        if lane.claiming || available == 0 || Instant::now() < lane.next_claim {
            return;
        }
        let (declarations, reserved_bytes) = if graph {
            self.registry.stored_graph_claim(&shared.settings)
        } else {
            (self.registry.stored_declarations(Some(false)), 0)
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
        self.lanes[index].next_claim = Instant::now() + self.shared.settings.storage_poll_interval;
    }
}
