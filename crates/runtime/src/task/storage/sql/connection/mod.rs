use super::super::connection_rules;
use super::{SqlTaskStore, TaskStoreError, TaskTables};
use kxed_core::audit::ActorIdKind;
use kxed_core::{ExposeSecret, SecretString};
use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tokio::time::Instant;

#[cfg(all(test, feature = "task-sqlite"))]
mod tests;

const DEFAULT_FILE: &str = "kxed-tasks.sqlite";

/// SQLite、PostgreSQL、MySQL 与 TiDB 持久化任务存储连接配置。
#[derive(Clone, serde::Deserialize)]
#[non_exhaustive]
pub struct SqlTaskStoreConfig {
    pub url: SecretString,
    pub namespace: String,
    pub max_connections: u32,
    #[serde(with = "kxed_duration")]
    pub startup_timeout: Duration,
    #[serde(with = "kxed_duration")]
    pub connect_timeout: Duration,
    /// 来自全应用的 `[audit]` 配置，不属于 `tasks.storage`；TaskPlugin 在连接前覆盖。
    #[serde(skip, default = "bigint")]
    pub actor_id: ActorIdKind,
    /// 标记业务写者与 Task 共享同一 SQLite 文件，使持续负载下的批次写入按时间片主动让出单写锁。
    #[serde(skip)]
    pub shared_file: bool,
    /// SQL 任务存储使用的 6 张表名配置；默认沿用 `kxed_*`。
    #[serde(default)]
    pub tables: TaskTables,
}

impl Default for SqlTaskStoreConfig {
    fn default() -> Self {
        Self {
            url: format!("sqlite://{DEFAULT_FILE}?mode=rwc").into(),
            namespace: "kxed".to_owned(),
            max_connections: 4,
            startup_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(5),
            actor_id: bigint(),
            shared_file: false,
            tables: TaskTables::default(),
        }
    }
}

fn bigint() -> ActorIdKind {
    ActorIdKind::BigInt
}

fn is_default_file(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("sqlite:") else {
        return false;
    };
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let file = Path::new(rest.split('?').next().unwrap_or(rest));
    let relative: PathBuf = file
        .components()
        .filter(|part| !matches!(part, Component::CurDir))
        .collect();
    relative == Path::new(DEFAULT_FILE)
        || (file.is_absolute()
            && std::env::current_dir().is_ok_and(|directory| directory.join(DEFAULT_FILE) == file))
}

/// 控制面最多占连接池的一半（至少 1 条，池大于 1 时始终留出至少 1 条给续租、领取与结算）。
pub(super) fn control_reads(max_connections: u32) -> usize {
    let reserved = (max_connections / 2).max(1);
    max_connections.saturating_sub(reserved).max(1) as usize
}

