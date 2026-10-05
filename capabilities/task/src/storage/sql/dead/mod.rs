use super::{record, schema, SqlTaskStore, TaskAdmission, TaskStoreError, FORMAT, TABLE};
use crate::storage::{DeadLetterScan, DeadLetterStore, StoredDeadLetter, StoredTaskType};
use crate::{TaskFuture, TaskId};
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
            .columns(["id", "kind", "identity", "version", "dead_unix_millis"])
            .from(TABLE)
            .cond_where(self.dead())
            .order_by("dead_unix_millis", Order::Asc)
            .order_by("id", Order::Asc)
            .to_owned();
        if let Some(identity) = scan.identity {
            query.and_where(Expr::col("identity").eq(identity));
        }
        if let Some(after) = scan.after {
            query
                .and_where(Expr::col("dead_unix_millis").gte(after.dead_unix_millis))
                .cond_where(
                    Cond::any()
                        .add(Expr::col("dead_unix_millis").gt(after.dead_unix_millis))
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
}

fn corrupt<E>(_: E) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}

fn dead_letter(row: &QueryResult) -> Result<StoredDeadLetter, TaskStoreError> {
    let task_type = StoredTaskType {
        kind: crate::storage::sql::condition::key_from_column(
            row.try_get::<i64>("", "kind").map_err(corrupt)?,
        ),
        identity: row.try_get("", "identity").map_err(corrupt)?,
        version: u32::try_from(row.try_get::<i64>("", "version").map_err(corrupt)?)
            .map_err(corrupt)?,
    };
    Ok(StoredDeadLetter {
        id: record::task_id(row)?,
        task_type,
        dead_unix_millis: row.try_get("", "dead_unix_millis").map_err(corrupt)?,
    })
}
