use crate::support;

use futures_util::FutureExt;
use kxed_runtime::task::{
    TaskService, TaskServiceError, TaskSettings, TaskStatus, TaskSubmitError,
};
use std::panic::AssertUnwindSafe;
use std::time::Duration;
use support::{wait_for, EchoTask, GateTask};

async fn reject_unrepresentable_setting(field: &'static str) {
    let mut settings = TaskSettings::default();
    match field {
        "admission_timeout" => settings.admission_timeout = Duration::MAX,
        "control_timeout" => settings.control_timeout = Some(Duration::MAX),
        _ => unreachable!(),
    }
    match TaskService::new(settings) {
        Err(TaskServiceError::Settings(error)) => assert_eq!(error.field, field),
        Err(error) => panic!("unexpected construction failure: {error}"),
        Ok(service) => {
            service.register_normal::<EchoTask>().unwrap();
            let operation = AssertUnwindSafe(async {
                if field == "admission_timeout" {
                    service
                        .submit(EchoTask(vec![1]))
                        .max_result(128)
                        .await
                        .unwrap();
                } else {
                    service.drain().await.unwrap();
                }
            })
            .catch_unwind()
            .await;
            service.shutdown_for(Duration::from_secs(1)).await.unwrap();
            panic!(
                "invalid {field} was accepted; the subsequent operation panicked: {}",
                operation.is_err()
            );
        }
    }
}

#[tokio::test]
async fn a_task_service_rejects_an_unrepresentable_admission_timeout_before_starting() {
    reject_unrepresentable_setting("admission_timeout").await;
}

#[tokio::test]
async fn a_task_service_rejects_an_unrepresentable_control_timeout_before_starting() {
    reject_unrepresentable_setting("control_timeout").await;
}

#[tokio::test]
async fn an_explicit_large_drain_window_closes_admission_without_overflowing() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .submit(EchoTask(vec![1]))
        .max_result(128)
        .await
        .unwrap();
    first.outcome().await.unwrap();
    let drained = AssertUnwindSafe(service.drain_for(Duration::MAX))
        .catch_unwind()
        .await;
    let closed = matches!(
        service.submit(EchoTask(vec![2])).max_result(128).await,
        Err(TaskSubmitError::Closed)
    );
    service.shutdown().await.unwrap();
    assert!(
        drained.is_ok_and(|result| result.is_ok()),
        "large explicit drain window panicked or failed"
    );
    assert!(closed, "drain must close external admission");
}

#[tokio::test]
async fn an_explicit_large_shutdown_window_still_cancels_owned_work() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<GateTask>().unwrap();
    let first = service
        .submit(GateTask {
            id: 98_001,
            padding: vec![],
            cooperative: false,
        })
        .max_result(128)
        .await
        .unwrap();
    wait_for(&first, TaskStatus::Running).await;
    let shutdown = AssertUnwindSafe(service.shutdown_for(Duration::MAX))
        .catch_unwind()
        .await;
    let status = first.status().await.unwrap();
    service.shutdown().await.unwrap();
    assert!(
        shutdown.is_ok_and(|result| result.is_ok()),
        "large explicit shutdown window panicked or failed"
    );
    assert_eq!(status, TaskStatus::Cancelled);
    assert_eq!(service.queue_depth(), 0);
}

#[tokio::test]
async fn direct_task_settings_keep_large_representable_budgets_usable() {
    let mut settings = TaskSettings::default();
    settings.admission_timeout = Duration::from_secs(2 * 365 * 24 * 60 * 60);
    settings.control_timeout = Some(settings.admission_timeout);
    let service = TaskService::new(settings).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .submit(EchoTask(vec![1]))
        .max_result(128)
        .await
        .unwrap();
    assert_eq!(
        first.outcome().await.unwrap().as_ref(),
        &kxed_runtime::task::TaskOutcome::Succeeded(vec![1])
    );
    service.shutdown().await.unwrap();
}

/// 只调短租期时，未显式设置的控制期限与轮询间隔随租期的三分之一收窄，持久配置照常通过校验。
#[test]
fn unset_control_timeout_and_poll_interval_follow_a_third_of_the_lease() {
    let mut settings = TaskSettings::default();
    assert_eq!(settings.control_timeout(), Duration::from_secs(1));
    assert_eq!(settings.storage_poll_interval(), Duration::from_millis(100));
    settings.storage_lease_duration = Duration::from_millis(240);
    assert_eq!(settings.control_timeout(), Duration::from_millis(80));
    assert_eq!(settings.storage_poll_interval(), Duration::from_millis(80));
    settings.validate_durable().unwrap();
    settings.control_timeout = Some(Duration::from_millis(50));
    assert_eq!(settings.control_timeout(), Duration::from_millis(50));
    settings.validate_durable().unwrap();
}

/// 显式值越过租期的三分之一时仍以原字段名报错，不被推导值悄悄替换。
#[test]
fn explicit_values_above_a_third_of_the_lease_name_their_field() {
    let mut settings = TaskSettings::default();
    settings.storage_lease_duration = Duration::from_secs(3);
    settings.control_timeout = Some(Duration::from_secs(2));
    assert_eq!(
        settings.validate_durable().unwrap_err().field,
        "control_timeout"
    );
    let mut settings = TaskSettings::default();
    settings.storage_lease_duration = Duration::from_secs(3);
    settings.storage_poll_interval = Some(Duration::from_secs(2));
    assert_eq!(
        settings.validate().unwrap_err().field,
        "storage_poll_interval"
    );
}
