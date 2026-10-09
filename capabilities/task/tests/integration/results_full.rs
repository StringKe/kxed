use crate::support;

use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use kxed_task::{InstanceTrigger, TaskOutcome, TaskService, TaskSettings, TaskSubmitError};
use std::time::Duration;
use support::{options, EchoTask};

/// 结果保留区只在 retention 到期时腾出：占满时立即拒绝，不在 admission 期限内空等。
#[tokio::test(start_paused = true)]
async fn a_full_result_retention_rejects_immediately_and_counts_its_own_reason() {
    let mut settings = TaskSettings::default();
    settings.result_items = 1;
    settings.result_ttl = Duration::from_secs(3_600);
    settings.admission_deadline = UNTESTED_LEASE;
    let service = TaskService::new(settings).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let retained = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    assert_eq!(
        retained.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );
    // admission 期限远长于守护上限：守护上限内拿到结果只能是立即拒绝。
    let rejected = tokio::time::timeout(
        EVENT_LIMIT,
        service.submit(EchoTask(vec![2]), InstanceTrigger::Now, options(128)),
    )
    .await
    .expect("a full result retention rejects without waiting for the admission deadline");
    assert!(
        matches!(rejected, Err(TaskSubmitError::ResultsFull)),
        "{rejected:?}"
    );
    let metrics = service.render_metrics();
    assert!(
        metrics.contains("kxed_task_reject_total{scope=\"admission\",reason=\"results_full\"} 1\n"),
        "{metrics}"
    );
    service.shutdown().await.unwrap();
}
