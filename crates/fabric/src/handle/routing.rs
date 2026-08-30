use super::*;

pub(super) struct TaskRouteCache {
    version: AtomicU64,
    depth: AtomicU32,
    node_low: AtomicU64,
    node_high: AtomicU64,
    generation: AtomicU64,
    token: AtomicU64,
    present: AtomicBool,
    writer: Mutex<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct TaskRoute {
    pub(super) depth: u32,
    pub(super) node: NodeId,
    pub(super) generation: u64,
    pub(super) token: u64,
}

impl TaskRouteCache {
    pub(super) fn new() -> Self {
        Self {
            version: AtomicU64::new(0),
            depth: AtomicU32::new(0),
            node_low: AtomicU64::new(0),
            node_high: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            token: AtomicU64::new(0),
            present: AtomicBool::new(false),
            writer: Mutex::new(()),
        }
    }

    pub(super) fn load(&self) -> Option<TaskRoute> {
        loop {
            let before = self.version.load(Ordering::SeqCst);
            if before & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let present = self.present.load(Ordering::SeqCst);
            let depth = self.depth.load(Ordering::SeqCst);
            let low = self.node_low.load(Ordering::SeqCst);
            let high = self.node_high.load(Ordering::SeqCst);
            let generation = self.generation.load(Ordering::SeqCst);
            let token = self.token.load(Ordering::SeqCst);
            if self.version.load(Ordering::SeqCst) == before {
                let node = NodeId((u128::from(high) << 64) | u128::from(low));
                return present.then_some(TaskRoute {
                    depth,
                    node,
                    generation,
                    token,
                });
            }
        }
    }

    pub(super) fn store(&self, route: Option<TaskRoute>) {
        if self.load() == route {
            return;
        }
        let _writer = self.writer.lock();
        if self.load() == route {
            return;
        }
        self.version.fetch_add(1, Ordering::SeqCst);
        if let Some(route) = route {
            self.depth.store(route.depth, Ordering::SeqCst);
            self.node_low.store(route.node.0 as u64, Ordering::SeqCst);
            self.node_high
                .store((route.node.0 >> 64) as u64, Ordering::SeqCst);
            self.generation.store(route.generation, Ordering::SeqCst);
            self.token.store(route.token, Ordering::SeqCst);
            self.present.store(true, Ordering::SeqCst);
        } else {
            self.present.store(false, Ordering::SeqCst);
        }
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn clear_if(&self, node: NodeId, generation: u64, token: u64) {
        let _writer = self.writer.lock();
        if self.load().is_some_and(|route| {
            route.node == node && route.generation == generation && route.token == token
        }) {
            self.version.fetch_add(1, Ordering::SeqCst);
            self.present.store(false, Ordering::SeqCst);
            self.version.fetch_add(1, Ordering::SeqCst);
        }
    }
}

pub(super) fn session_close_hook(inner: &Arc<Inner>) -> SessionCloseHook {
    let inner = Arc::downgrade(inner);
    Arc::new(move |peer, generation, token| {
        if let Some(inner) = inner.upgrade() {
            inner.remote_task_route.clear_if(peer, generation, token);
        }
    })
}

pub(super) fn best_remote_task(
    peers: &HashMap<NodeId, LivePeer>,
    sessions: &HashMap<NodeId, Arc<Session>>,
) -> Option<TaskRoute> {
    peers
        .values()
        .filter_map(|peer| {
            let session = sessions.get(&peer.id)?;
            (peer.accepting
                && peer.task_gates.contains(TaskAdmissionGates::EXTERNAL_ROOT)
                && peer.capabilities.contains(NodeCapabilities::TASK_EXECUTION)
                && !session.is_closed()
                && session.generation == peer.generation
                && session.capabilities == peer.capabilities
                && session.peer_accepting())
            .then_some(TaskRoute {
                depth: peer.queue_depth,
                node: peer.id,
                generation: peer.generation,
                token: session.route_token(),
            })
        })
        .min_by_key(|route| (route.depth, route.node))
}
