use super::{until, DatabaseFixture, FaultStore, Host};
use crate::service_support::settings;
use std::sync::atomic::Ordering;
use std::time::Duration;

fn metric(metrics: &str, series: &str) -> f64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' '))
        .unwrap_or_else(|| panic!("missing {series}: {metrics}"))
        .parse()
        .unwrap()
}

async fn watched(offset_millis: i64) -> (Host, std::sync::Arc<FaultStore>, DatabaseFixture) {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut settings = settings();
    settings.storage_lease_duration = Duration::from_millis(300);
    settings.control_deadline = Some(Duration::from_millis(100));
    let host = Host::with_settings(store.clone(), 1, settings).await;
    // 先让 watch 取到未偏移的基准样本，再注入偏移模拟数据库主机的时钟被调整。
    tokio::time::sleep(Duration::from_millis(150)).await;
    store
        .clock_offset_millis
        .store(offset_millis, Ordering::Release);
    (host, store, fixture)
}

#[tokio::test]
async fn a_storage_clock_that_jumps_forward_is_counted_and_reported_as_an_offset() {
    let (host, _store, _fixture) = watched(5_000).await;
    let jumps = "kxed_task_storage_clock_jump_total{direction=\"forward\"}";
    until(|| metric(&host.service.render_metrics(), jumps) == 1.0).await;
    let metrics = host.service.render_metrics();
    let offset = metric(&metrics, "kxed_task_storage_clock_offset_seconds");
    assert!((4.0..6.0).contains(&offset), "{offset}");
    assert_eq!(
        metric(
            &metrics,
            "kxed_task_storage_clock_jump_total{direction=\"backward\"}"
        ),
        0.0
    );
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_storage_clock_that_jumps_backward_is_counted() {
    let (host, _store, _fixture) = watched(-5_000).await;
    let jumps = "kxed_task_storage_clock_jump_total{direction=\"backward\"}";
    until(|| metric(&host.service.render_metrics(), jumps) == 1.0).await;
    let offset = metric(
        &host.service.render_metrics(),
        "kxed_task_storage_clock_offset_seconds",
    );
    assert!((-6.0..-4.0).contains(&offset), "{offset}");
    host.service.shutdown().await.unwrap();
}
