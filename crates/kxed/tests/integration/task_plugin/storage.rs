use super::{options, FacadeMap, FacadeReduce, FacadeTask};
use kxed::task_storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStore};
use kxed::{
    App, ConfigLoader, CronOccurrenceCursor, CronSchedule, RuntimeConfig, TaskOutcome, TaskService,
    TaskStatus,
};
use std::sync::Arc;
use std::time::Duration;

fn config(url: &str, execution: bool) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing();
    for key in [
        "fabric.cluster.bind",
        "fabric.gossip.bind",
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
    ] {
        loader = loader.with_override(key, "127.0.0.1:0").unwrap();
    }
    let repository = loader
        .with_override("tasks.storage.url", url)
        .unwrap()
        .with_override("tasks.execution.enabled", execution)
        .unwrap()
        .with_override("tasks.scheduling.enabled", execution)
        .unwrap()
        .with_override("tasks.storage.poll_interval", "10ms")
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
}

#[tokio::test]
async fn facade_recovers_tasks_graphs_and_cron_after_restarting_the_same_application() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let first = App::new()
        .runtime_config(config(&url, false))
        .start()
        .await
        .unwrap();
    let service = first.state::<TaskService>().unwrap();
    let normal = FacadeTask(41)
        .submit(&service, options())
        .await
        .unwrap()
        .id();
    let delayed = FacadeTask(42)
        .submit_after(&service, Duration::from_millis(100), options())
        .await
        .unwrap()
        .id();
    let graph = FacadeReduce(9)
        .submit(&service, options())
        .await
        .unwrap()
        .id();
    let schedule = FacadeMap(7)
        .schedule_cron(
            &service,
            CronSchedule::parse("* * * * * * *").unwrap(),
            options(),
        )
        .await
        .unwrap()
        .id();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        service
            .lookup::<FacadeTask>(normal)
            .await
            .unwrap()
            .status()
            .await
            .unwrap(),
        TaskStatus::Queued
    );
    first.shutdown().await.unwrap();

    let second = App::new()
        .runtime_config(config(&url, true))
        .start()
        .await
        .unwrap();
    let service = second.state::<TaskService>().unwrap();
    for (id, expected) in [(normal, 42), (delayed, 43)] {
        let handle = service.lookup::<FacadeTask>(id).await.unwrap();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), handle.result())
                .await
                .unwrap()
                .unwrap()
                .as_ref(),
            &TaskOutcome::Succeeded(expected)
        );
    }
    let graph = service.lookup::<FacadeReduce>(graph).await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), graph.result())
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded(9)
    );
    let schedule = service
        .lookup_schedule::<FacadeMap>(schedule)
        .await
        .unwrap();
    let occurrence = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let page = schedule
                .occurrences(CronOccurrenceCursor::Start, 1)
                .await
                .unwrap();
            if let Some(occurrence) = page.into_iter().next() {
                return occurrence;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), occurrence.handle().result())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Succeeded(report) if report.accepted == 1 && report.succeeded == 1)
    );
    second.shutdown().await.unwrap();
}

#[tokio::test]
async fn facade_uses_injected_storage_without_closing_the_callers_pool() {
    let directory = tempfile::tempdir().unwrap();
    let store = SqlTaskStore::connect(&SqlTaskStoreConfig {
        url: format!(
            "sqlite://{}?mode=rwc",
            directory.path().join("tasks.sqlite").display()
        )
        .into(),
        ..Default::default()
    })
    .await
    .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .task_store(Arc::new(store.clone()))
        .start()
        .await
        .unwrap();
    let service = running.state::<TaskService>().unwrap();
    let task = FacadeTask(8).submit(&service, options()).await.unwrap();
    assert_eq!(
        task.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(9)
    );
    running.shutdown().await.unwrap();
    store.health().await.unwrap();
    assert_eq!(
        store
            .inspect(task.id())
            .await
            .unwrap()
            .found()
            .unwrap()
            .status,
        TaskStatus::Succeeded
    );
    store.close().await.unwrap();
}

#[tokio::test]
async fn invalid_storage_fails_startup_without_exposing_credentials_or_losing_the_app_slot() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}/missing/sentinel-password.sqlite?mode=rw",
        directory.path().display()
    );
    let error = App::new()
        .runtime_config(config(&url, true))
        .start()
        .await
        .err()
        .expect("invalid storage started");
    assert!(!error.to_string().contains("sentinel-password"));
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}
