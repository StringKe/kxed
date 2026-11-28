use kxed_runtime::task::TaskService;
use std::time::Duration;

/// 从 Prometheus 文本里取一个 gauge。`# TYPE` 行的首段是 `#`，不会误命中。
pub fn gauge(metrics: &str, name: &str) -> Option<u64> {
    metrics.lines().find_map(|line| match line.split_once(' ') {
        Some((key, value)) if key == name => value.parse().ok(),
        _ => None,
    })
}

/// 用真实时钟兜底：门禁并行压满机器时固定轮次会在目标出现之前用完。
pub async fn wait_for_gauge(service: &TaskService, name: &str, expected: u64) -> bool {
    let deadline = std::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        if gauge(&service.render_metrics(), name) == Some(expected) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
