use std::time::{Duration, Instant};

pub(in crate::runtime) struct PageLease {
    pub(in crate::runtime) last_seen: Instant,
    pub(in crate::runtime) active_connections: usize,
    /// 最近一次证明连接仍然可达的时刻。远端连接没有命令流量，
    /// 只靠 keepalive 刷新；缺失它会让 sweep 永远回收不了泄漏的远端连接。
    pub(in crate::runtime) connection_seen: Instant,
}

impl PageLease {
    pub(in crate::runtime) fn is_live(
        &self,
        now: Instant,
        ttl: Duration,
        connection_ttl: Duration,
    ) -> bool {
        (self.active_connections > 0
            && now.saturating_duration_since(self.connection_seen) < connection_ttl)
            || now.saturating_duration_since(self.last_seen) < ttl
    }
}
