use std::time::{Duration, Instant};

pub(in crate::runtime) struct PageLease {
    pub(in crate::runtime) last_seen: Instant,
    pub(in crate::runtime) active_connections: usize,
    /// 最近一次证明连接仍然可达的时刻。远端连接没有命令流量，
    /// 只靠 keepalive 刷新；缺失它会让 sweep 永远回收不了泄漏的远端连接。
    pub(in crate::runtime) connection_seen: Instant,
    /// 浏览器是否出示过本页凭据（WS 握手或带 connection 与 CSRF 的 HTTP 命令）。
    /// 从未出示过的 page 只按 `unconnected_idle_timeout` 保留，降级为 HTTP-only 的页面不受它限制。
    pub(in crate::runtime) claimed: bool,
    /// 推给这个 page 的通知按它渲染：通知推送不持有目标 page 的锁，取不到 `PageState::locale`。
    pub(in crate::runtime) locale: crate::Locale,
    unconnected_idle_timeout: Duration,
}

impl PageLease {
    pub(in crate::runtime) fn new(
        unconnected_idle_timeout: Duration,
        locale: crate::Locale,
    ) -> Self {
        let now = Instant::now();
        Self {
            last_seen: now,
            active_connections: 0,
            connection_seen: now,
            claimed: false,
            locale,
            unconnected_idle_timeout,
        }
    }

    pub(in crate::runtime) fn is_live(
        &self,
        now: Instant,
        ttl: Duration,
        connection_idle_timeout: Duration,
    ) -> bool {
        let ttl = if self.claimed {
            ttl
        } else {
            ttl.min(self.unconnected_idle_timeout)
        };
        (self.active_connections > 0
            && now.saturating_duration_since(self.connection_seen) < connection_idle_timeout)
            || now.saturating_duration_since(self.last_seen) < ttl
    }
}
