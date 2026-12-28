//! `ResidentRef::call` 的跨节点重定向与重试单测：基于两节点 `tcp_pair` 与最小 `MailboxHandler` 确定性驱动 `NotOwner` 与超时分支。

use super::*;
use crate::fabric::{AskHandlerError, Envelope, MailboxHandler, NodeId, tcp_pair};
use crate::resident::wire::{self, ResidentCallReply};
use crate::resident::{ResidentCallRetry, ResidentCtx, ResidentSettings};
use bytes::Bytes;
use kxed_core::plugin::AppState;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};

mod backpressure;
mod deadline;
mod delivery;
mod redirect;
mod unreachable;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Call {
    Increment,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Reply {
    Count(u64),
}

type Error = String;

struct Counter;

impl Resident for Counter {
    type Call = Call;
    type Reply = Reply;
    type Error = Error;
    const NAME: &'static str = "kxed.resident.tests.reference-counter";
    const KEY: u64 = 40_600;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Error> {
        Ok(Counter)
    }

    async fn handle(&mut self, _call: Call, _ctx: &ResidentCtx) -> Result<Reply, Error> {
        Ok(Reply::Count(1))
    }
}

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

/// 每次 ask 均编码返回 `ResidentCallReply::NotOwner` 并递增计数，验证真实往返次数。
struct AlwaysNotOwner {
    calls: Arc<AtomicUsize>,
}

impl MailboxHandler for AlwaysNotOwner {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let reply = wire::encode_bounded(&ResidentCallReply::NotOwner, wire::MAX_PAYLOAD)
            .expect("NotOwner always fits");
        Box::pin(async move { Ok(reply) })
    }
}

/// 计数后保持挂起不回复，用于确定性触发 `AskError::Timeout`。
struct NeverReplies {
    calls: Arc<AtomicUsize>,
}

impl MailboxHandler for NeverReplies {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Box::pin(std::future::pending())
    }
}

struct Silent;

