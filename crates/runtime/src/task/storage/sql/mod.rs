use super::{
    Inspection, StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease, TaskSnapshot,
    TaskStore, TaskStoreError,
};
use crate::task::{TaskId, TaskStatus};
use kxed_core::audit::ActorIdKind;
use sea_orm::sea_query::{Alias, Cond, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend, QueryResult, Statement,
};
use std::sync::Arc;
use std::time::Duration;

mod acquire;
mod admission;
mod audit;
mod batch;
mod census;
mod checkpoint;
mod claim;
mod condition;
mod connection;
mod control;
mod cron;
mod dead;
mod driver;
mod followers;
mod foreign;
mod gate;
mod graph;
mod group;
mod lease;
mod locality;
mod outbox;
mod pending;
mod record;
mod schema;
mod settlement;
mod tables;
mod task_store;
mod transaction;
mod upkeep;
mod write;

pub use connection::SqlTaskStoreConfig;
pub(super) use driver::read_only::observe as observe_read_only;
pub use outbox::within_one_transaction;
pub use tables::TaskTables;
pub use write::BeginWrite;

const FORMAT: i64 = 1;

/// 基于 SQLite、PostgreSQL、MySQL 或 TiDB 的持久化任务存储后端。
#[derive(Clone)]
pub struct SqlTaskStore {
    database: DatabaseConnection,
    namespace: String,
    tables: Arc<TaskTables>,
    driver: Arc<dyn driver::Driver>,
    audit: audit::Audit,
    settled_prefixes: graph::frontier::SettledPrefixes,
    quarantine: claim::Quarantine,
    exclusive: control::exclusive::Held,
    unique_cursor: control::unique::PruneCursor,
    /// 连接池由 `connect` 创建并在建立连接时设置了会话上限；应用传入的连接池仍逐事务设置。
    sessions_limited: bool,
    /// 只有 `connect` 自建的网络连接池在回池时关闭超时或带着事务的连接，BEGIN 才能设期限。
    begin_limit: Option<Duration>,
    /// 控制面读取、后台读与取消的并发上限，使续租、领取与结算总有连接可用；应用传入的连接池容量未知，不设闸门。
    control_gate: Option<gate::ControlGate>,
    /// 单连接池无法拆分预留连接时跳过后台读闸门，避免高频进度轮询排队超出控制超时。
    gate_background: bool,
    /// 带期限的接纳同时至多占 `max_connections - 1` 条连接，接纳洪峰下续租、领取与结算仍有连接。
    admission_gate: Option<Arc<tokio::sync::Semaphore>>,
    keepalive: Option<Arc<std::sync::Mutex<Option<driver::sqlite::Keepalive>>>>,
    /// 本 store 的 Task 表所在的库，健康检查或首次 `admit_within` 时取一次；`new` 可能早于建表，不在那里取。
    identity: Arc<tokio::sync::OnceCell<Option<Arc<str>>>>,
    /// `TestClock` 前移后只搬移 `due_unix_ms` 的判定；生产恒为 0，克隆出的实例共用。
    due_skew_ms: Arc<std::sync::atomic::AtomicI64>,
}

impl SqlTaskStore {
    /// `actor_id` 必须与建表时的类型一致，审计列按它编码写入与读回。MySQL 协议连接会查询一次服务器版本以区分 TiDB。
    pub async fn new(
        database: DatabaseConnection,
        namespace: impl Into<String>,
        actor_id: ActorIdKind,
    ) -> Result<Self, TaskStoreError> {
        let namespace = namespace.into();
        if !super::connection_rules::valid_namespace(&namespace) {
            return Err(TaskStoreError::InvalidConfig(
                super::connection_rules::NAMESPACE_RULE,
            ));
        }
        let driver = driver::detect(&database, driver::pool_size(&database)).await?;
        let audit = audit::Audit {
            dialect: driver.dialect().audit,
            kind: actor_id,
        };
        Ok(Self {
            identity: Default::default(),
            due_skew_ms: Default::default(),
            database,
            namespace,
            tables: Arc::new(TaskTables::default()),
            driver,
            audit,
            settled_prefixes: Default::default(),
            quarantine: Default::default(),
            exclusive: Default::default(),
            unique_cursor: Default::default(),
            sessions_limited: false,
            begin_limit: None,
            control_gate: None,
            gate_background: false,
            admission_gate: None,
            keepalive: None,
        })
    }

