use super::service_support::{options, settled, until, until_async, Host, Probe};
use super::support::DatabaseFixture;
use kxed_task::{
    CancelOutcome, InstanceTrigger, ResultReadError, TaskLookupError, TaskOutcome, TaskService,
    TaskStatus, TaskStatusError,
};
use std::sync::Arc;
use std::time::Duration;

#[path = "../support/panics.rs"]
mod panics;

#[tokio::test]
async fn durable_handler_and_graph_panics_count_each_attempt_without_poisoning_the_scheduler() {
    let fixture = DatabaseFixture::new().await;
    let service = kxed_task::TaskService::with_storage(
        super::service_support::settings(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    panics::verify(&service).await;
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn durable_cancel_metrics_count_replies_without_shutdown_cleanup() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 7).await;
    let delayed = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::after(Duration::from_secs(60)).unwrap(),
            options(),
        )
        .await
        .unwrap();
    assert_eq!(delayed.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(delayed.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(
        delayed.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );

    let completed = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    assert_eq!(
        settled(&completed).await.unwrap().as_ref(),
        &TaskOutcome::Succeeded((7, 0))
    );
    assert_eq!(
        completed.cancel().await.unwrap(),
        CancelOutcome::TooLate {
            status: TaskStatus::Succeeded
        }
    );
    host.service.shutdown().await.unwrap();
    let metrics = host.service.render_metrics();
    assert!(metrics
        .lines()
        .any(|line| line == "kxed_task_cancel_total{outcome=\"cancelled\"} 2"));
    assert!(metrics
        .lines()
        .any(|line| line == "kxed_task_cancel_total{outcome=\"too_late\"} 1"));
    assert!(metrics
        .lines()
        .any(|line| line == "kxed_task_result_read_total{outcome=\"ok\"} 2"));
}

/// 持久结果过了 `result_ttl`、仍在宽限期内：查询、状态与结果读取都报告已过期，结果读取按 `expired` 计数。
#[tokio::test]
async fn a_stored_result_past_its_retention_reads_as_expired() {
    let fixture = DatabaseFixture::new().await;
    let mut settings = super::service_support::settings();
    settings.result_ttl = Duration::from_secs(2);
    let host = Host::with_settings(Arc::new(fixture.store.clone()), 4, settings).await;
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let task = host
        .service
        .submit(probe, InstanceTrigger::Now, options())
        .await
        .unwrap();
    assert!(matches!(
        settled(&task).await.unwrap().as_ref(),
        TaskOutcome::Succeeded(_)
    ));
    // 到期按存储时钟判断，轮询 lookup 观察；lookup 不计入结果读取指标。
    until_async(async || {
        let lookup = host.service.lookup::<Probe>(task.id()).await;
        lookup.err() == Some(TaskLookupError::Expired)
    })
    .await;
    assert_eq!(task.status().await, Err(TaskStatusError::Expired));
    assert_eq!(
        task.result().await.err(),
        Some(ResultReadError::ResultExpired)
    );
    let expired = "kxed_task_result_read_total{outcome=\"expired\"} ";
    assert_eq!(sample(&host.service, expired), 1.0);
    host.service.shutdown().await.unwrap();
}

pub(super) fn sample(service: &TaskService, prefix: &str) -> f64 {
    let metrics = service.render_metrics();
    let value = metrics.lines().find_map(|line| line.strip_prefix(prefix));
    value.unwrap().trim().parse().unwrap()
}

/// 数据库变慢要在出错之前可见：每次成功的后台存储调用都按 operation 计数并累加耗时。
#[tokio::test]
async fn durable_storage_calls_expose_successes_and_cumulative_time() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 5).await;
    let completed = host
        .service
        .submit(
            Probe {
                wait: false,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    assert_eq!(
        settled(&completed).await.unwrap().as_ref(),
        &TaskOutcome::Succeeded((5, 0))
    );
    host.service.shutdown().await.unwrap();
    let service = &host.service;
    assert!(
        sample(
            service,
            "kxed_task_storage_operations_total{operation=\"claim\"} "
        ) >= 1.0
    );
    assert_eq!(
        sample(
            service,
            "kxed_task_storage_operations_total{operation=\"finish\"} "
        ),
        1.0
    );
    assert!(
        sample(
            service,
            "kxed_task_storage_operation_seconds_total{operation=\"finish\"} "
        ) > 0.0
    );
    assert!(
        sample(
            service,
            "kxed_task_storage_operation_seconds_total{operation=\"claim\"} "
        ) > 0.0
    );
}

fn terminal(service: &TaskService, status: &str) -> u64 {
    let prefix = format!("kxed_task_terminal_total{{mode=\"normal\",status=\"{status}\"}} ");
    let metrics = service.render_metrics();
    let value = metrics.lines().find_map(|line| line.strip_prefix(&prefix));
    value.unwrap().parse().unwrap()
}

/// 持久任务的本机结算只是候选结果：只有存储 finish 胜出才计终态，运行中被取消的执行不提交终态，也不计 `cancelled`。
#[tokio::test]
async fn durable_terminal_counts_only_settlements_the_store_accepted() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 3).await;
    let probe = |wait| Probe { wait, failures: 0 };
    let running = host
        .service
        .submit(probe(true), InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| host.state.attempts.lock().unwrap().len() == 1).await;
    assert_eq!(running.cancel().await.unwrap(), CancelOutcome::Cancelled);
    let completed = host
        .service
        .submit(probe(false), InstanceTrigger::Now, options())
        .await
        .unwrap();
    assert_eq!(
        settled(&completed).await.unwrap().as_ref(),
        &TaskOutcome::Succeeded((3, 0))
    );
    until(|| terminal(&host.service, "succeeded") == 1).await;
    host.service.shutdown().await.unwrap();
    assert_eq!(terminal(&host.service, "succeeded"), 1);
    assert_eq!(terminal(&host.service, "cancelled"), 0);
}
