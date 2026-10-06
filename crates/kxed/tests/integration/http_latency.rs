//! HTTP 耗时直方图按路由模板、method 与状态类分组；`kxed_build_info` 给出进程运行的版本。

use crate::transport_limits::{http_get, transport_config};
use kxed::prelude::*;
use std::time::Duration;

const FAMILY: &str = "kxed_http_request_duration_seconds";

fn sample(metrics: &str, series: &str) -> Option<u64> {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(series)?.strip_prefix(' ')?.parse().ok())
}

fn labels(route: &str, class: &str) -> String {
    format!("method=\"GET\",route=\"{route}\",class=\"{class}\"")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request_durations_are_grouped_by_route_template() {
    let running = App::new()
        .runtime_config(transport_config(&[]))
        .routes(|router| {
            router.get("/users/{id}", || async { "user" });
            router.get("/slow", || async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                "slow"
            });
        })
        .start()
        .await
        .expect("start");
    for path in ["/users/1", "/users/2", "/nope", "/slow"] {
        http_get(running.http, path, "").await;
    }
    let metrics = http_get(running.http, "/metrics", "").await;
    running.shutdown().await.expect("shutdown");

    let users = labels("/users/{id}", "2xx");
    assert_eq!(
        sample(&metrics, &format!("{FAMILY}_count{{{users}}}")),
        Some(2)
    );
    assert_eq!(
        sample(&metrics, &format!("{FAMILY}_bucket{{{users},le=\"+Inf\"}}")),
        Some(2)
    );
    let mut previous = 0;
    for le in [
        "0.005", "0.01", "0.025", "0.05", "0.1", "0.25", "0.5", "1", "+Inf",
    ] {
        let value = sample(&metrics, &format!("{FAMILY}_bucket{{{users},le=\"{le}\"}}"))
            .unwrap_or_else(|| panic!("bucket {le} is exported"));
        assert!(value >= previous, "buckets are cumulative");
        previous = value;
    }

    let unmatched = labels("unmatched", "4xx");
    assert_eq!(
        sample(&metrics, &format!("{FAMILY}_count{{{unmatched}}}")),
        Some(1)
    );
    let slow = labels("/slow", "2xx");
    let bucket = |le: &str| sample(&metrics, &format!("{FAMILY}_bucket{{{slow},le=\"{le}\"}}"));
    assert_eq!(bucket("0.25"), Some(0));
    assert_eq!(bucket("0.5"), Some(1));
}

fn build_info(metrics: &str) -> &str {
    metrics
        .lines()
        .find(|line| line.starts_with("kxed_build_info{"))
        .expect("kxed_build_info is exported")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn build_info_reports_the_kxed_and_application_versions() {
    let versioned = App::new()
        .runtime_config(transport_config(&[]))
        .version("9.9.9")
        .start()
        .await
        .expect("start");
    let metrics = http_get(versioned.http, "/metrics", "").await;
    versioned.shutdown().await.expect("shutdown");
    let expected = format!(
        "kxed_build_info{{kxed_version=\"{}\",app_version=\"9.9.9\",hello_version=\"{}\",revision=",
        env!("CARGO_PKG_VERSION"),
        kxed_fabric::HELLO_VERSION
    );
    let line = build_info(&metrics);
    assert!(line.starts_with(&expected), "{line}");
    assert!(line.ends_with(",panic=\"unwind\"} 1"), "{line}");

    let unversioned = App::new()
        .runtime_config(transport_config(&[]))
        .start()
        .await
        .expect("start");
    let metrics = http_get(unversioned.http, "/metrics", "").await;
    unversioned.shutdown().await.expect("shutdown");
    assert!(build_info(&metrics).contains("app_version=\"unknown\""));

    let too_long = App::new()
        .runtime_config(transport_config(&[]))
        .version("v".repeat(65))
        .start()
        .await;
    assert!(too_long.is_err(), "an oversized version fails startup");
}