    /// 返回当前存储使用的 6 张 SQL 表名配置。
    pub fn tables(&self) -> &TaskTables {
        &self.tables
    }

    /// 逐表覆写 SQL 任务存储使用的 6 张表名。
    pub fn with_tables(mut self, tables: TaskTables) -> Result<Self, TaskStoreError> {
        tables.validate()?;
        self.tables = Arc::new(tables);
        self.identity = Default::default();
        Ok(self)
    }

    /// 按前缀派生 SQL 任务存储使用的 6 张表名。
    pub fn with_table_prefix(self, prefix: impl AsRef<str>) -> Result<Self, TaskStoreError> {
        self.with_tables(TaskTables::with_prefix(prefix)?)
    }

    /// 已有表的审计列类型与 `actor_id` 不符时返回 `SchemaMismatch`，不执行任何 DDL。
    pub async fn migrate(
        database: &DatabaseConnection,
        actor_id: ActorIdKind,
    ) -> Result<(), TaskStoreError> {
        Self::migrate_with_tables(database, actor_id, &TaskTables::default()).await
    }

    /// 使用自定义表名初始化或校验任务表与控制表；已有表的审计列类型与 `actor_id` 不符时返回 `SchemaMismatch`，不执行任何 DDL。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        actor_id: ActorIdKind,
        tables: &TaskTables,
    ) -> Result<(), TaskStoreError> {
        tables.validate()?;
        let driver = driver::detect(database, driver::pool_size(database)).await?;
        schema::initialize(database, driver.as_ref(), actor_id, tables).await?;
        control::schema::ensure(database, driver.as_ref(), tables).await
    }

    pub(super) fn records_table(&self) -> Alias {
        Alias::new(&self.tables.records)
    }

    pub(super) fn cron_schedules_table(&self) -> Alias {
        Alias::new(&self.tables.cron_schedules)
    }

    pub(super) fn cron_occurrences_table(&self) -> Alias {
        Alias::new(&self.tables.cron_occurrences)
    }

    pub(super) fn graphs_table(&self) -> Alias {
        Alias::new(&self.tables.graphs)
    }

    pub(super) fn graph_children_table(&self) -> Alias {
        Alias::new(&self.tables.graph_children)
    }

    pub(super) fn control_table(&self) -> Alias {
        Alias::new(&self.tables.control)
    }

    fn scope(&self) -> Cond {
        Cond::all().add(Expr::col("namespace").eq(self.namespace.clone()))
    }

    fn by_id(&self, id: TaskId) -> Cond {
        self.scope().add(Expr::col("id").eq(id.to_string()))
    }

    fn now(&self) -> Expr {
        Expr::cust(self.driver.dialect().clock)
    }

    /// 判定 `due_unix_ms` 是否到期的基准：存储时钟加测试偏移；租约、窗口与保留期不用它。
    fn due_horizon(&self) -> Expr {
        let skew = self.due_skew_ms.load(std::sync::atomic::Ordering::Relaxed);
        if skew == 0 {
            return self.now();
        }
        self.now().add(skew)
    }

    fn select(&self) -> SelectStatement {
        let table = self.records_table();
        Query::select()
            .from(table.clone())
            .columns(record::COLUMNS.map(|column| (table.clone(), column)))
            .columns(audit::CREATOR.map(|column| (table.clone(), column)))
            .and_where(Expr::col((table, "namespace")).eq(self.namespace.clone()))
            .to_owned()
    }

    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        self.driver.limited(query, limit)
    }

    async fn read(&self, id: TaskId) -> Result<Option<StoredTask>, TaskStoreError> {
        let query = self
            .select()
            .expr_as(self.now(), "clock")
            .and_where(Expr::col("id").eq(id.to_string()))
            .to_owned();
        let Some(row) = self
            .database
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        else {
            return Ok(None);
        };
        if self.expired_at(&row, id).await?.is_some() {
            return Ok(None);
        }
        record::decode(row, self.audit).map(Some)
    }

    /// 判断行是否处于终态、已过 `expires` 且未被保留的图 root 引用；单条语句同时读取记录与存储时钟并在应用侧判定，避免在读语句中引入关联子查询。
    async fn expired_at(
        &self,
        row: &QueryResult,
        id: TaskId,
    ) -> Result<Option<i64>, TaskStoreError> {
        let column = |name| row.try_get::<i64>("", name);
        let parsed = (
            column("format_version"),
            column("state"),
            column("expires"),
            column("clock"),
            row.try_get::<String>("", "incarnation"),
        );
        let (Ok(FORMAT), Ok(state), Ok(expires), Ok(clock), Ok(incarnation)) = parsed else {
            record::corrupt_row(row);
            return Err(TaskStoreError::CorruptRecord);
        };
        if state < 6 || expires > clock || self.retained_child(id, &incarnation).await? {
            return Ok(None);
        }
        Ok(Some(expires))
    }

    async fn check_health(&self) -> Result<(), TaskStoreError> {
        let clock = Query::select().expr_as(self.now(), "clock").to_owned();
        let current = self
            .database
            .query_one(&clock)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .ok_or(TaskStoreError::Unavailable)?;
        if current
            .try_get::<i64>("", "clock")
            .map_err(|_| TaskStoreError::UnsupportedBackend)?
            <= 0
        {
            return Err(TaskStoreError::UnsupportedBackend);
        }
        let query = self
            .select()
            .and_where(Expr::cust(schema::OTHER_FORMAT))
            .to_owned();
        if let Some(row) = self
            .database
            .query_one_raw(self.limited(&query, 1))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        {
            record::corrupt_row(&row);
            return Err(TaskStoreError::CorruptRecord);
        }
        self.store_identity().await?;
        self.check_cron_health().await?;
        self.check_graph_health().await
    }

    /// 在单条查询中一并读取快照、过期时刻与存储时钟（避免跨连接查询将刚结束的记录误判为不存在），随后仅核对是否由图 root 保留。
    async fn inspection(&self, id: TaskId) -> Result<Inspection, TaskStoreError> {
        let query = Query::select()
            .columns(record::SNAPSHOT_COLUMNS)
            .column("expires")
            .expr_as(self.now(), "clock")
            .from(self.records_table())
            .cond_where(self.by_id(id))
            .to_owned();
        let Some(row) = self
            .database
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        else {
            return Ok(Inspection::Absent);
        };
        match self.expired_at(&row, id).await? {
            None => record::snapshot(&row).map(Inspection::Found),
            Some(expired_at_unix_ms) => Ok(Inspection::Expired { expired_at_unix_ms }),
        }
    }

    async fn retained_child(&self, id: TaskId, incarnation: &str) -> Result<bool, TaskStoreError> {
        let query = self.retained_graph_child_for(&id.to_string(), incarnation);
        let row = self
            .database
            .query_one_raw(self.limited(&query, 1))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        Ok(row.is_some())
    }

    /// 一条语句读出仍未结束的记录，其余 id 都交给等待者各自读取。
    async fn settled_records(&self, ids: Vec<TaskId>) -> Result<Vec<TaskId>, TaskStoreError> {
        if ids.is_empty() {
            return Ok(ids);
        }
        let query = Query::select()
            .column("id")
            .from(self.records_table())
            .cond_where(self.scope())
            .and_where(Expr::col("id").is_in(ids.iter().map(ToString::to_string)))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").lt(6_i64))
            .to_owned();
        let pending = self
            .database
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .into_iter()
            .map(|row| row.try_get::<String>("", "id"))
            .collect::<Result<std::collections::HashSet<_>, _>>()
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        Ok(ids
            .into_iter()
            .filter(|id| !pending.contains(&id.to_string()))
            .collect())
    }
}

fn backend(database: &DatabaseConnection) -> Result<DbBackend, TaskStoreError> {
    if matches!(database.inner, DatabaseConnectionType::Disconnected) {
        return Err(TaskStoreError::Unavailable);
    }
    Ok(database.get_database_backend())
}
