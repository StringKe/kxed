use std::time::Duration;

/// 等待事件的守护上限，低于 nextest 单用例的 60s。
pub const EVENT_LIMIT: Duration = Duration::from_secs(55);

pub async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

pub async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}
