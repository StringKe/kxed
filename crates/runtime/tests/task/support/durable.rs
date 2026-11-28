use super::actor::{ActorTree, MapScope, WhoRuns};
use kxed_runtime::task::storage::{SqlTaskStore, SqlTaskStoreConfig, TaskStoreError};
use kxed_runtime::task::{
    ResultReadError, TaskHandle, TaskResult, TaskService, TaskSettings, TaskSpec,
};
use sea_orm::sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};
use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use std::sync::Arc;
use std::time::Duration;

pub struct Durable {
    pub service: TaskService,
    pub store: SqlTaskStore,
    /// 审计列不在任何读取 API 中，只能用独立连接直接查表。
    pub database: DatabaseConnection,
    pub namespace: String,
    _directory: tempfile::TempDir,
}

pub fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.storage_lease_duration = Duration::from_millis(1_500);
    settings.storage_poll_interval = Some(Duration::from_millis(20));
    settings.control_timeout = Some(Duration::from_millis(400));
    settings
}

pub fn sqlite_url(directory: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("tasks.sqlite").display()
    )
}

/// 与 `storage_sql` 用同一组环境变量：未设置时使用临时 SQLite 文件，命名空间隔离每个用例。
pub async fn durable() -> Durable {
    let directory = tempfile::tempdir().unwrap();
    let url =
        std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap_or_else(|_| sqlite_url(&directory));
    let namespace = uuid::Uuid::new_v4().to_string();
    let store = SqlTaskStore::connect(
        &SqlTaskStoreConfig::default()
            .with_url(url.clone())
            .with_namespace(namespace.clone()),
    )
    .await
    .unwrap();
    let service =
        TaskService::with_storage(settings(), Default::default(), Arc::new(store.clone()))
            .await
            .unwrap();
    service.register_normal::<WhoRuns>().unwrap();
    service.register_map::<MapScope>().unwrap();
    service.register_map_reduce::<ActorTree>().unwrap();
    Durable {
        service,
        store,
        database: connect(&url).await,
        namespace,
        _directory: directory,
    }
}

/// 与 `SqlTaskStore::connect` 一致使用 WAL，读连接不阻塞被测的写入。
pub async fn connect(url: &str) -> DatabaseConnection {
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(1)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(|options| {
            options
                .journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Full)
        });
    Database::connect(options).await.unwrap()
}

pub async fn settled<T: TaskSpec>(handle: &TaskHandle<T>) -> TaskResult<T> {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            match handle.outcome().await {
                Err(ResultReadError::Storage(
                    TaskStoreError::Unavailable | TaskStoreError::Overloaded,
                )) => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                result => return result,
            }
        }
    })
    .await
    .unwrap()
}
