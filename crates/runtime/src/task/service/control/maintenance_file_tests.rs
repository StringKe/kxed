use crate::task::service::{Maintenance, MaintenanceError, MaintenanceSnapshot};
use crate::task::storage::TaskStoreError;
use crate::task::{TaskService, TaskSettings};
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

/// 一个是执行 `down` 的命令进程，一个是服务进程：两者没有打开 Task 存储，只共用工作目录。
#[tokio::test]
async fn processes_without_task_storage_share_maintenance_through_the_local_file() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("kxed-maintenance");
    let command = TaskService::new(TaskSettings::default()).unwrap();
    let serving = TaskService::new(TaskSettings::default()).unwrap();
    assert!(!command.maintenance_shared());
    command.attach_maintenance_file(file.clone());
    serving.attach_maintenance_file(file.clone());
    assert!(command.maintenance_shared());
    assert_eq!(serving.maintenance().await, Ok(None));

    let down = Maintenance::new()
        .with_retry_after(30)
        .with_message("back at 10:00")
        .with_bypass_secret("let-me-in-0123456789-0123456789-0")
        .unwrap();
    command.set_maintenance(Some(down.clone())).await.unwrap();
    assert!(file.is_file());
    assert_eq!(serving.maintenance().await, Ok(Some(down.clone())));
    let mut updates = serving.maintenance_updates();
    let followed =
        updates.wait_for(|snapshot| *snapshot == MaintenanceSnapshot::Loaded(Some(down.clone())));
    tokio::time::timeout(EVENT_LIMIT, followed)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        command
            .set_maintenance(Some(Maintenance::new().with_message("x".repeat(2048))))
            .await,
        Err(MaintenanceError::MessageTooLarge)
    );

    command.set_maintenance(None).await.unwrap();
    assert!(!file.exists());
    assert_eq!(serving.maintenance().await, Ok(None));
    let lifted = updates.wait_for(|snapshot| *snapshot == MaintenanceSnapshot::Loaded(None));
    tokio::time::timeout(EVENT_LIMIT, lifted)
        .await
        .unwrap()
        .unwrap();
    command.set_maintenance(None).await.unwrap();

    std::fs::write(&file, "not hex").unwrap();
    assert_eq!(
        serving.maintenance().await,
        Err(MaintenanceError::Storage(TaskStoreError::CorruptRecord))
    );
    command.shutdown().await.unwrap();
    serving.shutdown().await.unwrap();
}

/// 只存控制行的共享库优先于本地文件：命令进程写下的维护状态经库到达服务进程，工作目录里不出现文件。
#[cfg(feature = "task-sqlite")]
#[tokio::test]
async fn processes_without_task_storage_share_maintenance_through_a_control_only_database() {
    use super::rows::SHARED_CONTROL_REFRESH;
    use crate::task::storage::{SqlTaskStore, SqlTaskStoreConfig};
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("app.sqlite");
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", database.display()).into(),
        max_connections: 1,
        ..Default::default()
    };
    let file = directory.path().join("kxed-maintenance");
    let command = TaskService::new(TaskSettings::default()).unwrap();
    let serving = TaskService::new(TaskSettings::default()).unwrap();
    let poll_interval = TaskSettings::default().storage_poll_interval();
    assert_eq!(serving.control_refresh_interval(), poll_interval);
    for service in [&command, &serving] {
        service.attach_maintenance_file(file.clone());
        let store = SqlTaskStore::connect_control(&config).await.unwrap();
        service.attach_maintenance_store(std::sync::Arc::new(store));
    }
    assert_eq!(serving.control_refresh_interval(), SHARED_CONTROL_REFRESH);
    assert!(command.maintenance_shared());
    assert_eq!(command.local_maintenance_file(), None);
    let down = Maintenance::new().with_message("upgrading");
    let mut updates = serving.maintenance_updates();
    command.set_maintenance(Some(down.clone())).await.unwrap();
    assert!(!file.exists());
    assert_eq!(serving.maintenance().await, Ok(Some(down.clone())));
    let followed =
        updates.wait_for(|snapshot| *snapshot == MaintenanceSnapshot::Loaded(Some(down.clone())));
    tokio::time::timeout(EVENT_LIMIT, followed)
        .await
        .expect("the refresh loop of the serving process picks the state up from the database")
        .unwrap();
    command.set_maintenance(None).await.unwrap();
    assert_eq!(serving.maintenance().await, Ok(None));
    command.shutdown().await.unwrap();
    serving.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unwritable_maintenance_file_is_a_bounded_unavailable_error() {
    let directory = tempfile::tempdir().unwrap();
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.attach_maintenance_file(directory.path().join("missing").join("kxed-maintenance"));
    let error = service
        .set_maintenance(Some(Maintenance::new()))
        .await
        .unwrap_err();
    assert!(matches!(error, MaintenanceError::File { .. }), "{error:?}");
    assert_eq!(error.class(), FailureClass::NotExecuted);
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.code(), Some("maintenance_unavailable"));
    assert_eq!(response.class(), FailureClass::NotExecuted);
    service.shutdown().await.unwrap();
}

/// 维护来源必须在 `spawn_queue_control()` 第 1 轮读控制行之前挂载完成，刚 `down` 过的服务启动后第一次离开 `Unloaded` 即必须看到维护态。
#[cfg(feature = "task-sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn first_maintenance_snapshot_never_races_ahead_of_attached_control_store() {
    use crate::task::service::{HostConfig, MaintenanceSource};
    use crate::task::storage::{SqlTaskStore, SqlTaskStoreConfig};
    use crate::task::{InstalledTaskAdapter, LocalCronPlacement, LocalTaskControlAdapter};
    use std::sync::Arc;

    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("app.sqlite");
    let config = SqlTaskStoreConfig {
        url: format!("sqlite://{}?mode=rwc", database.display()).into(),
        max_connections: 1,
        ..Default::default()
    };
    let writer_store = SqlTaskStore::connect_control(&config).await.unwrap();
    let command = TaskService::from_host_config(HostConfig {
        settings: TaskSettings::default(),
        adapter: InstalledTaskAdapter::local().inner(),
        cron_placement: Arc::new(LocalCronPlacement),
        control: Arc::new(LocalTaskControlAdapter),
        state: Default::default(),
        store: None,
        activation: None,
        maintenance: MaintenanceSource {
            file: None,
            store: Some(Arc::new(writer_store)),
        },
    })
    .unwrap();
    let down = Maintenance::new().with_message("scheduled maintenance");
    command.set_maintenance(Some(down.clone())).await.unwrap();
    command.shutdown().await.unwrap();

    for _ in 0..8 {
        let reader_store = SqlTaskStore::connect_control(&config).await.unwrap();
        let serving = TaskService::from_host_config(HostConfig {
            settings: TaskSettings::default(),
            adapter: InstalledTaskAdapter::local().inner(),
            cron_placement: Arc::new(LocalCronPlacement),
            control: Arc::new(LocalTaskControlAdapter),
            state: Default::default(),
            store: None,
            activation: None,
            maintenance: MaintenanceSource {
                file: None,
                store: Some(Arc::new(reader_store)),
            },
        })
        .unwrap();
        let mut updates = serving.maintenance_updates();
        let first = tokio::time::timeout(
            EVENT_LIMIT,
            updates.wait_for(|snapshot| *snapshot != MaintenanceSnapshot::Unloaded),
        )
        .await
        .expect("maintenance snapshot loads within EVENT_LIMIT")
        .unwrap()
        .clone();
        assert_eq!(first, MaintenanceSnapshot::Loaded(Some(down.clone())));
        serving.shutdown().await.unwrap();
    }
}