impl SqlTaskStoreConfig {
    pub fn with_url(mut self, url: impl Into<SecretString>) -> Self {
        self.url = url.into();
        self
    }

    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = namespace.into();
        self
    }

    pub fn with_max_connections(mut self, max_connections: u32) -> Self {
        self.max_connections = max_connections;
        self
    }

    pub fn with_startup_timeout(mut self, startup_timeout: Duration) -> Self {
        self.startup_timeout = startup_timeout;
        self
    }

    pub fn with_connect_timeout(mut self, connect_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self
    }

    pub fn with_actor_id(mut self, actor_id: ActorIdKind) -> Self {
        self.actor_id = actor_id;
        self
    }

    /// 声明业务写者与 Task 共用同一 SQLite 文件：持续写入时每隔一个时间片让出写锁并限制单批持锁时长（行锁数据库不受影响）。
    pub fn with_shared_file(mut self) -> Self {
        self.shared_file = true;
        self
    }

    /// 逐表覆写 SQL 任务存储使用的 6 张表名。
    pub fn with_tables(mut self, tables: TaskTables) -> Self {
        self.tables = tables;
        self
    }

    /// 按前缀派生 SQL 任务存储使用的 6 张表名。
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Result<Self, TaskStoreError> {
        self.tables = TaskTables::with_prefix(prefix)?;
        Ok(self)
    }

    /// 两个连接串是同一个 SQLite 文件（查询参数不同也算）：显式写了与业务库相同的 `tasks.storage.url` 时，业务写者与 Task 共用写锁。
    pub fn is_same_sqlite_file(&self, other: &str) -> bool {
        let file = |url: &str| {
            let rest = url.strip_prefix("sqlite:")?;
            let rest = rest.strip_prefix("//").unwrap_or(rest);
            let path = rest.split('?').next().unwrap_or(rest);
            (!super::driver::sqlite::is_memory(url)).then(|| PathBuf::from(path))
        };
        matches!((file(self.url.expose_secret()), file(other)), (Some(a), Some(b)) if a == b)
    }

    /// 判断连接串是否指向默认存储文件（含 `./kxed-tasks.sqlite` 或同路径绝对地址）或进程内存库。
    pub fn is_default_or_memory(&self) -> bool {
        let url = self.url.expose_secret();
        super::driver::sqlite::is_memory(url) || is_default_file(url)
    }

    /// 连接串是进程内存 SQLite：显式选择了只在本进程生效的状态。
    pub fn is_memory(&self) -> bool {
        super::driver::sqlite::is_memory(self.url.expose_secret())
    }

    pub fn validate(&self) -> Result<(), TaskStoreError> {
        let url = self.url.expose_secret();
        connection_rules::validate(
            url,
            &self.namespace,
            self.max_connections,
            self.startup_timeout,
            self.connect_timeout,
        )?;
        self.tables.validate()?;
        super::locality::check_scheme(url)?;
        // 驱动在连接时做同样的解析，失败的错误文本带整条连接串（含密码），必须在这里先拒绝。
        url::Url::parse(url)
            .map(drop)
            .map_err(|_| TaskStoreError::InvalidConfig(connection_rules::URL_SYNTAX_RULE))
    }

    /// 自建连接池的选项：会话上限、回池探测与取出前探活都在这里按数据库设置。
    fn pool_options(&self, tune: impl FnOnce(&mut ConnectOptions)) -> ConnectOptions {
        let url = self.url.expose_secret();
        let mut options = ConnectOptions::new(super::driver::sqlite::pool_url(url));
        options
            .max_connections(self.max_connections)
            .min_connections(1)
            .connect_timeout(self.connect_timeout)
            .acquire_timeout(self.connect_timeout)
            .sqlx_logging(false);
        if url.starts_with("sqlite:") {
            super::driver::sqlite::connect_options(&mut options, self.connect_timeout);
        } else if url.starts_with("mysql:") {
            super::driver::mysql::connect_options(&mut options, self.connect_timeout);
        } else {
            super::driver::pgsql::connect_options(&mut options, self.connect_timeout);
        }
        tune(&mut options);
        options
    }

    async fn open_pool(
        &self,
        options: ConnectOptions,
        deadline: Instant,
    ) -> Result<DatabaseConnection, TaskStoreError> {
        let sqlite = self.url.expose_secret().starts_with("sqlite:");
        tokio::time::timeout_at(deadline, async {
            loop {
                match Database::connect(options.clone()).await {
                    Ok(database) => return Ok(database),
                    Err(error) if sqlite && super::driver::sqlite::busy(&error) => {
                        // 首次切换 WAL 的锁升级可能直接返回 BUSY，不经过 SQLite busy handler。
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(error) => return Err(crate::task::storage::backend::unavailable(error)),
                }
            }
        })
        .await
        .map_err(crate::task::storage::backend::unavailable)?
    }
}

impl SqlTaskStore {
    pub async fn connect(config: &SqlTaskStoreConfig) -> Result<Self, TaskStoreError> {
        Self::connect_tuned(config, |_| {}).await
    }

