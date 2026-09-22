use super::{
    record, SqlTaskStore, TaskAdmission, TaskId, TaskStatus, TaskStoreError, FORMAT, TABLE,
};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, InsertStatement, OnConflict, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    pub(super) async fn admit_record(&self, task: TaskAdmission) -> Result<TaskId, TaskStoreError> {
        task.validate()?;
        let mut identity = Cond::any().add(Expr::col("id").eq(task.id.to_string()));
        if let Some(key) = task.idempotency {
            identity = identity.add(Expr::col("idempotency").eq(const_hex::encode(key)));
        }
        let expired = Query::delete()
            .from_table(TABLE)
            .cond_where(self.scope())
            .cond_where(identity.clone())
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").is_in(6_i64..11))
            .and_where(Expr::col("expires").lte(self.now()))
            .and_where(Expr::exists(self.graph_child_link()).not())
            .to_owned();
        self.database
            .execute(&expired)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let statement = self
            .insert_task(&task, *uuid::Uuid::new_v4().as_bytes())
            .on_conflict(OnConflict::new().do_nothing_on(["id"]).to_owned())
            .to_owned();
        self.database
            .execute(&statement)
            .await
            .map_err(|_| TaskStoreError::CommitUnknown(task.id))?;
        let query = self.select().cond_where(identity).to_owned();
        let rows = self
            .database
            .query_all(&query)
            .await
            .map_err(|_| TaskStoreError::CommitUnknown(task.id))?;
        if rows.len() != 1 {
            return Err(if rows.is_empty() {
                TaskStoreError::CommitUnknown(task.id)
            } else {
                TaskStoreError::IdempotencyConflict
            });
        }
        let stored = record::decode(
            rows.into_iter()
                .next()
                .ok_or(TaskStoreError::CommitUnknown(task.id))?,
        )?;
        if stored.admission.task_type != task.task_type
            || stored.admission.fingerprint != task.fingerprint
            || stored.admission.idempotency != task.idempotency
        {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        Ok(stored.admission.id)
    }

    pub(super) fn insert_task(
        &self,
        task: &TaskAdmission,
        incarnation: [u8; 16],
    ) -> InsertStatement {
        let status = if task.scheduled {
            TaskStatus::Scheduled
        } else {
            TaskStatus::Queued
        };
        Query::insert()
            .into_table(TABLE)
            .columns(record::COLUMNS)
            .values_panic([
                task.id.to_string().into(),
                const_hex::encode(incarnation).into(),
                FORMAT.into(),
                i64::from(task.task_type.kind).into(),
                task.task_type.identity.clone().into(),
                i64::from(task.task_type.version).into(),
                task.input.to_vec().into(),
                task.due_unix_millis.into(),
                i64::from(task.scheduled).into(),
                record::code(status).into(),
                task.idempotency.map(const_hex::encode).into(),
                const_hex::encode(task.fingerprint).into(),
                0_i64.into(),
                Option::<String>::None.into(),
                0_i64.into(),
                Option::<Vec<u8>>::None.into(),
                0_i64.into(),
                self.namespace.clone().into(),
            ])
            .to_owned()
    }
}
