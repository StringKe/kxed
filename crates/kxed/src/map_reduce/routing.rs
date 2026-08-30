use kxed_fabric::{NodeId, TaskLoadSnapshot, MAX_NODES};

#[derive(Clone, Copy)]
struct RouteEntry {
    node: NodeId,
    depth: u32,
    reserved: u32,
}

pub(super) struct RoutePool {
    routes: [RouteEntry; MAX_NODES],
    len: usize,
}

impl RoutePool {
    pub(super) fn new(snapshot: &TaskLoadSnapshot) -> Self {
        Self::from_loads(snapshot.as_slice())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn select(&mut self) -> Option<NodeId> {
        let entry = self
            .active_mut()
            .iter_mut()
            .min_by_key(|route| (route.depth.saturating_add(route.reserved), route.node))?;
        entry.reserved = entry.reserved.saturating_add(1);
        Some(entry.node)
    }

    pub(super) fn release(&mut self, node: NodeId) {
        if let Some(route) = self
            .active_mut()
            .iter_mut()
            .find(|route| route.node == node)
        {
            route.reserved = route.reserved.saturating_sub(1);
        }
    }

    fn from_loads(loads: &[(NodeId, u32)]) -> Self {
        let empty = RouteEntry {
            node: NodeId(0),
            depth: 0,
            reserved: 0,
        };
        let mut pool = Self {
            routes: [empty; MAX_NODES],
            len: loads.len().min(MAX_NODES),
        };
        for (route, &(node, depth)) in pool.routes.iter_mut().zip(loads) {
            *route = RouteEntry {
                node,
                depth,
                reserved: 0,
            };
        }
        pool
    }

    fn active_mut(&mut self) -> &mut [RouteEntry] {
        &mut self.routes[..self.len]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_pool_balances_one_operation_snapshot_with_local_reservations() {
        let mut loads = [(NodeId(10), 0), (NodeId(20), 0)];
        let mut routes = RoutePool::from_loads(&loads);
        loads[0] = (NodeId(30), 0);
        assert_eq!(loads[0], (NodeId(30), 0));

        assert_eq!(routes.select(), Some(NodeId(10)));
        assert_eq!(routes.select(), Some(NodeId(20)));
        assert_eq!(routes.select(), Some(NodeId(10)));
        routes.release(NodeId(10));
        assert_eq!(routes.select(), Some(NodeId(10)));
    }
}
