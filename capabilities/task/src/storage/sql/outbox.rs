use super::{record, SqlTaskStore, TaskAdmission, TaskId, TaskStoreError};
use sea_orm::sea_query::{Cond, Expr, ExprTrait};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    /// 在调用方的连接或事务里写入一条接纳记录，提交权在调用方：回滚则记录不存在，提交后才可领取。
    /// 连接必须指向与本 store 相同的数据库与 schema；语句失败一律报 `Unavailable`，调用方的事务决定结局。
    pub async fn admit_in<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: TaskAdmission,
    ) -> Result<TaskId, TaskStoreError> {
        if connection.get_database_backend() != super::backend(&self.database)? {
            return Err(TaskStoreError::InvalidConfig(
                "connection backend differs from task storage",
            ));
        }
        task.validate()?;
        let by = self.audit.stamp(&task.actor)?;
        // 同一事务里重复提交同一幂等键先读回已写的行：再插一次会撞唯一索引，PostgreSQL 会因此中止调用方的事务。
        if let Some(existing) = self.admitted_in(connection, &task).await? {
            return Ok(existing);
        }
        self.admit_on(connection, &task, &by)
            .await
            .map_err(|error| match error {
                TaskStoreError::CommitUnknown(_) => TaskStoreError::Unavailable,
                error => error,
            })
    }

    async fn admitted_in<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
    ) -> Result<Option<TaskId>, TaskStoreError> {
        let Some(key) = task.idempotency else {
            return Ok(None);
        };
        let query = self
            .select()
            .and_where(Expr::col("idempotency").eq(const_hex::encode(key)))
            .cond_where(
                Cond::any()
                    .add(Expr::col("state").lt(6_i64))
                    .add(Expr::col("expires").gt(self.now())),
            )
            .to_owned();
        let Some(row) = connection
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        else {
            return Ok(None);
        };
        let stored = record::decode(row, self.audit)?;
        if stored.admission.task_type != task.task_type
            || stored.admission.fingerprint != task.fingerprint
        {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        Ok(Some(stored.admission.id))
    }
}
