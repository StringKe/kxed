use super::*;

impl FabricHandle {
    pub fn local_id(&self) -> NodeId {
        self.inner.local_id
    }

    pub fn local_generation(&self) -> u64 {
        self.inner.generation
    }

    pub fn capabilities(&self) -> NodeCapabilities {
        self.inner.capabilities
    }

    #[doc(hidden)]
    pub fn task_admission_gates(&self) -> TaskAdmissionGates {
        TaskAdmissionGates::from_bits(self.inner.task_gates.load(Ordering::Acquire))
            .expect("stored Task admission gates")
    }

    #[doc(hidden)]
    pub fn set_task_admission_gates(&self, gates: TaskAdmissionGates) {
        let previous = self.inner.task_gates.swap(gates.bits(), Ordering::AcqRel);
        if previous == gates.bits() {
            return;
        }
        let epoch = self.inner.membership_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(sender) = self.inner.membership_epoch_tx.lock().as_ref() {
            sender.send_replace(epoch);
        }
    }

    pub fn metrics(&self) -> &Metrics {
        self.inner.metrics.as_ref()
    }

    pub fn render_metrics(&self) -> String {
        let sessions = self.inner.sessions.lock();
        let mut credits: Vec<_> = sessions
            .iter()
            .filter(|(_, session)| !session.is_closed())
            .map(|(peer, session)| (*peer, session.outbound_credit()))
            .collect();
        self.inner
            .metrics
            .sessions
            .store(credits.len() as u64, Ordering::Relaxed);
        drop(sessions);
        credits.sort_by_key(|(peer, _)| *peer);
        let mut rendered = self.inner.metrics.render(&credits);
        rendered.push_str("# TYPE kxed_presence_uids gauge\n");
        rendered.push_str(&format!(
            "kxed_presence_uids {}\n",
            self.inner.presence.len()
        ));
        rendered.push_str("# TYPE kxed_presence_uid_bytes gauge\n");
        rendered.push_str(&format!(
            "kxed_presence_uid_bytes {}\n",
            self.inner.presence.uid_bytes()
        ));
        rendered.push_str("# TYPE kxed_presence_admission_reject_total counter\n");
        rendered.push_str(&format!(
            "kxed_presence_admission_reject_total {}\n",
            self.inner.presence.admission_rejects()
        ));
        rendered
    }

    pub fn cluster_advertise(&self) -> Option<SocketAddr> {
        *self.inner.listener.lock()
    }

    pub fn gossip_advertise(&self) -> Option<SocketAddr> {
        *self.inner.gossip_addr.lock()
    }

    pub fn is_running(&self) -> bool {
        !self.inner.closed.load(Ordering::Acquire)
    }

    pub fn is_accepting(&self) -> bool {
        self.is_running()
            && (self.inner.accepting)()
            && self.within_node_limit()
            && !self.inner.task_failed.load(Ordering::Acquire)
    }

    pub fn is_ready(&self) -> bool {
        self.is_accepting()
    }

    pub async fn wait_inbound_idle(&self) {
        self.inner.inbound.wait_idle().await;
    }

    pub fn within_node_limit(&self) -> bool {
        !self.inner.over_capacity.load(Ordering::Acquire)
    }

    pub fn task_failures(&self) -> Vec<String> {
        self.inner.task_failures.lock().clone()
    }

    pub fn set_local_push<F>(&self, hook: F)
    where
        F: Fn(&Uid, u16, u128, Bytes) -> Result<(), Reject> + Send + Sync + 'static,
    {
        assert!(
            self.inner.local_push.set(Arc::new(hook)).is_ok(),
            "local push hook is already installed"
        );
    }

    pub fn set_queue_depth(&self, count: u32) {
        self.inner.queue_depth.store(count, Ordering::Relaxed);
    }

    pub fn queue_depth(&self) -> u32 {
        self.inner.queue_depth.load(Ordering::Relaxed)
    }

    pub fn set_connection_count(&self, count: u64) {
        self.inner.connection_count.store(count, Ordering::Relaxed);
        self.inner
            .metrics
            .connections
            .store(count, Ordering::Relaxed);
    }

    pub fn connection_count(&self) -> u64 {
        self.inner.connection_count.load(Ordering::Relaxed)
    }

    pub fn presence(&self) -> &PresenceTable {
        &self.inner.presence
    }

    pub fn session_count(&self) -> usize {
        self.inner
            .sessions
            .lock()
            .values()
            .filter(|session| !session.is_closed())
            .count()
    }

    #[doc(hidden)]
    pub fn session_task_count(&self) -> usize {
        self.inner
            .sessions
            .lock()
            .values()
            .filter(|session| !session.is_closed())
            .map(|session| session.task_count())
            .sum()
    }

    pub fn chitchat_live(&self) -> u64 {
        self.inner.metrics.live_nodes.load(Ordering::Relaxed)
    }

    pub fn pause_peer(&self, peer: NodeId, pause: bool) {
        if let Some(session) = self.inner.sessions.lock().get(&peer) {
            session.pause_app(pause);
        }
    }

    pub fn pause_all_peers(&self, pause: bool) {
        for session in self.inner.sessions.lock().values() {
            session.pause_app(pause);
        }
    }

    pub fn outbound_credit(&self, peer: NodeId) -> u32 {
        self.inner
            .sessions
            .lock()
            .get(&peer)
            .map(|session| session.outbound_credit())
            .unwrap_or(0)
    }
}
