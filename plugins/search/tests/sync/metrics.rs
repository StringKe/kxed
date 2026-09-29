use crate::engine::BatchFault;
use crate::fixture::sqlite;
use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusHandle};
use std::time::Duration;

fn sample(handle: &PrometheusHandle, name: &str, labels: &str) -> Option<f64> {
    let prefix = format!("{name}{{{labels}}} ");
    handle
        .render()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
        .map(|value| value.trim().parse().unwrap())
}

/// relay 每轮结束刷新积压指标：引擎不可达时积压与延迟可见，送达后归零。
#[tokio::test]
async fn lag_and_outcome_metrics_follow_the_backlog() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    fixture.engine.fail_batches(BatchFault::Unavailable, 1);
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    tokio::time::sleep(Duration::from_millis(30)).await;

    let relay = fixture.relay();
    relay.run_once().await.unwrap();
    let index = "index=\"sync_items\"";
    assert_eq!(
        sample(&handle, "kxed_search_sync_pending", index),
        Some(2.0)
    );
    let lag = sample(&handle, "kxed_search_sync_lag_seconds", index).unwrap();
    assert!(lag >= 0.03, "lag {lag}");
    let unavailable = "index=\"sync_items\",outcome=\"unavailable\"";
    assert_eq!(
        sample(&handle, "kxed_search_sync_ops_total", unavailable),
        Some(2.0)
    );

    tokio::time::sleep(Duration::from_millis(60)).await;
    let report = relay.run_once().await.unwrap();
    assert_eq!(report.applied, 2);
    assert_eq!(
        sample(&handle, "kxed_search_sync_pending", index),
        Some(0.0)
    );
    assert_eq!(
        sample(&handle, "kxed_search_sync_lag_seconds", index),
        Some(0.0)
    );
    let applied = "index=\"sync_items\",outcome=\"applied\"";
    assert_eq!(
        sample(&handle, "kxed_search_sync_ops_total", applied),
        Some(2.0)
    );
    let batches = handle.render().lines().find_map(|line| {
        line.strip_prefix("kxed_search_sync_batches_total ")
            .map(str::to_owned)
    });
    assert_eq!(batches.as_deref(), Some("2"));
}
