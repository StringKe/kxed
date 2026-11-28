//! `NotOwner` 的合同：选路后本机视图变了才立刻重新选路并消耗重定向预算；视图没变时重新选路仍选中同一个节点，所以按 `Unavailable` 走退避重试，不计入 `redirect_total`。

use super::*;
use crate::fabric::FabricHandle;
use crate::resident::placement::PlacementState;
use std::sync::OnceLock;

/// 前 `not_owner_replies` 次 ask 先推进调用方的放置视图再回 `NotOwner`，之后回真实结果。
struct NotOwnerAfterViewMoves {
    calls: Arc<AtomicUsize>,
    not_owner_replies: usize,
    caller_view: Arc<OnceLock<Arc<PlacementState>>>,
}

impl MailboxHandler for NotOwnerAfterViewMoves {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let reply = if self.calls.fetch_add(1, Ordering::Relaxed) < self.not_owner_replies {
            self.caller_view
                .get()
                .expect("caller view installed")
                .advance_epoch();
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

async fn moving_view_service(
    not_owner_replies: usize,
    settings: ResidentSettings,
) -> (Arc<ResidentService>, Arc<AtomicUsize>, FabricHandle) {
    let calls = Arc::new(AtomicUsize::new(0));
    let caller_view = Arc::new(OnceLock::new());
    let handler = Arc::new(NotOwnerAfterViewMoves {
        calls: calls.clone(),
        not_owner_replies,
        caller_view: caller_view.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler).await.expect("tcp_pair");
    let service = Arc::new(ResidentService::with_fixed_foreign(
        settings,
        AppState::default(),
        fabric_a,
        fabric_b.local_id(),
    ));
    caller_view
        .set(service.placement())
        .unwrap_or_else(|_| unreachable!());
    (service, calls, fabric_b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_not_owner_reply_backs_off_without_redirecting_while_the_view_is_unchanged() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(AlwaysNotOwner {
        calls: calls.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler).await.expect("tcp_pair");
    let backoff = Duration::from_millis(20);
    let settings = ResidentSettings {
        placement_max_redirects: 3,
        ..retrying_settings(3, Duration::from_secs(2), backoff)
    };
    let service = Arc::new(ResidentService::with_fixed_foreign(
        settings,
        AppState::default(),
        fabric_a.clone(),
        fabric_b.local_id(),
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    let started = tokio::time::Instant::now();
    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::Unavailable)
    );
    assert!(started.elapsed() >= backoff, "{:?}", started.elapsed());
    assert_eq!(calls.load(Ordering::Relaxed), 3, "每次尝试恰好一次 ask");
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.redirect_total, 0);
    assert_eq!(snapshot.call_retry_total, 2);
    assert_eq!(snapshot.call_unavailable, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_not_owner_reply_after_a_view_change_redirects_immediately() {
    let settings = ResidentSettings {
        placement_max_redirects: 3,
        ..retrying_settings(3, Duration::from_secs(2), Duration::from_millis(20))
    };
    let (service, calls, _owner) = moving_view_service(1, settings).await;
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(7)));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.redirect_total, 1);
    assert_eq!(snapshot.call_retry_total, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn call_stops_redirecting_after_max_redirects_and_reports_unavailable() {
    let settings = ResidentSettings {
        placement_max_redirects: 2,
        call_timeout: Duration::from_secs(2),
        call_retry: no_retry(),
        ..ResidentSettings::default()
    };
    let (service, calls, _owner) = moving_view_service(usize::MAX, settings).await;
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::Unavailable)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 3, "初次尝试加 2 次重定向");
    assert_eq!(service.metrics_snapshot().redirect_total, 2);
}
