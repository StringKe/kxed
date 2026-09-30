use super::*;
use crate::health::bounded_ping;
use kxed_core::ConfigLoader;
use metrics::{Counter, Gauge, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Counters(Mutex<BTreeMap<String, Arc<AtomicU64>>>);

impl Counters {
    fn value(&self, name: &str) -> u64 {
        let counters = self.0.lock().unwrap();
        counters
            .get(name)
            .map_or(0, |value| value.load(Ordering::Relaxed))
    }
}

impl Recorder for Counters {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}

    fn register_counter(&self, key: &Key, _: &Metadata<'_>) -> Counter {
        let labels: Vec<String> = key
            .labels()
            .map(|label| format!("{}={}", label.key(), label.value()))
            .collect();
        let name = format!("{}{{{}}}", key.name(), labels.join(","));
        let mut counters = self.0.lock().unwrap();
        Counter::from_arc(counters.entry(name).or_default().clone())
    }

    fn register_gauge(&self, _: &Key, _: &Metadata<'_>) -> Gauge {
        Gauge::noop()
    }

    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::noop()
    }
}

fn config(overrides: &[(&str, u64)]) -> Result<Arc<DatabaseConfig>, kxed_core::ConfigError> {
    let mut loader = ConfigLoader::testing()
        .with_override("database.url", "sqlite::memory:")
        .unwrap();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    loader.load().unwrap().section::<DatabaseConfig>()
}

/// 归还 ping 要读完被取消语句的剩余结果，默认期限不能短于业务借连接愿意等待的 acquire 期限。
#[test]
fn the_release_ping_bound_is_independent_of_the_health_probe() {
    let default = config(&[]).unwrap();
    assert_eq!(default.health_check_timeout(), Duration::from_secs(2));
    assert_eq!(default.release_ping_timeout(), Duration::from_secs(5));

    let slow_probe = config(&[
        ("database.acquire_timeout_ms", 1_000),
        ("database.health_check_timeout_ms", 3_000),
    ])
    .unwrap();
    assert_eq!(slow_probe.release_ping_timeout(), Duration::from_secs(3));

    let explicit = config(&[("database.release_ping_timeout_ms", 12_000)]).unwrap();
    assert_eq!(explicit.release_ping_timeout(), Duration::from_secs(12));
    assert_eq!(explicit.health_check_timeout(), Duration::from_secs(2));

    for rejected in [0, 300_001] {
        let error = config(&[("database.release_ping_timeout_ms", rejected)])
            .err()
            .expect("out of range release ping timeout must fail closed")
            .to_string();
        assert!(error.contains("release_ping_timeout_ms"), "{error}");
    }
}

/// 每条因归还 ping 失败被硬关闭的连接都计数，按超时与错误区分，健康归还不计。
#[tokio::test]
async fn closed_releases_are_counted_by_reason() {
    let counters = Counters::default();
    let _guard = metrics::set_default_local_recorder(&counters);
    let timeout = "kxed_database_release_closed_total{reason=timeout}";
    let error = "kxed_database_release_closed_total{reason=error}";

    assert!(bounded_ping(Duration::from_secs(1), async { Ok(()) })
        .await
        .unwrap());
    bounded_ping(Duration::from_millis(20), std::future::pending())
        .await
        .unwrap_err();
    bounded_ping(Duration::from_secs(1), async {
        Err(sea_orm::SqlxError::PoolClosed)
    })
    .await
    .unwrap_err();

    assert_eq!(counters.value(timeout), 1);
    assert_eq!(counters.value(error), 1);
}
