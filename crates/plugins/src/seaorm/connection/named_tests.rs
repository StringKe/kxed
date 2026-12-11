use super::*;
use kxed_core::testing::geometric_midpoint;
use sea_orm::Database;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::time::sleep;

const CONCURRENT_LIMIT: Duration = Duration::from_millis(60);
const SERIAL_LOWER_BOUND: Duration = Duration::from_millis(360);
const SLOW_POOL_STALL: Duration = Duration::from_millis(400);

async fn mock_watch(names: &[&str]) -> Watch {
    let mut entries = Vec::with_capacity(names.len());
    for name in names {
        let connection = Database::connect("sqlite::memory:").await.unwrap();
        entries.push(((*name).to_owned(), connection, false, false));
    }
    Watch(entries)
}

#[tokio::test]
async fn named_watch_probes_pools_concurrently_with_independent_budgets() {
    let mut watch = mock_watch(&[
        "reporting",
        "warehouse",
        "archive",
        "analytics",
        "billing",
        "audit",
    ])
    .await;
    let upper_bound = geometric_midpoint(CONCURRENT_LIMIT, SERIAL_LOWER_BOUND);

    let started = Instant::now();
    watch
        .probe_with(CONCURRENT_LIMIT, |_, _| {
            Box::pin(async {
                sleep(SLOW_POOL_STALL).await;
                Ok(())
            })
        })
        .await;
    let elapsed = started.elapsed();

    assert!(
        elapsed < upper_bound,
        "expected concurrent named pool timeouts near {CONCURRENT_LIMIT:?}, took {elapsed:?}"
    );
    assert!(watch.0.iter().all(|(_, _, _, failing)| *failing));

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    watch
        .probe_with(CONCURRENT_LIMIT, move |_, _| {
            let calls = Arc::clone(&calls_ref);
            Box::pin(async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        })
        .await;

    assert_eq!(calls.load(Ordering::SeqCst), 6);
    assert!(watch.0.iter().all(|(_, _, _, failing)| !*failing));
}

#[tokio::test]
async fn named_watch_slow_pool_does_not_block_healthy_pool_recovery() {
    let mut watch = mock_watch(&["stalled", "healthy"]).await;
    watch.0[1].3 = true;

    let index = Arc::new(AtomicUsize::new(0));
    let index_ref = Arc::clone(&index);
    watch
        .probe_with(Duration::from_millis(60), move |_, _| {
            let slot = index_ref.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                if slot == 0 {
                    sleep(Duration::from_millis(250)).await;
                }
                Ok(())
            })
        })
        .await;

    assert!(watch.0[0].3, "stalled pool should be marked failing");
    assert!(!watch.0[1].3, "healthy pool should recover immediately");
}
