//! `ResidentRef::call` 的重定向合同：真实两节点 TCP 直连（`tcp_pair`），
//! owner 侧是手写的最小 `MailboxHandler`，只用来确定性地产出 `NotOwner`
//! 或「永不回复」——真实 gossip 收敛的时序不可控，不适合驱动这类测试。

use super::*;
use crate::wire::{self, ResidentCallReply};
use crate::{ResidentCtx, ResidentFuture, ResidentSettings};
use bytes::Bytes;
use kxed_core::plugin::AppState;
use kxed_fabric::{tcp_pair, AskHandlerError, Envelope, MailboxHandler, NodeId};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};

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
    const NAMESPACE: &'static str = "kxed.resident.tests.reference-counter";
    const KIND: u16 = 40_600;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(Counter) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Call,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Reply, Error>> {
        Box::pin(async { Ok(Reply::Count(1)) })
    }
}

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

/// owner 侧对每一次 ask 都回真实编码的 `ResidentCallReply::NotOwner`，并计
/// 数——重定向循环每重试一次都会真实地再走一遍 wire round-trip。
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

/// owner 侧计数后永不回复——用来在不等待真实网络分区的前提下确定性地触发
/// `AskErr::Timeout`。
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
async fn call_stops_redirecting_after_max_redirects_and_reports_unavailable() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_b = Arc::new(AlwaysNotOwner {
        calls: calls.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler_b)
        .await
        .expect("tcp_pair");
    let owner = fabric_b.local_id();

    let settings = ResidentSettings {
        placement_max_redirects: 2,
        call_timeout: Duration::from_secs(2),
        ..ResidentSettings::default()
    };
    let service = Arc::new(ResidentService::with_fixed_foreign(
        settings,
        AppState::default(),
        fabric_a.clone(),
        owner,
    ));
    let counter = service.of::<Counter>(ResidentId::new("room-1").unwrap());

    let result = counter.call(Call::Increment).await;
    assert_eq!(result, Err(ResidentCallError::Unavailable));
    // 初次尝试 + 2 次重定向 = 3 次真实 ask，一次不多、一次不少。
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert_eq!(service.metrics_snapshot().redirect_total, 2);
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
    let counter = service.of::<Counter>(ResidentId::new("room-1").unwrap());

    let result = counter.call(Call::Increment).await;
    assert_eq!(result, Err(ResidentCallError::Timeout));
    // 恰好一次：Timeout 不证明 owner 没有执行，框架不会替业务重试。
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(service.metrics_snapshot().redirect_total, 0);
}

/// 「还没算过第一次」不等于「判定为不可用」：`call` 必须在自己的 deadline
/// 内等放置视图完成首次刷新，而不是立刻拿 `Unavailable` 收场。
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
    let counter = service.of::<Counter>(ResidentId::new("room-1").unwrap());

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
    let counter = service.of::<Counter>(ResidentId::new("room-1").unwrap());

    let call_future = counter.call(Call::Increment);
    let mut call_future = std::pin::pin!(call_future);
    assert!(futures_util::poll!(call_future.as_mut()).is_pending());

    tokio::time::advance(Duration::from_millis(250)).await;
    assert_eq!(call_future.await, Err(ResidentCallError::Unavailable));
}
