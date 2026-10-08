#[path = "../support/panic_logs.rs"]
mod panic_logs;
#[path = "../support/panics.rs"]
mod panics;
use crate::support;

use kxed_task::{
    CancelOutcome, InstanceTrigger, ResultReadError, TaskOptions, TaskOutcome, TaskService,
    TaskSettings, TaskStatus,
};
use std::time::Duration;
use support::{gate, options, settle, wait_for, EchoTask, GateTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.result_ttl = Duration::from_secs(5);
    settings.admission_deadline = Duration::from_secs(2);
    settings.control_deadline = Some(Duration::from_secs(2));
    settings
}

#[tokio::test]
async fn handler_and_graph_panics_count_each_attempt_without_poisoning_the_scheduler() {
    let logs = panic_logs::Logs::install();
    let service = TaskService::new(settings()).unwrap();
    panics::verify(&service).await;
    service.shutdown().await.unwrap();
    logs.verify();
}

/// 一条 `name{label="value"} n` 计数器的当前值，只读 Prometheus 文本输出。
fn counter(metrics: &str, needle: &str) -> f64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(needle))
        .unwrap_or_else(|| panic!("missing `{needle}` line in metrics output:\n{metrics}"))
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("non-numeric value for `{needle}`"))
}

/// attempt / route / result_read / duration 四条 series 必须真的有写入点，
/// 而不是渲染出来恒为 0 的占位。
#[tokio::test(start_paused = true)]
async fn attempt_route_read_and_duration_series_are_recorded() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<GateTask>().unwrap();

    // 用 gate 把 handler 停在中间再推进虚拟时钟：`start_paused` 下不消耗时间的
    // Task 会让 duration 恒为 0，测不出「有没有写入点」。
    let handle = service
        .submit(
            GateTask {
                id: 9_501,
                padding: Vec::new(),
                cooperative: false,
            },
            InstanceTrigger::Now,
            options(128),
        )
        .await
        .unwrap();
    settle().await;
    tokio::time::advance(Duration::from_millis(50)).await;
    gate(9_501).notify_waiters();
    assert!(matches!(
        handle.result().await.unwrap().as_ref(),
        TaskOutcome::Succeeded(_)
    ));

    let metrics = service.render_metrics();
    assert!(counter(&metrics, "kxed_task_attempt_total{outcome=\"success\"} ") >= 1.0);
    assert!(counter(&metrics, "kxed_task_route_total{scope=\"local\"} ") >= 1.0);
    assert!(counter(&metrics, "kxed_task_result_read_total{outcome=\"ok\"} ") >= 1.0);
    let series = "mode=\"normal\",status=\"succeeded\"";
    let inf = format!("kxed_task_duration_seconds_bucket{{{series},le=\"+Inf\"}} ");
    assert_eq!(counter(&metrics, &inf), 1.0);
    let fast = format!("kxed_task_duration_seconds_bucket{{{series},le=\"0.025\"}} ");
    assert_eq!(counter(&metrics, &fast), 0.0);
    let count = format!("kxed_task_duration_seconds_count{{{series}}} ");
    assert_eq!(counter(&metrics, &count), 1.0);
    assert!(
        counter(
            &metrics,
            &format!("kxed_task_duration_seconds_sum{{{series}}} ")
        ) > 0.0
    );
    assert!(metrics.contains("# TYPE kxed_task_duration_seconds histogram"));
    assert!(!metrics.contains("kxed_task_duration_seconds_total"));

    tokio::time::advance(Duration::from_secs(6)).await;
    settle().await;
    assert_eq!(
        handle.result().await.unwrap_err(),
        ResultReadError::ResultExpired
    );
    assert!(
        counter(
            &service.render_metrics(),
            "kxed_task_result_read_total{outcome=\"expired\"} "
        ) >= 1.0
    );
    service.shutdown().await.unwrap();
}

/// `kxed_task_results_bytes` 是已发布结果的实际 encoded 字节，`kxed_task_result_reserved_bytes` 是 result pool 按声明上限预留的 ownership。
/// 有 Task 在 running 时预留仍是上限，两者必然不等；全部结算后预留收缩到实际 wire 而重新相等；TTL 过期后一起归零。
#[tokio::test(start_paused = true)]
async fn reserved_result_ownership_exceeds_published_bytes_while_work_is_in_flight() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    service.register_normal::<GateTask>().unwrap();

    let published_handle = service
        .submit(
            EchoTask(vec![7]),
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(4_096),
        )
        .await
        .unwrap();
    assert!(matches!(
        published_handle.result().await.unwrap().as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    let running_handle = service
        .submit(
            GateTask {
                id: 9_502,
                padding: Vec::new(),
                cooperative: false,
            },
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(4_096),
        )
        .await
        .unwrap();
    wait_for(&running_handle, TaskStatus::Running).await;

    let metrics = service.render_metrics();
    let published = counter(&metrics, "kxed_task_results_bytes ");
    let reserved = counter(&metrics, "kxed_task_result_reserved_bytes ");
    assert!(published > 0.0, "已发布结果必须计入实际字节");
    assert!(
        reserved >= published + 4_096.0,
        "in-flight Task 的预留 {reserved} 必须仍按声明上限持有，实际发布只有 {published}"
    );

    gate(9_502).notify_waiters();
    assert!(matches!(
        running_handle.result().await.unwrap().as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    let metrics = service.render_metrics();
    assert_eq!(
        counter(&metrics, "kxed_task_result_reserved_bytes "),
        counter(&metrics, "kxed_task_results_bytes "),
        "全部结算后预留必须收缩到实际 wire"
    );

    tokio::time::advance(Duration::from_secs(6)).await;
    settle().await;
    let metrics = service.render_metrics();
    assert_eq!(counter(&metrics, "kxed_task_results_bytes "), 0.0);
    assert_eq!(counter(&metrics, "kxed_task_result_reserved_bytes "), 0.0);
    service.shutdown().await.unwrap();
}

/// 显式内存模式以本机结果 ledger 为准：还没运行就被取消的任务同样计一次终态，时长与次数一起更新。
#[tokio::test]
async fn cancelling_a_scheduled_task_counts_one_cancelled_terminal() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit_after(EchoTask(vec![1]), Duration::from_secs(60), options(128))
        .await
        .unwrap();
    assert_eq!(handle.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(handle.cancel().await.unwrap(), CancelOutcome::Cancelled);
    let metrics = service.render_metrics();
    let cancelled = "kxed_task_terminal_total{mode=\"normal\",status=\"cancelled\"} ";
    assert_eq!(counter(&metrics, cancelled), 1.0);
    let duration = "kxed_task_duration_seconds_count{mode=\"normal\",status=\"cancelled\"} ";
    assert_eq!(counter(&metrics, duration), 1.0);
    service.shutdown().await.unwrap();
}
