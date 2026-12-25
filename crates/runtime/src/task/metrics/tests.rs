use super::TaskMetrics;
use crate::task::{TaskMode, TaskStatus};
use std::time::Duration;

fn line<'a>(metrics: &'a str, prefix: &str) -> Option<&'a str> {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .map(str::trim)
}

#[test]
fn queue_wait_series_are_kept_apart_by_queue_and_name() {
    let metrics = TaskMetrics::default();
    metrics.record_queue_wait("default", "orders.charge", Duration::from_millis(2));
    metrics.record_queue_wait("default", "orders.charge", Duration::from_secs(2));
    metrics.record_queue_wait("reports", "reports.export", Duration::from_secs(7_200));
    let text = metrics.render(Default::default());
    let charge = "queue=\"default\",name=\"orders.charge\"";
    let count = format!("kxed_task_queue_wait_seconds_count{{{charge}}} ");
    assert_eq!(line(&text, &count), Some("2"));
    let fastest = format!("kxed_task_queue_wait_seconds_bucket{{{charge},le=\"0.005\"}} ");
    assert_eq!(line(&text, &fastest), Some("1"));
    let within = format!("kxed_task_queue_wait_seconds_bucket{{{charge},le=\"2.5\"}} ");
    assert_eq!(line(&text, &within), Some("2"));
    let export = "queue=\"reports\",name=\"reports.export\"";
    let hour = format!("kxed_task_queue_wait_seconds_bucket{{{export},le=\"3600\"}} ");
    assert_eq!(line(&text, &hour), Some("0"));
    let inf = format!("kxed_task_queue_wait_seconds_bucket{{{export},le=\"+Inf\"}} ");
    assert_eq!(line(&text, &inf), Some("1"));
    let sum = format!("kxed_task_queue_wait_seconds_sum{{{export}}} ");
    assert_eq!(line(&text, &sum), Some("7200"));
}

#[test]
fn duration_series_carry_the_task_name() {
    let metrics = TaskMetrics::default();
    let elapsed = Duration::from_millis(30);
    metrics.record_terminal(
        "orders.charge",
        TaskMode::Normal,
        TaskStatus::Succeeded,
        elapsed,
    );
    metrics.record_terminal(
        "orders.refund",
        TaskMode::Normal,
        TaskStatus::Succeeded,
        elapsed,
    );
    metrics.record_terminal("orders.refund", TaskMode::Normal, TaskStatus::Dead, elapsed);
    let text = metrics.render(Default::default());
    let count = |state: &str, name: &str| {
        let prefix = format!(
            "kxed_task_duration_seconds_count{{mode=\"normal\",state=\"{state}\",name=\"{name}\"}} "
        );
        line(&text, &prefix).map(str::to_owned)
    };
    assert_eq!(count("succeeded", "orders.charge").as_deref(), Some("1"));
    assert_eq!(count("succeeded", "orders.refund").as_deref(), Some("1"));
    assert_eq!(count("dead", "orders.refund").as_deref(), Some("1"));
    assert_eq!(count("dead", "orders.charge"), None);
    let terminal = "kxed_task_terminal_total{mode=\"normal\",state=\"succeeded\"} ";
    assert_eq!(line(&text, terminal), Some("2"));
}

#[test]
fn label_values_are_escaped() {
    let metrics = TaskMetrics::default();
    metrics.record_queue_wait("default", "odd\"name\\", Duration::ZERO);
    let text = metrics.render(Default::default());
    let count = "kxed_task_queue_wait_seconds_count{queue=\"default\",name=\"odd\\\"name\\\\\"} ";
    assert_eq!(line(&text, count), Some("1"));
}

#[test]
fn both_histograms_are_declared_before_any_sample() {
    let text = TaskMetrics::render_idle();
    assert!(text.contains("# TYPE kxed_task_duration_seconds histogram"));
    assert!(text.contains("# TYPE kxed_task_queue_wait_seconds histogram"));
    assert!(!text.contains("kxed_task_queue_wait_seconds_bucket"));
}
