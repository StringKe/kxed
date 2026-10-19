//! 传输层背压的合同：handler 没执行过，但视图没变时重新选路只会立刻撞上同一个饱和节点，
//! 所以按 `Busy` 走退避重试，不消耗重定向预算，也不计入 `redirect_total`。

use super::*;
use crate::reference::remote::{map_ack_err, outcome_of, RemoteCallOutcome};
use kxed_fabric::{AckError, AskError, InboundMode, Reject, KIND_RESIDENT_CALL};

/// 对端在准入阶段按 peer credit 已满拒绝前 `busy` 次 call，调用方收到的是真实 wire 上的 `Reject::Busy`。
struct BusyThenOk {
    busy: usize,
    admitted: Arc<AtomicUsize>,
}

impl MailboxHandler for BusyThenOk {
    fn admit(&self, _mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if envelope.kind == KIND_RESIDENT_CALL
            && self.admitted.fetch_add(1, Ordering::Relaxed) < self.busy
        {
            return Err(Reject::Busy);
        }
        Ok(())
    }

    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let reply = ResidentCallReply::Ok(
            wire::encode_bounded(&Reply::Count(7), wire::MAX_PAYLOAD).expect("reply fits"),
        );
        let encoded = wire::encode_bounded(&reply, wire::MAX_PAYLOAD).expect("reply fits");
        Box::pin(async move { Ok(encoded) })
    }
}

struct BusyPair {
    service: Arc<ResidentService>,
    admitted: Arc<AtomicUsize>,
    _owner: kxed_fabric::FabricHandle,
}

async fn busy_owner(busy: usize, backoff: Duration) -> BusyPair {
    let admitted = Arc::new(AtomicUsize::new(0));
    let handler_b = Arc::new(BusyThenOk {
        busy,
        admitted: admitted.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler_b)
        .await
        .expect("tcp_pair");
    let settings = ResidentSettings {
        placement_max_redirects: 3,
        ..retrying_settings(3, Duration::from_secs(2), backoff)
    };
    let service = Arc::new(ResidentService::with_fixed_foreign(
        settings,
        AppState::default(),
        fabric_a,
        fabric_b.local_id(),
    ));
    BusyPair {
        service,
        admitted,
        _owner: fabric_b,
    }
}

#[test]
fn backpressure_maps_to_busy_and_never_to_a_redirect() {
    for error in [AskError::Busy, AskError::Overloaded] {
        assert!(error.is_backpressure());
        assert!(matches!(
            outcome_of::<Counter>(Err(error)),
            RemoteCallOutcome::Backpressure
        ));
    }
    for error in [AskError::PeerDead, AskError::Closed, AskError::NoRoute] {
        assert!(matches!(
            outcome_of::<Counter>(Err(error)),
            RemoteCallOutcome::Unreachable
        ));
    }
    for error in [AckError::Busy, AckError::Overloaded] {
        assert_eq!(map_ack_err::<Error>(error), ResidentCallError::Busy);
    }
    for error in [AckError::PeerDead, AckError::NoRoute, AckError::Closed] {
        assert_eq!(map_ack_err::<Error>(error), ResidentCallError::Unavailable);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_owner_is_retried_after_backoff_without_a_redirect_loop() {
    let backoff = Duration::from_millis(100);
    let pair = busy_owner(2, backoff).await;
    let counter = pair
        .service
        .resident::<Counter>(ResidentId::new("room-1").unwrap());

    let started = tokio::time::Instant::now();
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(7)));
    // 两次背压各退避至少半个基数；立刻重定向的循环会在同一毫秒里连撞四次。
    assert!(started.elapsed() >= backoff, "{:?}", started.elapsed());
    assert_eq!(pair.admitted.load(Ordering::Relaxed), 3);
    let snapshot = pair.service.metrics_snapshot();
    assert_eq!(snapshot.redirect_total, 0);
    assert_eq!(snapshot.call_retry_total, 2);
    assert_eq!(snapshot.call_ok, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persistently_busy_owner_reports_busy_once_the_retry_budget_runs_out() {
    let pair = busy_owner(usize::MAX, Duration::from_millis(10)).await;
    let counter = pair
        .service
        .resident::<Counter>(ResidentId::new("room-1").unwrap());

    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::Busy)
    );
    assert_eq!(
        pair.admitted.load(Ordering::Relaxed),
        3,
        "attempts=3 就是三次真实 ask"
    );
    let snapshot = pair.service.metrics_snapshot();
    assert_eq!(snapshot.redirect_total, 0);
    assert_eq!(snapshot.call_retry_total, 2);
    assert_eq!(snapshot.call_busy, 1);
}
