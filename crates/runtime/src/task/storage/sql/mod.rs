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
#[cfg(all(test, feature = "task-sqlite"))]
mod admission_tests;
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
mod inspect;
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
    table_state: Arc<TableState>,
    configured_tables: Option<Arc<TaskTables>>,
    driver: Arc<dyn driver::Driver>,
    audit: audit::Audit,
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
    ephemeral: bool,
}

#[derive(Default)]
struct TableState {
    tables: TaskTables,
    settled_prefixes: graph::frontier::SettledPrefixes,
    quarantine: claim::Quarantine,
    exclusive: control::exclusive::Held,
    unique_cursor: control::unique::PruneCursor,
    /// 本 store 的 Task 表所在的库，健康检查或首次 `admit_within` 时取一次；`new` 可能早于建表，不在那里取。
    identity: tokio::sync::OnceCell<Option<Arc<str>>>,
    /// `TestClock` 前移后只搬移 `due_unix_ms` 的判定；生产恒为 0，克隆出的实例共用。
    due_skew_ms: std::sync::atomic::AtomicI64,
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
        let ephemeral = detect_sqlite_in_memory(&database).await;
        let audit = audit::Audit {
            dialect: driver.dialect().audit,
            kind: actor_id,
        };
        Ok(Self {
            database,
            namespace,
            table_state: Default::default(),
            configured_tables: None,
            driver,
            audit,
            sessions_limited: false,
            begin_limit: None,
            control_gate: None,
            gate_background: false,
            admission_gate: None,
            keepalive: None,
            ephemeral,
        })
    }

    /// 返回 6 张表的原始配置。PostgreSQL 按未加引号的建表语句将实际表名折为小写。
    pub fn tables(&self) -> &TaskTables {
        self.configured_tables
            .as_deref()
            .unwrap_or(&self.table_state.tables)
    }

    /// 逐表覆写 SQL 任务存储使用的 6 张表名。
    pub fn with_tables(mut self, tables: TaskTables) -> Result<Self, TaskStoreError> {
        tables.validate()?;
        let folded = tables.folded_names(self.database.get_database_backend());
        let (names, configured) = match folded {
            Some(names) => (names, Some(Arc::new(tables))),
            None => (tables, None),
        };
        if self.table_state.tables != names {
            self.table_state = Arc::new(TableState {
                tables: names,
                due_skew_ms: self
                    .table_state
                    .due_skew_ms
                    .load(std::sync::atomic::Ordering::Relaxed)
                    .into(),
                ..Default::default()
            });
        }
        self.configured_tables = configured;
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
        let folded = tables.folded_names(database.get_database_backend());
        let tables = folded.as_ref().unwrap_or(tables);
        schema::initialize(database, driver.as_ref(), actor_id, tables).await?;
        control::schema::ensure(database, driver.as_ref(), tables).await
    }

    pub(super) fn records_table(&self) -> Alias {
        Alias::new(&self.table_state.tables.records)
    }

    pub(super) fn cron_schedules_table(&self) -> Alias {
        Alias::new(&self.table_state.tables.cron_schedules)
    }

    pub(super) fn cron_occurrences_table(&self) -> Alias {
        Alias::new(&self.table_state.tables.cron_occurrences)
    }

    pub(super) fn graphs_table(&self) -> Alias {
        Alias::new(&self.table_state.tables.graphs)
    }

    pub(super) fn graph_children_table(&self) -> Alias {
        Alias::new(&self.table_state.tables.graph_children)
    }

    pub(super) fn control_table(&self) -> Alias {
        Alias::new(&self.table_state.tables.control)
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
        let skew = self
            .table_state
            .due_skew_ms
            .load(std::sync::atomic::Ordering::Relaxed);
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
}

fn backend(database: &DatabaseConnection) -> Result<DbBackend, TaskStoreError> {
    if matches!(database.inner, DatabaseConnectionType::Disconnected) {
        return Err(TaskStoreError::Unavailable);
    }
    Ok(database.get_database_backend())
}

async fn detect_sqlite_in_memory(database: &DatabaseConnection) -> bool {
    if database.get_database_backend() != DbBackend::Sqlite {
        return false;
    }
    let statement = Statement::from_string(DbBackend::Sqlite, "PRAGMA database_list");
    let Ok(rows) = database.query_all_raw(statement).await else {
        return false;
    };
    rows.into_iter().any(|row| {
        let name = row.try_get::<String>("", "name").ok();
        let file = row.try_get::<String>("", "file").ok();
        name.as_deref() == Some("main") && file.as_deref() == Some("")
    })
}
