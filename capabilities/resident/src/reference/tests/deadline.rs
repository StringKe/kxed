use super::*;

struct Sleeper;

impl Resident for Sleeper {
    type Call = Call;
    type Reply = Reply;
    type Error = Error;
    const NAMESPACE: &'static str = "kxed.resident.tests.reference-sleeper";
    const KIND: u16 = 40_610;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(Sleeper) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Call,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Reply, Error>> {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(60)).await;
            Ok(Reply::Count(1))
        })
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
    let counter = service.of::<Counter>(ResidentId::new("room-expired").unwrap());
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

/// 停用请求排在积压的调用之后：`stop` 最多等 `call_timeout` 就返回 `Timeout`，请求仍在邮箱里按序生效。
#[tokio::test(start_paused = true)]
async fn stop_behind_a_backlog_times_out_and_still_takes_effect() {
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());
    let sleeper = service.of::<Sleeper>(ResidentId::new("room-backlog").unwrap());
    for _ in 0..3 {
        sleeper.notify(Call::Increment).await.unwrap();
    }
    let started = tokio::time::Instant::now();
    assert_eq!(sleeper.stop().await, Err(ResidentCallError::Timeout));
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(200) && waited < Duration::from_millis(400),
        "{waited:?}"
    );
    while service.active() != 0 {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the queued stop never ran"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(service.metrics_snapshot().deactivate_stopped, 1);
}
