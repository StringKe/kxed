use super::rebind_fixtures::two_guards;
use crate::UnavailableCause;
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
    fixture
        .admin
        .cycle_session(&fixture.session)
        .await
        .unwrap();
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
