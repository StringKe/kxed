use super::*;

struct Sleeper;

impl Resident for Sleeper {
    type Call = Call;
    type Reply = Reply;
    type Error = Error;
    const NAME: &'static str = "kxed.resident.tests.reference-sleeper";
    const KEY: u64 = 40_610;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Error> {
        Ok(Sleeper)
    }

    /// 每次都在 `call_timeout` 之内返回，三次积压合计超过它：超时的 handler 会结束本次激活。
    async fn handle(&mut self, _call: Call, _ctx: &ResidentCtx) -> Result<Reply, Error> {
        tokio::time::sleep(Duration::from_millis(150)).await;
        Ok(Reply::Count(1))
    }
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        call_timeout: Duration::from_millis(200),
        deactivate_timeout: Duration::from_millis(100),
        placement_release_timeout: Duration::from_millis(100),
        ..ResidentSettings::default()
    }
}

/// 截止时间已过的调用直接返回 `Timeout`，不经 `route` 冷激活一个注定用不上的实例。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_call_deadline_never_cold_activates() {
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());
    let counter = service.resident::<Counter>(ResidentId::new("room-expired").unwrap());
    assert_eq!(
        counter.call_until(Call::Increment, Duration::ZERO).await,
        Err(ResidentCallError::Timeout)
    );
    assert_eq!(service.active(), 0);
    assert_eq!(
        counter
            .call_until(Call::Increment, Duration::from_secs(1))
            .await,
        Ok(Reply::Count(1))
    );
    assert_eq!(service.active(), 1);
}

/// 不足 1ms 的剩余预算在 `budget_ms` 上截断成 0，发送侧直接返回 `Timeout`，不发出这次 ask。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_millisecond_remote_budget_is_never_sent() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(AlwaysNotOwner {
        calls: calls.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler).await.expect("tcp_pair");
    let service = Arc::new(ResidentService::with_fixed_foreign(
        retrying_settings(1, Duration::from_secs(2), Duration::from_millis(1)),
        AppState::default(),
        fabric_a.clone(),
        fabric_b.local_id(),
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-sub-ms").unwrap());

    assert_eq!(
        counter
            .call_until(Call::Increment, Duration::from_micros(500))
            .await,
        Err(ResidentCallError::Timeout)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(
        counter
            .call_until(Call::Increment, Duration::from_secs(1))
            .await,
        Err(ResidentCallError::Unavailable)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

/// 尝试次数取编译期上限时恰好发出等量真实 ask，随后返回 `Unavailable`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_maximum_retry_budget_makes_exactly_that_many_attempts() {
    use crate::resident::settings::MAX_RESIDENT_CALL_ATTEMPTS;
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(AlwaysNotOwner {
        calls: calls.clone(),
    });
    let (fabric_a, fabric_b) = tcp_pair(Arc::new(Silent), handler).await.expect("tcp_pair");
    let settings = retrying_settings(
        MAX_RESIDENT_CALL_ATTEMPTS,
        Duration::from_secs(10),
        Duration::from_millis(1),
    );
    let service = Arc::new(ResidentService::with_fixed_foreign(
        settings,
        AppState::default(),
        fabric_a.clone(),
        fabric_b.local_id(),
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-max-retry").unwrap());

    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::Unavailable)
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        MAX_RESIDENT_CALL_ATTEMPTS as usize
    );
    let snapshot = service.metrics_snapshot();
    assert_eq!(
        snapshot.call_retry_total,
        u64::from(MAX_RESIDENT_CALL_ATTEMPTS - 1)
    );
    assert_eq!(snapshot.call_unavailable, 1);
}

/// 停用请求排在积压的调用之后：`stop` 最多等 `call_timeout` 就返回 `Timeout`，请求仍在邮箱里按序生效。
#[tokio::test(start_paused = true)]
async fn stop_behind_a_backlog_times_out_and_still_takes_effect() {
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());
    let sleeper = service.resident::<Sleeper>(ResidentId::new("room-backlog").unwrap());
    for _ in 0..3 {
        sleeper.notify(Call::Increment).await.unwrap();
    }
    let started = tokio::time::Instant::now();
    assert_eq!(sleeper.stop().await, Err(ResidentCallError::Timeout));
    let waited = started.elapsed();
    let call_timeout = settings().call_timeout;
    assert!(
        waited >= call_timeout && waited < call_timeout * 2,
        "{waited:?}"
    );
    while service.active() != 0 {
        assert!(
            started.elapsed() < kxed_core::testing::EVENT_LIMIT,
            "the queued stop never ran"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(service.metrics_snapshot().deactivate_stopped, 1);
}
