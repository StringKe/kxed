use super::{FacadeMap, FacadeReduce, FacadeTask};
use kxed::prelude::*;
use kxed::task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStore};
use kxed::task::{CronOccurrenceCursor, TaskService, TaskStatus};
use std::sync::Arc;
use std::time::Duration;

fn config(url: &str, execution: bool) -> ConfigLoader {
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
    loader
        .with_override("tasks.storage.url", url)
        .unwrap()
        .with_override("tasks.execution.enabled", execution)
        .unwrap()
        .with_override("tasks.scheduling.enabled", execution)
        .unwrap()
        .with_override("tasks.storage.poll_interval", "10ms")
        .unwrap()
}

#[tokio::test]
async fn facade_recovers_tasks_graphs_and_cron_after_restarting_the_same_application() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    );
    let first = App::new()
        .config(config(&url, false))
        .start()
        .await
        .unwrap();
    let ctx = first.app().clone();
    let normal = ctx.submit(FacadeTask(41)).await.unwrap().id();
    let delayed = ctx
        .submit(FacadeTask(42))
        .after(Duration::from_millis(100))
        .await
        .unwrap()
        .id();
    let graph = ctx.submit(FacadeReduce(9)).await.unwrap().id();
    let schedule = ctx
        .schedule_cron("* * * * * * *", FacadeMap(7))
        .await
        .unwrap()
        .id();
    first.shutdown().await.unwrap();
    // 关闭执行的进程已经整个退出，Task 仍未被领取。
    let store = SqlTaskStore::connect(&SqlTaskStoreConfig {
        url: url.clone().into(),
        ..Default::default()
    })
    .await
    .unwrap();
    let queued = store.inspect(normal).await.unwrap().found().unwrap();
    assert_eq!(queued.status, TaskStatus::Queued);
    store.close().await.unwrap();

    let second = App::new().config(config(&url, true)).start().await.unwrap();
    let service = second.state::<TaskService>().unwrap();
    for (id, expected) in [(normal, 42), (delayed, 43)] {
        let handle = service.lookup_task::<FacadeTask>(id).await.unwrap();
        assert_eq!(
            tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, handle.output())
                .await
                .unwrap()
                .unwrap(),
            expected
        );
    }
    let graph = service.lookup_task::<FacadeReduce>(graph).await.unwrap();
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, graph.output())
            .await
            .unwrap()
            .unwrap(),
        9
    );
    let schedule = service.lookup_cron::<FacadeMap>(schedule).await.unwrap();
    let occurrence = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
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
    let report = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        occurrence.handle().output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(report.accepted == 1 && report.succeeded == 1, "{report:?}");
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
        .config(crate::ephemeral::config())
        .task_store(Arc::new(store.clone()))
        .start()
        .await
        .unwrap();
    let task = running.submit(FacadeTask(8)).await.unwrap();
    assert_eq!(task.output().await.unwrap(), 9);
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
        .config(config(&url, true))
        .start()
        .await
        .err()
        .expect("invalid storage started");
    assert!(!error.to_string().contains("sentinel-password"));
    let running = App::new()
        .config(crate::ephemeral::config())
        .start()
        .await
        .unwrap();
    running.shutdown().await.unwrap();
}
