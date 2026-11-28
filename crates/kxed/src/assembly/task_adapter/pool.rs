use kxed_runtime::fabric::{NodeId, MAX_NODES};
use parking_lot::Mutex;
use std::sync::Arc;

/// 本机在途的远端 Task 计数。gossip 上的 queue_depth 每 100ms 才采样一次，滞后窗口内并发提交会全部选中同一个远端；把本机已经发出但未收结果的请求折进深度才能分散负载。
#[derive(Clone)]
pub(super) struct RoutePool {
    inflight: Arc<Mutex<[(NodeId, u32); MAX_NODES]>>,
}

pub(super) struct RouteReservation {
    pool: RoutePool,
    node: NodeId,
}

impl RoutePool {
    pub(super) fn new() -> Self {
        Self {
            inflight: Arc::new(Mutex::new([(NodeId(0), 0); MAX_NODES])),
        }
    }

    pub(super) fn adjusted_depth(&self, node: NodeId, depth: u32) -> u32 {
        let inflight = self.inflight.lock();
        let reserved = held(&inflight, node).map_or(0, |index| inflight[index].1);
        depth.saturating_add(reserved)
    }

    pub(super) fn reserve(&self, node: NodeId) -> RouteReservation {
        let mut inflight = self.inflight.lock();
        // 空闲槽被回收复用：同一时刻在途的远端目标不会超过 mesh 成员上限。
        if let Some(index) = held(&inflight, node).or_else(|| free(&inflight)) {
            inflight[index] = (node, inflight[index].1.saturating_add(1));
        }
        drop(inflight);
        RouteReservation {
            pool: self.clone(),
            node,
        }
    }

    fn release(&self, node: NodeId) {
        let mut inflight = self.inflight.lock();
        if let Some(index) = held(&inflight, node) {
            inflight[index].1 = inflight[index].1.saturating_sub(1);
        }
    }
}

fn held(inflight: &[(NodeId, u32); MAX_NODES], node: NodeId) -> Option<usize> {
    inflight
        .iter()
        .position(|(current, count)| *current == node && *count > 0)
}

fn free(inflight: &[(NodeId, u32); MAX_NODES]) -> Option<usize> {
    inflight.iter().position(|(_, count)| *count == 0)
}

impl Drop for RouteReservation {
    fn drop(&mut self) {
        self.pool.release(self.node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_flight_requests_raise_the_effective_depth_of_a_node() {
        let pool = RoutePool::new();
        let node = NodeId(7);
        assert_eq!(pool.adjusted_depth(node, 3), 3);

        let first = pool.reserve(node);
        let second = pool.reserve(node);
        assert_eq!(pool.adjusted_depth(node, 3), 5);
        assert_eq!(pool.adjusted_depth(NodeId(8), 3), 3);

        drop(first);
        drop(second);
        assert_eq!(pool.adjusted_depth(node, 3), 3);
    }
}
