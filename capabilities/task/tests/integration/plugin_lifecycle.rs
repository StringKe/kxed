use crate::support;

use kxed_core::testing::PluginHarness;
use kxed_task::{
    InstanceTrigger, ResultReadError, TaskOptions, TaskPlugin, TaskService, TaskSettings,
    TaskStatus,
};
use std::time::Duration;
use support::EchoTask;

#[tokio::test]
async fn plugin_exposes_local_service_and_joins_scheduler_on_shutdown() {
    let mut settings = TaskSettings::default();
    settings.scheduled_horizon = Duration::from_secs(60);
    settings.control_deadline = Some(Duration::from_secs(2));
    let mut app = PluginHarness::new()
        .plugin(TaskPlugin::new(settings))
        .boot()
        .await
        .unwrap();
    let service = app.require_state::<TaskService>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let scheduled = service
        .submit(
            EchoTask(vec![1]),
            InstanceTrigger::after(Duration::from_secs(30)).unwrap(),
            TaskOptions::default().with_max_result(128),
        )
        .await
        .unwrap();

    app.shutdown().await.unwrap();
    assert_eq!(scheduled.status().await.unwrap(), TaskStatus::Cancelled);
    assert_eq!(
        scheduled.result().await,
        Err(ResultReadError::ResultExpired)
    );
}
