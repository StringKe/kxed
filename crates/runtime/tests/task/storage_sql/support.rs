use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_runtime::task::TaskId;
use kxed_runtime::task::storage::{SqlTaskStore, StoredTaskType, TaskAdmission, TaskClaim};
use sea_orm::sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend};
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

/// 同一服务器上的临时库或 PostgreSQL schema，用例中途 panic 也会删掉它；Drop 不能 await，所以另起线程与 runtime 执行 DROP。
pub struct TemporaryDatabase {
    pub name: String,
    pub url: String,
    admin: String,
    schema: bool,
}

impl TemporaryDatabase {
    /// 新建一个库，`url` 是把库名换成它的连接地址。
    pub async fn database(admin: &DatabaseConnection, admin_url: &str, prefix: &str) -> Self {
        Self::create(admin, admin_url, prefix, false).await
    }

    /// 新建一个 PostgreSQL schema，用 [`TemporaryDatabase::connect`] 连接，search_path 指向它。
    pub async fn schema(admin: &DatabaseConnection, admin_url: &str, prefix: &str) -> Self {
        Self::create(admin, admin_url, prefix, true).await
    }

    async fn create(
        admin: &DatabaseConnection,
        admin_url: &str,
        prefix: &str,
        schema: bool,
    ) -> Self {
        let name = format!("{prefix}_{}", uuid::Uuid::new_v4().simple());
        let kind = if schema { "SCHEMA" } else { "DATABASE" };
        admin
            .execute_unprepared(&format!("CREATE {kind} {name}"))
            .await
            .unwrap();
        Self {
            url: if schema {
                admin_url.to_owned()
            } else {
                database_url(admin_url, &name)
            },
            admin: admin_url.to_owned(),
            name,
            schema,
        }
    }

    pub async fn connect(&self) -> DatabaseConnection {
        if !self.schema {
            return connect(&self.url).await;
        }
        let mut options = ConnectOptions::new(self.url.clone());
        options
            .max_connections(4)
            .sqlx_logging(false)
            .set_schema_search_path(self.name.clone());
        Database::connect(options).await.unwrap()
    }
}

/// PostgreSQL 的后端进程在连接池关闭后才退出，先踢掉还连着的会话再删；`WITH (FORCE)` 要 13 起，12 不认。
fn drop_statements(name: &str, schema: bool, backend: DbBackend) -> Vec<String> {
    match (schema, backend) {
        (true, _) => vec![format!("DROP SCHEMA IF EXISTS {name} CASCADE")],
        (false, DbBackend::Postgres) => vec![
            format!(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{name}' AND pid <> pg_backend_pid()"
            ),
            format!("DROP DATABASE IF EXISTS {name}"),
        ],
        (false, _) => vec![format!("DROP DATABASE IF EXISTS {name}")],
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        let (admin, name, schema) = (self.admin.clone(), self.name.clone(), self.schema);
        let dropped = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let drop_database = async {
                let database = connect(&admin).await;
                let mut dropped = true;
                for statement in drop_statements(&name, schema, database.get_database_backend()) {
                    dropped &= database.execute_unprepared(&statement).await.is_ok();
                }
                database.close().await.is_ok() && dropped
            };
            let settle = kxed_core::testing::STORAGE_SETTLE;
            runtime.block_on(async {
                tokio::time::timeout(settle, drop_database)
                    .await
                    .unwrap_or(false)
            })
        })
        .join();
        let dropped = matches!(dropped, Ok(true));
        if std::thread::panicking() {
            if !dropped {
                eprintln!("could not drop the temporary database {}", self.name);
            }
        } else {
            assert!(dropped, "drop the temporary database {}", self.name);
        }
    }
}

/// 把 URL 的库名换成同一服务器上的另一个库，凭据、主机与查询参数不变。
fn database_url(url: &str, name: &str) -> String {
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, format!("?{query}")),
        None => (url, String::new()),
    };
    let authority = base.find("://").map_or(0, |index| index + 3);
    let path = base[authority..]
        .find('/')
        .map_or(base.len(), |index| authority + index);
    format!("{}/{name}{query}", &base[..path])
}

pub fn declaration() -> StoredTaskType {
    StoredTaskType {
        kind: 100,
        name: "storage_test".into(),
        version: 1,
    }
}

pub fn admission() -> TaskAdmission {
    TaskAdmission {
        id: TaskId::from_bytes(*uuid::Uuid::new_v4().as_bytes()),
        task_type: declaration(),
        input: Bytes::from_static(b"payload"),
        due_unix_ms: 0,
        scheduled: false,
        idempotency: None,
        fingerprint: *blake3::hash(b"payload").as_bytes(),
        actor: Actor::system(),
        priority: kxed_runtime::task::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    }
}

pub fn claim(owner: u8) -> TaskClaim {
    TaskClaim {
        owner: [owner; 16],
        declarations: vec![declaration()],
        limit: 64,
        lease_for: Duration::from_secs(5),
        limits: Vec::new(),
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
            if *plugin == std::any::type_name::<kxed_runtime::task::TaskPlugin>()
                && task == "scheduler-supervisor"
                && message == "Task scheduler stopped before plugin drain"),
        "unexpected shutdown errors: {errors:?}"
    );
}

/// 两次 attempt、idempotent 档：没有实现 `CallFailure` 的业务错误按结果未知处理，会重试一次。
pub fn retrying<'a, T: kxed_runtime::task::TaskSpec>(
    submit: kxed_runtime::task::Submit<'a, T>,
    key: &str,
    backoff: Duration,
) -> kxed_runtime::task::Submit<'a, T> {
    submit
        .max_result(128)
        .key(key)
        .retry(kxed_runtime::task::RetryPolicy::fixed(2, backoff).idempotent())
}

/// 业务载荷按 CBOR 编码，与 Task 接纳路径一致。
pub fn payload<T: serde::Serialize>(value: &T) -> bytes::Bytes {
    let mut bytes = Vec::new();
    ciborium::ser::into_writer(value, &mut bytes).expect("test payload encodes");
    bytes.into()
}

pub use kxed_core::testing::UNTESTED_DEADLINE;
/// idle poll 长于用例寿命时只有唤醒和短退避能推进；时限只防挂起，不用耗时预算区分唤醒与轮询。
pub const NO_IDLE_POLL: Duration = Duration::from_secs(1_200);

pub fn wake_driven(
    mut config: kxed_runtime::task::TaskSettings,
) -> kxed_runtime::task::TaskSettings {
    config.storage_lease_duration = NO_IDLE_POLL * 3;
    config.storage_poll_interval = Some(NO_IDLE_POLL);
    config
}

/// 提交期限同样约束接纳写入，慢库上合同内会出现 `CommitUnknown`；同一幂等键重提收敛到同一条记录。
pub async fn submit_idempotently<T: kxed_runtime::task::TaskSpec + Clone>(
    service: &kxed_runtime::task::TaskService,
    task: T,
    key: &str,
) -> kxed_runtime::task::TaskHandle<T> {
    use kxed_runtime::task::TaskSubmitError;
    use kxed_runtime::task::storage::TaskStoreError;
    let submit = async {
        loop {
            let submitted = service.submit(task.clone()).max_result(128).key(key);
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
pub async fn retry_checkpoint(store: &dyn kxed_runtime::task::storage::TaskStore, id: TaskId) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let record = store.get(id).await.unwrap().unwrap();
            if record.status == kxed_runtime::task::TaskStatus::Scheduled {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
