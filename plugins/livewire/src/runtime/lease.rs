use std::time::{Duration, Instant};

pub(super) struct PageLease {
    pub(super) last_seen: Instant,
    pub(super) active_connections: usize,
}

impl PageLease {
    pub(super) fn is_live(&self, now: Instant, ttl: Duration) -> bool {
        self.active_connections > 0 || now.saturating_duration_since(self.last_seen) < ttl
    }
}
