use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;

pub async fn wait_until(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    while !predicate() {
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
