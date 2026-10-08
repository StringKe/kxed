use super::service_support::{options, settings, settled, until, Host, Probe, EVENT_LIMIT};
use super::support::DatabaseFixture;
use kxed_task::{IdempotencyKey, InstanceTrigger, RetryPolicy, TaskOutcome};
use std::sync::Arc;
use std::time::Duration;

const BACKOFF: Duration = Duration::from_millis(1500);

/// 长退避的重试等待交还记录，不占 lane 0 的领取名额；到期后由领取按检查点继续下一次 attempt。
#[tokio::test]
async fn a_long_retry_backoff_releases_its_claim_slot_and_resumes_at_the_next_attempt() {
    let fixture = DatabaseFixture::new().await;
    let mut config = settings();
    config.running_concurrency = 2;
    config.ready_items = 2;
    config.result_items = 2;
    config.graph_per_root_in_flight = 2;
    config.storage_lease_duration = Duration::from_secs(30);
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 1, config).await;
    for key in ["long-retry-a", "long-retry-b"] {
        let retry = options()
            .with_idempotency_key(IdempotencyKey::new(key).unwrap())
            .with_retry(
                RetryPolicy::fixed(3, BACKOFF)
                    .unwrap()
                    .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
                    .unwrap(),
            );
        let failing = Probe {
            wait: false,
            failures: u32::MAX,
        };
        host.service
            .submit(failing, InstanceTrigger::Now, retry)
            .await
            .unwrap();
    }
    until(|| host.state.attempts.lock().unwrap().len() == 2).await;
    let unrelated = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&unrelated))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(
        host.state.attempts.lock().unwrap()[2],
        0,
        "an unrelated task must run before either retry resumes from its backoff"
    );
    until(|| {
        let attempts = host.state.attempts.lock().unwrap();
        attempts.iter().filter(|attempt| **attempt == 1).count() == 2
    })
    .await;
    host.service.shutdown().await.unwrap();
}
