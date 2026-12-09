use super::{record, schema, SqlTaskStore, TaskAdmission, TaskStoreError, FORMAT};
use crate::task::storage::{
    DeadCount, DeadLetterScan, DeadLetterStore, StoredDeadLetter, StoredTaskType,
};
use crate::task::{TaskFuture, TaskId};
use kxed_core::audit::Actor;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use sea_orm::{ConnectionTrait, QueryResult};

mod requeue;

impl DeadLetterStore for SqlTaskStore {
    fn list_dead(
        &self,
        scan: DeadLetterScan,
    ) -> TaskFuture<'_, Result<Vec<StoredDeadLetter>, TaskStoreError>> {
        self.gated(move |store| async move { store.dead_letters(scan).await })
    }

    fn requeue_dead(
        &self,
        id: TaskId,
        replacement: TaskAdmission,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(self.requeue_dead_record(id, replacement))
    }

    fn purge_dead(
        &self,
        ids: Vec<TaskId>,
        actor: Actor,
    ) -> TaskFuture<'_, Result<u64, TaskStoreError>> {
        Box::pin(self.purge_dead_records(ids, actor))
    }
}

impl SqlTaskStore {
    /// 仍在保留期内的死信行；字面谓词让查询选用只收录死信的部分索引。
    fn dead(&self) -> Cond {
        self.scope()
            .add(Expr::col("format_version").eq(FORMAT))
            .add(Expr::cust(schema::DEAD))
            .add(Expr::col("expires").gt(self.now()))
    }

    async fn dead_letters(
        &self,
        scan: DeadLetterScan,
    ) -> Result<Vec<StoredDeadLetter>, TaskStoreError> {
        scan.validate()?;
        let mut query = Query::select()
            .columns(["id", "kind", "name", "version", "dead_unix_ms"])
            .from(self.records_table())
            .cond_where(self.dead())
            .order_by("dead_unix_ms", Order::Asc)
            .order_by("id", Order::Asc)
            .to_owned();
        if let Some(name) = scan.name {
            query.and_where(Expr::col("name").eq(name));
        }
        if let Some(after) = scan.after {
            query
                .and_where(Expr::col("dead_unix_ms").gte(after.dead_unix_ms))
                .cond_where(
                    Cond::any()
                        .add(Expr::col("dead_unix_ms").gt(after.dead_unix_ms))
                        .add(Expr::col("id").gt(after.id.to_string())),
                );
        }
        self.database
            .query_all_raw(self.limited(&query, scan.limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .iter()
            .map(dead_letter)
            .collect()
    }

    /// 与 `dead_letters` 同谓词的 `GROUP BY` 聚合：经死信部分索引定位后回表读取分组列，开销仅与保留期内死信条数成正比。
    pub(in crate::task::storage::sql) async fn dead_counts(
        &self,
    ) -> Result<Vec<DeadCount>, TaskStoreError> {
        let query = Query::select()
            .columns(["kind", "name", "version"])
            .expr_as(Expr::cust("COUNT(*)"), "records")
            .from(self.records_table())
            .cond_where(self.dead())
            .group_by_columns(["kind", "name", "version"])
            .to_owned();
        self.database
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .iter()
            .map(|row| {
                let declared = task_type(row)?;
                Ok(DeadCount {
                    key: declared.kind,
                    name: declared.name,
                    version: declared.version,
                    dead: u64::try_from(row.try_get::<i64>("", "records").map_err(corrupt)?)
                        .map_err(corrupt)?,
                })
            })
            .collect()
    }
}

fn corrupt<E>(_: E) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}

fn task_type(row: &QueryResult) -> Result<StoredTaskType, TaskStoreError> {
    Ok(StoredTaskType {
        kind: crate::task::storage::sql::condition::key_from_column(
            row.try_get::<i64>("", "kind").map_err(corrupt)?,
        ),
        name: row.try_get("", "name").map_err(corrupt)?,
        version: u32::try_from(row.try_get::<i64>("", "version").map_err(corrupt)?)
            .map_err(corrupt)?,
    })
}

fn dead_letter(row: &QueryResult) -> Result<StoredDeadLetter, TaskStoreError> {
    Ok(StoredDeadLetter {
        id: record::task_id(row)?,
        task_type: task_type(row)?,
        dead_unix_ms: row.try_get("", "dead_unix_ms").map_err(corrupt)?,
    })
}
