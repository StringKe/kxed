use crate::AppErr;
use axum::http::header::{CONNECTION, SET_COOKIE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::DeadlineSetCookie;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::task::Context;
use std::time::Duration;
use tokio::time::{Instant, Sleep};

/// 记录 handler 等待请求体的累计时长。等待期间由 body 时限约束，handler 期限暂停；
/// 只有 handler 上一次 poll 停在读 body 上才算等待，读到一半不再读时期限照常走。
pub(crate) struct HandlerClock {
    epoch: Instant,
    waited_nanos: AtomicU64,
    /// 开始等待时距 `epoch` 的纳秒数加一，0 表示未在等待。
    waiting_since: AtomicU64,
    pending_in_poll: AtomicBool,
}

impl HandlerClock {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            epoch: Instant::now(),
            waited_nanos: AtomicU64::new(0),
            waiting_since: AtomicU64::new(0),
            pending_in_poll: AtomicBool::new(false),
        })
    }

    fn nanos(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    pub(crate) fn body_pending(&self) {
        self.pending_in_poll.store(true, Ordering::Relaxed);
        let _ = self.waiting_since.compare_exchange(
            0,
            self.nanos().saturating_add(1),
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    pub(crate) fn body_ready(&self) {
        let since = self.waiting_since.swap(0, Ordering::AcqRel);
        if since != 0 {
            let waited = self.nanos().saturating_sub(since - 1);
            self.waited_nanos.fetch_add(waited, Ordering::AcqRel);
        }
    }

    fn begin_poll(&self) {
        self.pending_in_poll.store(false, Ordering::Relaxed);
    }

    fn end_poll(&self) {
        if !self.pending_in_poll.load(Ordering::Relaxed) {
            self.body_ready();
        }
    }

    fn paused(&self) -> Duration {
        let mut nanos = self.waited_nanos.load(Ordering::Acquire);
        let since = self.waiting_since.load(Ordering::Acquire);
        if since != 0 {
            nanos = nanos.saturating_add(self.nanos().saturating_sub(since - 1));
        }
        Duration::from_nanos(nanos)
    }
}

/// handler 从准入到返回响应头的期限。只约束到响应头为止：SSE、streaming body 与升级后的连接不受影响。
pub(crate) struct HandlerDeadline {
    budget: Duration,
    started: Instant,
    clock: Option<Arc<HandlerClock>>,
    sleep: Option<Pin<Box<Sleep>>>,
    set_cookie: DeadlineSetCookie,
}

impl HandlerDeadline {
    pub(crate) fn new(
        budget: Duration,
        started: Instant,
        clock: Option<Arc<HandlerClock>>,
        set_cookie: DeadlineSetCookie,
    ) -> Self {
        Self {
            budget,
            started,
            clock,
            sleep: None,
            set_cookie,
        }
    }

    pub(crate) fn begin_poll(&self) {
        if let Some(clock) = &self.clock {
            clock.begin_poll();
        }
    }

    /// handler 本轮返回 Pending 之后调用，`now` 是这次 poll 结束的时刻；到期返回 true，否则登记唤醒。
    pub(crate) fn expired(&mut self, context: &mut Context<'_>, now: Instant) -> bool {
        let paused = self.clock.as_ref().map_or(Duration::ZERO, |clock| {
            clock.end_poll();
            clock.paused()
        });
        let deadline = self.started + self.budget + paused;
        if now >= deadline {
            return true;
        }
        let sleep = self
            .sleep
            .get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline)));
        if sleep.deadline() != deadline {
            sleep.as_mut().reset(deadline);
        }
        sleep.as_mut().poll(context).is_ready()
    }

    /// 504 表示 handler 可能已经执行；连接随之关闭，残留请求体不再读取。
    #[cold]
    #[inline(never)]
    pub(crate) fn timeout_response(&self) -> Response {
        let mut response = AppErr::new(
            StatusCode::GATEWAY_TIMEOUT,
            "HTTP handler did not finish before server.http.handler_timeout",
        )
        .into_response();
        let headers = response.headers_mut();
        headers.insert(CONNECTION, HeaderValue::from_static("close"));
        if let Some(cookie) = self.set_cookie.take() {
            headers.append(SET_COOKIE, cookie);
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn waiting_for_the_request_body_pauses_the_handler_clock() {
        let clock = HandlerClock::new();
        clock.begin_poll();
        clock.body_pending();
        clock.end_poll();
        tokio::time::advance(Duration::from_secs(3)).await;
        assert_eq!(clock.paused(), Duration::from_secs(3));
        clock.body_ready();
        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(clock.paused(), Duration::from_secs(3));
    }

    #[tokio::test(start_paused = true)]
    async fn a_handler_that_stops_reading_the_body_resumes_the_clock() {
        let clock = HandlerClock::new();
        clock.begin_poll();
        clock.body_pending();
        clock.end_poll();
        tokio::time::advance(Duration::from_secs(1)).await;
        clock.begin_poll();
        clock.end_poll();
        tokio::time::advance(Duration::from_secs(5)).await;
        assert_eq!(clock.paused(), Duration::from_secs(1));
    }
}
