use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_task::storage::{SqlTaskStore, StoredTaskType, TaskAdmission, TaskClaim};
use kxed_task::TaskId;
use sea_orm::sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};
use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use std::time::Duration;

static MIGRATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
// 每个用例会创建多个连接池与进程，限制用例间竞争以保留故障注入的时间预算。
// 只约束同一进程内的 `cargo test`；nextest 每个用例一个进程，连真实服务器时由 `.config/nextest.toml` 的 `sql` profile 限制并发。
pub static DATABASE_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

pub struct DatabaseFixture {
    pub database: DatabaseConnection,
    pub store: SqlTaskStore,
    pub namespace: String,
    pub url: String,
    _directory: tempfile::TempDir,
    _database_slot: tokio::sync::SemaphorePermit<'static>,
}

impl DatabaseFixture {
    pub async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let url = std::env::var("KXED_TEST_TASK_DATABASE_URL").unwrap_or_else(|_| {
            format!(
                "sqlite://{}?mode=rwc",
                directory.path().join("tasks.sqlite").display()
            )
        });
        Self::at(url, directory).await
    }

    /// 连到用例自己起的数据库，例如服务器时钟用例的专用容器。
    pub async fn at(url: String, directory: tempfile::TempDir) -> Self {
        let database_slot = DATABASE_SLOTS.acquire().await.unwrap();
        let database = connect(&url).await;
        {
            let _migration = MIGRATION.lock().await;
            SqlTaskStore::migrate(&database, ActorIdKind::BigInt)
                .await
                .unwrap();
        }
        let namespace = uuid::Uuid::new_v4().to_string();
        let store = SqlTaskStore::new(database.clone(), &namespace, ActorIdKind::BigInt)
            .await
            .unwrap();
        Self {
            database,
            store,
            namespace,
            url,
            _directory: directory,
            _database_slot: database_slot,
        }
    }

    pub async fn reconnect(&self) -> SqlTaskStore {
        SqlTaskStore::new(
            connect(&self.url).await,
            &self.namespace,
            ActorIdKind::BigInt,
        )
        .await
        .unwrap()
    }
}

/// 行锁用例标了 `#[ignore]`，只在 PostgreSQL 与 MySQL 轮次运行；落到 SQLite 说明轮次漏设变量，直接失败。
pub async fn row_lock_fixture() -> DatabaseFixture {
    let fixture = DatabaseFixture::new().await;
    assert_ne!(
        fixture.database.get_database_backend(),
        sea_orm::DbBackend::Sqlite,
        "row-lock cases require KXED_TEST_TASK_DATABASE_URL for PostgreSQL or MySQL"
    );
    fixture
}

/// 注入的连接由调用方配置 SQLite 日志模式；与 `SqlTaskStore::connect` 一致使用 WAL。
/// rollback journal 下停在读取中的进程持有 SHARED 锁，其他进程的提交与新读取会一直 busy。
pub async fn connect(url: &str) -> DatabaseConnection {
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(4)
        .sqlx_logging(false)
        .map_sqlx_sqlite_opts(|options| {
            options
                .journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Full)
        });
    Database::connect(options).await.unwrap()
}

pub fn declaration() -> StoredTaskType {
    StoredTaskType {
        kind: 100,
        identity: "storage_test".into(),
        version: 1,
    }
}

pub fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: declaration(),
        input: Bytes::from_static(b"payload"),
        due_unix_millis: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"payload").as_bytes(),
        actor: Actor::system(),
        priority: kxed_task::TaskPriority::Normal,
        trace: None,
    }
}

pub fn claim(owner: u8) -> TaskClaim {
    TaskClaim {
        owner: [owner; 16],
        declarations: vec![declaration()],
        limit: 64,
        lease_for: Duration::from_secs(5),
    }
}

pub fn assert_stopped_service_reported(result: kxed_core::plugin::PluginResult) {
    use kxed_core::plugin::PluginError;
    let error = result.expect_err("stopping Task outside plugin drain must fail lifecycle health");
    let PluginError::Shutdown { errors } = error else {
        panic!("unexpected lifecycle error: {error:?}");
    };
    assert!(
        matches!(errors.as_slice(), [PluginError::TaskFailed { plugin, task, message }]
            if *plugin == std::any::type_name::<kxed_task::TaskPlugin>()
                && task == "scheduler-supervisor"
                && message == "Task scheduler stopped before plugin drain"),
        "unexpected shutdown errors: {errors:?}"
    );
}

pub fn retrying(key: &str, backoff: Duration) -> kxed_task::TaskOptions {
    super::service_support::options()
        .with_idempotency_key(kxed_task::IdempotencyKey::new(key).unwrap())
        .with_retry(
            kxed_task::RetryPolicy::fixed(2, backoff)
                .unwrap()
                .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
                .unwrap(),
        )
}

/// 被测范围之外的期限取大常量，慢库上的提交延迟不会触发它。
pub const UNTESTED_DEADLINE: Duration = Duration::from_secs(30);
/// idle poll 长于用例寿命时只有唤醒和短退避能推进；时限只防挂起，不用耗时预算区分唤醒与轮询。
pub const NO_IDLE_POLL: Duration = Duration::from_secs(1_200);

pub fn wake_driven(mut config: kxed_task::TaskSettings) -> kxed_task::TaskSettings {
    config.storage_lease_duration = NO_IDLE_POLL * 3;
    config.storage_poll_interval = Some(NO_IDLE_POLL);
    config
}

/// 提交期限同样约束接纳写入，慢库上合同内会出现 `CommitUnknown`；同一幂等键重提收敛到同一条记录。
pub async fn submit_idempotently<T: kxed_task::TaskSpec + Clone>(
    service: &kxed_task::TaskService,
    task: T,
    options: kxed_task::TaskOptions,
) -> kxed_task::TaskHandle<T> {
    use kxed_task::storage::TaskStoreError;
    use kxed_task::{InstanceTrigger, TaskSubmitError};
    assert!(
        options.idempotency_key().is_some(),
        "resubmission needs an idempotency key"
    );
    let submit = async {
        loop {
            let submitted = service.submit(task.clone(), InstanceTrigger::Now, options.clone());
            match submitted.await {
                Ok(handle) => return handle,
                Err(TaskSubmitError::Storage(TaskStoreError::CommitUnknown(_))) => {}
                Err(error) => panic!("{error:?}"),
            }
        }
    };
    let settle = super::service_support::STORAGE_SETTLE;
    tokio::time::timeout(settle, submit).await.unwrap()
}

/// 首轮失败后 retry checkpoint 已落库：记录回到 Scheduled。退避长于存储重试间隔时租约随即交还。
pub async fn retry_checkpoint(store: &dyn kxed_task::storage::TaskStore, id: TaskId) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let record = store.get(id).await.unwrap().unwrap();
            if record.status == kxed_task::TaskStatus::Scheduled {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