    /// 仅初始化共享控制表 `kxed_task_control` 而不创建任务表，供未注册任务声明的应用读写维护状态（不可作为 `TaskService` 存储使用）。
    pub async fn connect_control(config: &SqlTaskStoreConfig) -> Result<Self, TaskStoreError> {
        Self::open(config, |_| {}, false).await
    }

    /// 按 `connect` 自建池的选项打开连接池，不建表、不建 store；回池清理的回归用例用它直接驱动池连接。
    #[doc(hidden)]
    pub async fn __connect_pool(
        config: &SqlTaskStoreConfig,
        tune: impl FnOnce(&mut ConnectOptions),
    ) -> Result<DatabaseConnection, TaskStoreError> {
        config.validate()?;
        let deadline = Instant::now() + config.startup_timeout;
        config.open_pool(config.pool_options(tune), deadline).await
    }

    async fn connect_tuned(
        config: &SqlTaskStoreConfig,
        tune: impl FnOnce(&mut ConnectOptions),
    ) -> Result<Self, TaskStoreError> {
        Self::open(config, tune, true).await
    }

    async fn open(
        config: &SqlTaskStoreConfig,
        tune: impl FnOnce(&mut ConnectOptions),
        tasks: bool,
    ) -> Result<Self, TaskStoreError> {
        Box::pin(Self::open_inner(config, tune, tasks)).await
    }

    async fn open_inner(
        config: &SqlTaskStoreConfig,
        tune: impl FnOnce(&mut ConnectOptions),
        tasks: bool,
    ) -> Result<Self, TaskStoreError> {
        config.validate()?;
        let deadline = Instant::now() + config.startup_timeout;
        let database = config
            .open_pool(config.pool_options(tune), deadline)
            .await?;
        let sqlite = config.url.expose_secret().starts_with("sqlite:");
        let mut store = tokio::time::timeout_at(
            deadline,
            Self::new(database, &config.namespace, config.actor_id),
        )
        .await
        .map_err(crate::task::storage::backend::unavailable)??
        .with_tables(config.tables.clone())?;
        store.sessions_limited = !sqlite;
        store.begin_limit = (!sqlite).then_some(config.connect_timeout);
        store.control_gate = Some(super::gate::ControlGate::new(control_reads(
            config.max_connections,
        )));
        store.gate_background = config.max_connections > 1;
        if config.shared_file
            && let Some(group) = store.driver.group()
        {
            group.share_file();
        }
        store.admission_gate = (config.max_connections > 1).then(|| {
            std::sync::Arc::new(tokio::sync::Semaphore::new(
                config.max_connections as usize - 1,
            ))
        });
        if config.locality() == crate::task::storage::TaskStoreLocality::SqliteInMemory {
            store.ephemeral = true;
        }
        let initialized = tokio::time::timeout_at(deadline, async {
            if super::driver::sqlite::is_memory(config.url.expose_secret()) {
                let keepalive = super::driver::sqlite::hold(&store.database).await?;
                store.keepalive = Some(std::sync::Arc::new(std::sync::Mutex::new(Some(keepalive))));
            }
            if !tasks {
                return super::control::schema::ensure(
                    &store.database,
                    store.driver.as_ref(),
                    &store.table_state.tables,
                )
                .await;
            }
            Self::migrate_with_tables(&store.database, config.actor_id, &store.table_state.tables)
                .await?;
            store.check_health().await
        })
        .await
        .unwrap_or_else(|elapsed| Err(crate::task::storage::backend::unavailable(elapsed)));
        if let Err(error) = initialized {
            tokio::time::timeout(config.connect_timeout, store.close())
                .await
                .map_err(crate::task::storage::backend::unavailable)??;
            return Err(error);
        }
        Ok(store)
    }

    pub async fn close(&self) -> Result<(), TaskStoreError> {
        if let Some(keepalive) = &self.keepalive {
            keepalive
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
        }
        self.database
            .close_by_ref()
            .await
            .map_err(crate::task::storage::backend::unavailable)
    }
}
