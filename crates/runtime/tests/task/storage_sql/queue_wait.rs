use super::service_support::{settings, settled, until, Host, Probe};
use super::support::DatabaseFixture;
use kxed_runtime::task::{QueueSettings, TaskOutcome, TaskService, DEFAULT_TASK_QUEUE};
use std::sync::Arc;
use std::time::Duration;

const SERIES: &str = "queue=\"default\",name=\"test.stored-probe\"";
const GAP: Duration = Duration::from_millis(300);

fn sample(service: &TaskService, family: &str) -> Option<f64> {
    let prefix = format!("kxed_task_queue_wait_seconds_{family}{{{SERIES}}} ");
    let metrics = service.render_metrics();
    let value = metrics.lines().find_map(|line| line.strip_prefix(&prefix));
    value.map(|value| value.trim().parse().unwrap())
}

/// 提交进程不消费 default 队列，执行进程后启动时队列等待指标计在执行进程上并从存储记录的可执行时刻起算，提交进程无该序列。
#[tokio::test]
async fn a_task_claimed_by_another_process_waits_from_its_stored_due_time() {
    let fixture = DatabaseFixture::new().await;
    let mut submitter = settings();
    submitter.queues = vec![QueueSettings::new(DEFAULT_TASK_QUEUE, 1).with_consume(false)];
    let submitter = Host::with_settings(Arc::new(fixture.store.clone()), 1, submitter).await;
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let handle = submitter
        .service
        .submit(probe)
        .max_result(128)
        .await
        .unwrap();
    tokio::time::sleep(GAP).await;
    let executor = Host::new(Arc::new(fixture.store.clone()), 2).await;
    assert_eq!(
        settled(&handle).await.unwrap().as_ref(),
        &TaskOutcome::Succeeded((2, 0))
    );
    until(|| sample(&executor.service, "count") == Some(1.0)).await;
    assert!(sample(&executor.service, "sum").unwrap() >= GAP.as_secs_f64());
    assert_eq!(sample(&submitter.service, "count"), None);
    executor.service.shutdown().await.unwrap();
    submitter.service.shutdown().await.unwrap();
}
