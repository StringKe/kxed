use super::super::{Inspection, TaskStoreError};
use super::{record, schema, SqlTaskStore, FORMAT};
use crate::task::TaskId;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    pub(super) async fn check_health(&self) -> Result<(), TaskStoreError> {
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
    pub(super) async fn inspection(&self, id: TaskId) -> Result<Inspection, TaskStoreError> {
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

    pub(super) async fn retained_child(
        &self,
        id: TaskId,
        incarnation: &str,
    ) -> Result<bool, TaskStoreError> {
        let query = self.retained_graph_child_for(&id.to_string(), incarnation);
        let row = self
            .database
            .query_one_raw(self.limited(&query, 1))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        Ok(row.is_some())
    }

    /// 一条语句读出仍未结束的记录，其余 id 都交给等待者各自读取。
    pub(super) async fn settled_records(
        &self,
        ids: Vec<TaskId>,
    ) -> Result<Vec<TaskId>, TaskStoreError> {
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