impl MailboxHandler for Silent {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, envelope: Envelope) -> AskFuture {
        Box::pin(async move { Ok(envelope.payload) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn call_timeout_is_terminal_and_never_triggers_a_redirect() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_b = Arc::new(NeverReplies {
        calls: calls.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler_b)
        .await
        .expect("tcp_pair");
    let owner = fabric_b.local_id();

    let settings = ResidentSettings {
        placement_max_redirects: 5,
        call_timeout: Duration::from_millis(120),
        ..ResidentSettings::default()
    };
    let service = Arc::new(ResidentService::with_fixed_foreign(
        settings,
        AppState::default(),
        fabric_a.clone(),
        owner,
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    let result = counter.call(Call::Increment).await;
    assert_eq!(result, Err(ResidentCallError::Timeout));
    // 恰好一次：Timeout 不证明 owner 没有执行，框架不会替业务重试。
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(service.metrics_snapshot().redirect_total, 0);
    assert_eq!(service.metrics_snapshot().call_retry_total, 0);
}

fn no_retry() -> ResidentCallRetry {
    ResidentCallRetry {
        max_attempts: 1,
        ..ResidentCallRetry::default()
    }
}

/// 对端首次返回 `NotOwner`、第二次返回正常结果，验证框架自动重试，渡过成员变更收敛窗口内的瞬时不可用。
struct NotOwnerThenOk {
    calls: Arc<AtomicUsize>,
}

impl MailboxHandler for NotOwnerThenOk {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let reply = if self.calls.fetch_add(1, Ordering::Relaxed) == 0 {
            ResidentCallReply::NotOwner
        } else {
            ResidentCallReply::Ok(
                wire::encode_bounded(&Reply::Count(7), wire::MAX_PAYLOAD).expect("reply fits"),
            )
        };
        let encoded = wire::encode_bounded(&reply, wire::MAX_PAYLOAD).expect("reply fits");
        Box::pin(async move { Ok(encoded) })
    }
}

fn retrying_settings(attempts: u32, call_timeout: Duration, backoff: Duration) -> ResidentSettings {
    ResidentSettings {
        // 重定向预算为 0：每次尝试恰好一次真实 ask，重试次数因此可以精确断言。
        placement_max_redirects: 0,
        call_timeout,
        call_retry: ResidentCallRetry {
            max_attempts: attempts,
            initial_backoff: backoff,
            max_backoff: backoff,
        },
        ..ResidentSettings::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unavailable_is_retried_by_the_framework_and_then_succeeds() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_b = Arc::new(NotOwnerThenOk {
        calls: calls.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler_b)
        .await
        .expect("tcp_pair");
    let owner = fabric_b.local_id();
    let service = Arc::new(ResidentService::with_fixed_foreign(
        retrying_settings(3, Duration::from_secs(2), Duration::from_millis(10)),
        AppState::default(),
        fabric_a.clone(),
        owner,
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(7)));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.call_retry_total, 1);
    assert_eq!(snapshot.call_ok, 1);
    assert_eq!(snapshot.call_unavailable, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_budget_that_runs_out_still_reports_unavailable() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_b = Arc::new(AlwaysNotOwner {
        calls: calls.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler_b)
        .await
        .expect("tcp_pair");
    let owner = fabric_b.local_id();
    let service = Arc::new(ResidentService::with_fixed_foreign(
        retrying_settings(3, Duration::from_secs(2), Duration::from_millis(10)),
        AppState::default(),
        fabric_a.clone(),
        owner,
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::Unavailable)
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        3,
        "attempts=3 就是三次真实 ask"
    );
    assert_eq!(service.metrics_snapshot().call_retry_total, 2);
    assert_eq!(service.metrics_snapshot().call_unavailable, 1);
}

/// 调用截止时间先于重试预算耗尽时，若下一次退避将越过截止时刻则立即返回 `Unavailable`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_call_deadline_wins_over_the_remaining_retry_budget() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_b = Arc::new(AlwaysNotOwner {
        calls: calls.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler_b)
        .await
        .expect("tcp_pair");
    let owner = fabric_b.local_id();
    let (deadline, backoff) = (Duration::from_millis(300), Duration::from_secs(2));
    let service = Arc::new(ResidentService::with_fixed_foreign(
        retrying_settings(8, deadline, backoff),
        AppState::default(),
        fabric_a.clone(),
        owner,
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    let started = tokio::time::Instant::now();
    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::Unavailable)
    );
    assert!(
        started.elapsed() < kxed_core::testing::geometric_midpoint(deadline, backoff),
        "退避越过 deadline 时必须立刻返回"
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(service.metrics_snapshot().call_retry_total, 0);
}

/// 放置视图尚未完成首次就绪时，`call` 在自身截止时间内等待 `primed` 而非立即返回 `Unavailable`。
#[tokio::test(start_paused = true)]
async fn call_waits_for_primed_before_resolving() {
    let local = NodeId(1);
    let settings = ResidentSettings {
        call_timeout: Duration::from_secs(5),
        ..ResidentSettings::default()
    };
    let (service, placement) =
        ResidentService::for_clustered_test(settings, AppState::default(), local);
    let service = Arc::new(service);
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    let call_future = counter.call(Call::Increment);
    let mut call_future = std::pin::pin!(call_future);
    // 第一次 poll 必须挂起在 `wait_primed` 上，不能同步就判定失败。
    assert!(futures_util::poll!(call_future.as_mut()).is_pending());

    placement.publish_single(local, local);
    assert_eq!(call_future.await, Ok(Reply::Count(1)));
}

/// deadline 内放置视图始终没有完成首次刷新，才是真正的 `Unavailable`。
#[tokio::test(start_paused = true)]
async fn call_returns_unavailable_once_deadline_expires_without_priming() {
    let local = NodeId(1);
    let settings = ResidentSettings {
        call_timeout: Duration::from_millis(200),
        ..ResidentSettings::default()
    };
    let (service, _placement) =
        ResidentService::for_clustered_test(settings, AppState::default(), local);
    let service = Arc::new(service);
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    let call_future = counter.call(Call::Increment);
    let mut call_future = std::pin::pin!(call_future);
    assert!(futures_util::poll!(call_future.as_mut()).is_pending());

    tokio::time::advance(Duration::from_millis(250)).await;
    assert_eq!(call_future.await, Err(ResidentCallError::Unavailable));
}
