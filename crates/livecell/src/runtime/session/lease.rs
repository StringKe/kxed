use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

pub(in crate::runtime) struct PageLease {
    origin: Instant,
    last_seen_ns: AtomicI64,
    pub(in crate::runtime) active_connections: usize,
    /// 最近一次证明连接仍然可达的时刻。远端连接没有命令流量，只靠 keepalive 刷新；缺失它会让 sweep 永远回收不了泄漏的远端连接。
    connection_seen_ns: AtomicI64,
    /// 浏览器是否出示过本页凭据（WS 握手或带 connection 与 CSRF 的 HTTP 命令）。
    /// 从未出示过的 page 只按 `unconnected_idle_timeout` 保留，降级为 HTTP-only 的页面不受它限制。
    claimed: AtomicBool,
    /// 推给这个 page 的通知按它渲染：通知推送不持有目标 page 的锁，取不到 `PageState::locale`。
    pub(in crate::runtime) locale: crate::Locale,
    unconnected_idle_timeout: Duration,
}

impl PageLease {
    pub(in crate::runtime) fn new(
        unconnected_idle_timeout: Duration,
        locale: crate::Locale,
    ) -> Self {
        Self {
            origin: Instant::now(),
            last_seen_ns: AtomicI64::new(0),
            active_connections: 0,
            connection_seen_ns: AtomicI64::new(0),
            claimed: AtomicBool::new(false),
            locale,
            unconnected_idle_timeout,
        }
    }

    pub(in crate::runtime) fn is_claimed(&self) -> bool {
        self.claimed.load(Ordering::Acquire)
    }

    pub(in crate::runtime) fn set_claimed(&self, claimed: bool) {
        self.claimed.store(claimed, Ordering::Release);
    }

    pub(in crate::runtime) fn touch_page(&self, now: Instant) {
        self.last_seen_ns
            .store(self.offset_ns(now), Ordering::Release);
        self.claimed.store(true, Ordering::Release);
    }

    pub(in crate::runtime) fn touch_last_seen(&self, now: Instant) {
        self.last_seen_ns
            .store(self.offset_ns(now), Ordering::Release);
    }

    pub(in crate::runtime) fn touch_connection(&self, now: Instant) {
        self.connection_seen_ns
            .store(self.offset_ns(now), Ordering::Release);
    }

    pub(in crate::runtime) fn last_seen(&self) -> Instant {
        let offset = self.last_seen_ns.load(Ordering::Acquire);
        if offset >= 0 {
            self.origin + Duration::from_nanos(offset as u64)
        } else {
            self.origin - Duration::from_nanos(offset.unsigned_abs())
        }
    }

    pub(in crate::runtime) fn is_connection_active(
        &self,
        now: Instant,
        connection_idle_timeout: Duration,
    ) -> bool {
        if self.active_connections == 0 {
            return false;
        }
        let now_ns = self.offset_ns(now);
        let conn_ns = i64::try_from(connection_idle_timeout.as_nanos()).unwrap_or(i64::MAX);
        let conn_age = now_ns
            .saturating_sub(self.connection_seen_ns.load(Ordering::Acquire))
            .max(0);
        conn_age < conn_ns
    }

    pub(in crate::runtime) fn is_live(
        &self,
        now: Instant,
        ttl: Duration,
        connection_idle_timeout: Duration,
    ) -> bool {
        if self.is_connection_active(now, connection_idle_timeout) {
            return true;
        }
        let now_ns = self.offset_ns(now);
        let ttl = if self.claimed.load(Ordering::Acquire) {
            ttl
        } else {
            ttl.min(self.unconnected_idle_timeout)
        };
        let ttl_ns = i64::try_from(ttl.as_nanos()).unwrap_or(i64::MAX);
        let page_age = now_ns
            .saturating_sub(self.last_seen_ns.load(Ordering::Acquire))
            .max(0);
        page_age < ttl_ns
    }

    fn offset_ns(&self, instant: Instant) -> i64 {
        if let Some(forward) = instant.checked_duration_since(self.origin) {
            i64::try_from(forward.as_nanos()).unwrap_or(i64::MAX)
        } else {
            let backward = self.origin.saturating_duration_since(instant);
            -i64::try_from(backward.as_nanos()).unwrap_or(i64::MAX)
        }
    }
}
