use super::{
    StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease, TaskSnapshot, TaskStore,
    TaskStoreError,
};
use crate::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use kxed_core::audit::{Actor, ActorIdKind};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend, Statement};
use std::sync::Arc;
use std::time::Duration;

mod admission;
mod audit;
mod checkpoint;
mod claim;
mod condition;
mod connection;
mod cron;
mod driver;
mod graph;
mod lease;
mod record;
mod schema;
mod settlement;
mod transaction;

pub use connection::SqlTaskStoreConfig;
pub(super) use driver::read_only::observe as observe_read_only;

const TABLE: &str = "kxed_task_records";
const FORMAT: i64 = 1;

#[derive(Clone)]
pub struct SqlTaskStore {
    database: DatabaseConnection,
    namespace: String,
    driver: Arc<dyn driver::Driver>,
    audit: audit::Audit,
    settled_prefixes: graph::frontier::SettledPrefixes,
    quarantine: claim::Quarantine,
    /// 连接池由 `connect` 创建并在建立连接时设置了会话上限；应用传入的连接池仍逐事务设置。
    sessions_limited: bool,
    /// 只有 `connect` 自建的网络连接池在回池时关闭超时或带着事务的连接，BEGIN 才能设期限。
    begin_limit: Option<Duration>,
    /// 控制面读取、后台读与取消的并发上限，使续租、领取与结算总有连接可用；应用传入的连接池容量未知，不设闸门。
    control_gate: Option<Arc<tokio::sync::Semaphore>>,
    /// 单连接池里闸门预留不出连接，后台读不再排进闸门，否则高频进度轮询串成一队、超过控制期限。
    gate_background: bool,
    keepalive: Option<Arc<std::sync::Mutex<Option<driver::sqlite::Keepalive>>>>,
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
        let driver = driver::detect(&database).await?;
        let audit = audit::Audit {
            dialect: driver.dialect().audit,
            kind: actor_id,
        };
        Ok(Self {
            database,
            namespace,
            driver,
            audit,
            settled_prefixes: Default::default(),
            quarantine: Default::default(),
            sessions_limited: false,
            begin_limit: None,
            control_gate: None,
            gate_background: false,
            keepalive: None,
        })
    }

    /// 闸门在排队等许可时才计入调用方的期限；工作 future 在拿到许可前不会被 poll。
    /// 工作内部不能再取许可：闸门只有 1 个许可时会永远等待。
    fn gated<'a, T: Send + 'a>(
        &'a self,
        work: impl std::future::Future<Output = T> + Send + 'a,
    ) -> TaskFuture<'a, T> {
        Box::pin(async move {
            let _permit = self.control_permit().await;
            work.await
        })
    }

    fn background<'a, T: Send + 'a>(
        &'a self,
        work: impl std::future::Future<Output = T> + Send + 'a,
    ) -> TaskFuture<'a, T> {
        Box::pin(async move {
            let _permit = self.background_permit().await;
            work.await
        })
    }

    /// 已有表的审计列类型与 `actor_id` 不符时返回 `SchemaMismatch`，不执行任何 DDL。
    pub async fn migrate(
        database: &DatabaseConnection,
        actor_id: ActorIdKind,
    ) -> Result<(), TaskStoreError> {
        let driver = driver::detect(database).await?;
        schema::initialize(database, driver.as_ref(), actor_id).await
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

    fn select(&self) -> SelectStatement {
        Query::select()
            .from(TABLE)
            .columns(record::COLUMNS.map(|column| (TABLE, column)))
            .columns(audit::CREATOR.map(|column| (TABLE, column)))
            .and_where(Expr::col((TABLE, "namespace")).eq(self.namespace.clone()))
            .to_owned()
    }

    fn limited(&self, query: &SelectStatement, limit: u64) -> Statement {
        self.driver.limited(query, limit)
    }

    async fn read(&self, id: TaskId) -> Result<Option<StoredTask>, TaskStoreError> {
        let query = self
            .select()
            .and_where(Expr::col("id").eq(id.to_string()))
            .cond_where(
                Cond::any()
                    .add(Expr::col("state").lt(6_i64))
                    .add(Expr::col("expires").gt(self.now()))
                    .add(Expr::exists(self.retained_graph_child())),
            )
            .to_owned();
        self.database
            .query_one(&query)
            .await
            .map_err(crate::storage::backend::unavailable)?
            .map(|row| record::decode(row, self.audit))
            .transpose()
    }

    async fn check_health(&self) -> Result<(), TaskStoreError> {
        let clock = Query::select().expr_as(self.now(), "clock").to_owned();
        let current = self
            .database
            .query_one(&clock)
            .await
            .map_err(crate::storage::backend::unavailable)?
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
            .and_where(Expr::col("format_version").ne(FORMAT))
            .to_owned();
        if let Some(row) = self
            .database
            .query_one_raw(self.limited(&query, 1))
            .await
            .map_err(crate::storage::backend::unavailable)?
        {
            record::corrupt_row(&row);
            return Err(TaskStoreError::CorruptRecord);
        }
        self.check_cron_health().await?;
        self.check_graph_health().await
    }

    async fn snapshot(&self, id: TaskId) -> Result<Option<TaskSnapshot>, TaskStoreError> {
        let query = Query::select()
            .from(TABLE)
            .columns(record::SNAPSHOT_COLUMNS)
            .cond_where(self.by_id(id))
            .cond_where(
                Cond::any()
                    .add(Expr::col("state").lt(6_i64))
                    .add(Expr::col("expires").gt(self.now()))
                    .add(Expr::exists(self.retained_graph_child())),
            )
            .to_owned();
        self.database
            .query_one(&query)
            .await
            .map_err(crate::storage::backend::unavailable)?
            .map(|row| record::snapshot(&row))
            .transpose()
    }

    /// 一条语句读出仍未结束的记录，其余 id 都交给等待者各自读取。
    async fn settled_records(&self, ids: Vec<TaskId>) -> Result<Vec<TaskId>, TaskStoreError> {
        if ids.is_empty() {
            return Ok(ids);
        }
        let query = Query::select()
            .column("id")
            .from(TABLE)
            .cond_where(self.scope())
            .and_where(Expr::col("id").is_in(ids.iter().map(ToString::to_string)))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").lt(6_i64))
            .to_owned();
        let pending = self
            .database
            .query_all(&query)
            .await
            .map_err(crate::storage::backend::unavailable)?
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

impl TaskStore for SqlTaskStore {
    fn admit(&self, task: TaskAdmission) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(self.admit_record(task, None))
    }

    fn admit_within(
        &self,
        task: TaskAdmission,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<TaskId, TaskStoreError>> {
        Box::pin(self.admit_record(task, Some(deadline)))
    }

    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>> {
        self.gated(self.read(id))
    }

    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Option<TaskSnapshot>, TaskStoreError>> {
        self.gated(self.snapshot(id))
    }

    fn settled_among(
        &self,
        ids: Vec<TaskId>,
    ) -> TaskFuture<'_, Result<Vec<TaskId>, TaskStoreError>> {
        self.gated(self.settled_records(ids))
    }

    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<crate::storage::TaskLeaseSnapshot>, TaskStoreError>> {
        self.background(self.observe_execution_lease(lease))
    }

    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
        let claim = self.claim_records(request);
        Box::pin(async move { claim.await.map(|claimed| claimed.tasks) })
    }

    fn claim_rounds(
        &self,
        request: TaskClaim,
    ) -> TaskFuture<'_, Result<crate::storage::ClaimedTasks, TaskStoreError>> {
        Box::pin(self.claim_records(request))
    }

    fn renew(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.renew_lease(lease, duration))
    }

    fn finish(
        &self,
        lease: TaskLease,
        status: TaskStatus,
        result: Bytes,
        retention: Duration,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.finish_record(lease, status, result, retention))
    }

    fn checkpoint(
        &self,
        lease: TaskLease,
        checkpoint: TaskCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.checkpoint_record(lease, checkpoint))
    }

    fn cancel(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        Box::pin(self.cancel_record(id, result, retention, actor, None))
    }

    fn cancel_within(
        &self,
        id: TaskId,
        result: Bytes,
        retention: Duration,
        actor: Actor,
        deadline: tokio::time::Instant,
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        Box::pin(self.cancel_record(id, result, retention, actor, Some(deadline)))
    }

    fn release(&self, lease: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.release_lease(lease))
    }

    fn prune(&self, limit: usize) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        Box::pin(self.prune_storage(limit))
    }

    fn health(&self) -> TaskFuture<'_, Result<(), TaskStoreError>> {
        Box::pin(self.check_health())
    }
}
