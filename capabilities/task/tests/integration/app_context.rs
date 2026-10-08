#[path = "../support/app_context.rs"]
mod business;
use crate::support;

use business::{
    BusinessConfig, BusinessMap, BusinessPlugin, BusinessReduce, BusinessService, ReadBusiness,
    Snapshot,
};
use kxed_core::plugin::PluginManager;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::ConfigLoader;
use kxed_task::{
    CronOccurrenceCursor, CronSchedule, InstanceTrigger, TaskOptions, TaskOutcome, TaskPlugin,
    TaskService, TaskSettings,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::adapters::ForwardAdapter;

fn options() -> TaskOptions {
    TaskOptions::default().with_max_result(256)
}

async fn boot(host: u32, task: TaskPlugin) -> RunningPluginHarness {
    let app = PluginHarness::new()
        .config(BusinessConfig { limit: host * 10 })
        .plugin(task)
        .plugin(BusinessPlugin(host))
        .boot()
        .await
        .unwrap();
    let service = app.require_state::<TaskService>().unwrap();
    service.register_normal::<ReadBusiness>().unwrap();
    service.register_map::<BusinessMap>().unwrap();
    service.register_map_reduce::<BusinessReduce>().unwrap();
    app
}

fn snapshot(host: u32, cron: bool) -> Snapshot {
    Snapshot {
        host,
        limit: host * 10,
        cron,
    }
}

async fn assert_execution(service: &TaskService, host: u32, executor: u32) {
    let task = service
        .submit(ReadBusiness, InstanceTrigger::Now, options())
        .await
        .unwrap();
    let result = task.result().await.unwrap();
    assert_eq!(
        result.as_ref(),
        &TaskOutcome::Succeeded(snapshot(executor, false))
    );

    let reduce = service
        .submit(BusinessReduce::default(), InstanceTrigger::Now, options())
        .await
        .unwrap();
    let result = reduce.result().await.unwrap();
    assert_eq!(
        result.as_ref(),
        &TaskOutcome::Succeeded(vec![
            snapshot(host, false),
            snapshot(executor, false),
            snapshot(host, false)
        ])
    );

    let map = service
        .submit(BusinessMap, InstanceTrigger::Now, options())
        .await
        .unwrap();
    assert!(
        matches!(map.result().await.unwrap().as_ref(), TaskOutcome::Succeeded(report) if report.succeeded == 1)
    );
}

#[tokio::test]
async fn all_local_task_modes_use_the_host_business_service_and_config() {
    let mut app = boot(1, TaskPlugin::new(TaskSettings::default())).await;
    let service = app.require_state::<TaskService>().unwrap();
    assert_execution(&service, 1, 1).await;
    let business = app.require_state::<BusinessService>().unwrap();
    assert_eq!(
        *business.stages.lock().unwrap(),
        [
            "normal",
            "map-reduce-map",
            "normal",
            "reduce",
            "map",
            "normal"
        ]
    );
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn remote_tasks_use_executor_services_while_mapper_and_reducer_use_their_host() {
    let mut destination = boot(2, TaskPlugin::new(TaskSettings::default())).await;
    let remote = destination.require_state::<TaskService>().unwrap();
    let mut source = boot(
        1,
        TaskPlugin::new(TaskSettings::default())
            .with_adapter(Arc::new(ForwardAdapter { dest: remote })),
    )
    .await;
    let service = source.require_state::<TaskService>().unwrap();
    assert_execution(&service, 1, 2).await;
    let source_business = source.require_state::<BusinessService>().unwrap();
    let remote_business = destination.require_state::<BusinessService>().unwrap();
    assert_eq!(
        *source_business.stages.lock().unwrap(),
        ["map-reduce-map", "reduce", "map"]
    );
    assert_eq!(
        *remote_business.stages.lock().unwrap(),
        ["normal", "normal", "normal"]
    );
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}

#[tokio::test]
async fn cron_occurrences_receive_execution_host_context() {
    let mut destination = boot(2, TaskPlugin::new(TaskSettings::default())).await;
    let remote = destination.require_state::<TaskService>().unwrap();
    let mut source = boot(
        1,
        TaskPlugin::new(TaskSettings::default())
            .with_adapter(Arc::new(ForwardAdapter { dest: remote })),
    )
    .await;
    let service = source.require_state::<TaskService>().unwrap();
    let cron = service
        .schedule_cron(
            ReadBusiness,
            CronSchedule::parse("* * * * * * *").unwrap(),
            options(),
        )
        .await
        .unwrap();
    let occurrence = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            if let Some(occurrence) = cron
                .occurrences(CronOccurrenceCursor::Start, 1)
                .await
                .unwrap()
                .pop()
            {
                break occurrence;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let result = occurrence.handle().result().await.unwrap();
    assert_eq!(result.as_ref(), &TaskOutcome::Succeeded(snapshot(2, true)));
    cron.cancel().await.unwrap();
    source.shutdown().await.unwrap();
    destination.shutdown().await.unwrap();
}

#[tokio::test]
async fn standalone_context_shares_the_caller_supplied_app_state() {
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("task_business.limit", 70)
        .unwrap()
        .load()
        .unwrap();
    manager.provide(config).unwrap();
    let service =
        TaskService::with_app_state(TaskSettings::default(), manager.app_state()).unwrap();
    let business = manager
        .provide(BusinessService {
            host: 7,
            stages: Mutex::new(Vec::new()),
        })
        .unwrap();
    service.register_normal::<ReadBusiness>().unwrap();
    let task = service
        .submit(ReadBusiness, InstanceTrigger::Now, options())
        .await
        .unwrap();
    assert_eq!(
        task.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(snapshot(7, false))
    );
    assert_eq!(*business.stages.lock().unwrap(), ["normal"]);
    service.shutdown().await.unwrap();
    manager.shutdown().await.unwrap();
}
