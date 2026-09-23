use super::{
    StoredTask, TaskAdmission, TaskCheckpoint, TaskClaim, TaskLease, TaskSnapshot, TaskStore,
    TaskStoreError,
};
use crate::{TaskFuture, TaskId, TaskStatus};
use bytes::Bytes;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DbBackend};
use std::time::Duration;

mod admission;
mod checkpoint;
mod claim;
mod connection;
mod cron;
mod graph;
mod lease;
mod record;
mod schema;
mod settlement;
mod transaction;

pub use connection::SqlTaskStoreConfig;

const TABLE: &str = "kxed_task_records";
const FORMAT: i64 = 1;

#[derive(Clone)]
pub struct SqlTaskStore {
    database: DatabaseConnection,
    namespace: String,
    clock: &'static str,
}

impl SqlTaskStore {
    pub fn new(
        database: DatabaseConnection,
        namespace: impl Into<String>,
    ) -> Result<Self, TaskStoreError> {
        let namespace = namespace.into();
        if !connection::valid_namespace(&namespace) {
            return Err(TaskStoreError::InvalidRecord);
        }
        let clock = match backend(&database)? {
            DbBackend::Postgres => {
                "CAST(FLOOR(EXTRACT(EPOCH FROM clock_timestamp()) * 1000) AS BIGINT)"
            }
            DbBackend::MySql => "CAST(UNIX_TIMESTAMP(CURRENT_TIMESTAMP(3)) * 1000 AS SIGNED)",
            DbBackend::Sqlite => "CAST(unixepoch('subsec') * 1000 AS INTEGER)",
            _ => return Err(TaskStoreError::UnsupportedBackend),
        };
        Ok(Self {
            database,
            namespace,
            clock,
        })
    }

    pub async fn migrate(database: &DatabaseConnection) -> Result<(), TaskStoreError> {
        schema::initialize(database).await
    }

    fn scope(&self) -> Cond {
        Cond::all().add(Expr::col("namespace").eq(self.namespace.clone()))
    }

    fn by_id(&self, id: TaskId) -> Cond {
        self.scope().add(Expr::col("id").eq(id.to_string()))
    }

    fn now(&self) -> Expr {
        Expr::cust(self.clock)
    }

    fn select(&self) -> SelectStatement {
        Query::select()
            .from(TABLE)
            .columns(record::COLUMNS.map(|column| (TABLE, column)))
            .and_where(Expr::col((TABLE, "namespace")).eq(self.namespace.clone()))
            .to_owned()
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
            .map_err(|_| TaskStoreError::Unavailable)?
            .map(record::decode)
            .transpose()
    }

    async fn check_health(&self) -> Result<(), TaskStoreError> {
        let clock = Query::select().expr_as(self.now(), "clock").to_owned();
        let current = self
            .database
            .query_one(&clock)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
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
            .limit(1)
            .to_owned();
        if self
            .database
            .query_one(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .is_some()
        {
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
            .map_err(|_| TaskStoreError::Unavailable)?
            .map(|row| record::snapshot(&row))
            .transpose()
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
        Box::pin(self.admit_record(task))
    }

    fn get(&self, id: TaskId) -> TaskFuture<'_, Result<Option<StoredTask>, TaskStoreError>> {
        Box::pin(self.read(id))
    }

    fn inspect(&self, id: TaskId) -> TaskFuture<'_, Result<Option<TaskSnapshot>, TaskStoreError>> {
        Box::pin(self.snapshot(id))
    }

    fn observe_lease(
        &self,
        lease: TaskLease,
    ) -> TaskFuture<'_, Result<Option<crate::storage::TaskLeaseSnapshot>, TaskStoreError>> {
        Box::pin(self.observe_execution_lease(lease))
    }

    fn claim(&self, request: TaskClaim) -> TaskFuture<'_, Result<Vec<StoredTask>, TaskStoreError>> {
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
    ) -> TaskFuture<'_, Result<Option<TaskStatus>, TaskStoreError>> {
        Box::pin(self.cancel_record(id, result, retention))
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
