use super::rebind_fixtures::two_guards;
use crate::{AuthMetrics, UnavailableCause};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// drain 中止在飞的旧 ID 重试时与重试用尽同样计入 `cookie_store`。
#[tokio::test]
async fn a_retirement_retry_abandoned_at_shutdown_counts_as_a_cookie_store_failure() {
    let mut fixture = two_guards(super::harness()).await;
    let gate = fixture.user_gate.clone();
    gate.down.store(true, Ordering::SeqCst);
    fixture.delete_down.store(true, Ordering::SeqCst);
    let revokes = gate.revokes.load(Ordering::SeqCst);
    fixture.admin.cycle_session(&fixture.session).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while gate.revokes.load(Ordering::SeqCst) == revokes {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no retirement retry ran while the stores were down");

    let failures = UnavailableCause::CookieStore.count();
    fixture.running.shutdown().await.unwrap();
    assert!(UnavailableCause::CookieStore.count() > failures);
}

/// 旧 ID 重试里认证存储的超时计入 `path="background"`，不混进请求路径。
#[tokio::test]
async fn a_store_timeout_inside_the_retirement_retry_counts_as_background() {
    let harness = super::harness().config_override("auth.stateful.operation_timeout_seconds", 1);
    let mut fixture = two_guards(harness).await;
    let metrics = fixture.running.state::<AuthMetrics>().unwrap();
    let gate = fixture.user_gate.clone();
    for down in [&gate.down, &gate.revoke_held, &fixture.delete_down] {
        down.store(true, Ordering::SeqCst);
    }
    fixture.admin.cycle_session(&fixture.session).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while metrics.store_timeouts("user", "background") == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the hung revoke inside the retry was not counted as a background timeout");
    assert_eq!(metrics.store_timeouts("user", "request"), 0);
    fixture.running.shutdown().await.unwrap();
}
