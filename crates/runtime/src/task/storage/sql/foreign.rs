use super::{SqlTaskStore, TaskStoreError, record, schema};
use crate::task::storage::{ForeignFormatRecord, StoredTask, StoredTaskType};
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query, SelectStatement};
use sea_orm::{ConnectionTrait, QueryResult};

/// 四种方言都把 `SUBSTR` 作用在二进制列上时按字节截取，比较按字节进行。
const FIRST_BYTE: &str = "SUBSTR(input, 1, 1)";

impl SqlTaskStore {
    pub(super) async fn foreign_records(
        &self,
        readable: &[u8],
        limit: usize,
    ) -> Result<Vec<ForeignFormatRecord>, TaskStoreError> {
        let mut query: SelectStatement = Query::select()
            .columns(["id", "kind", "name", "version", "state"])
            .expr_as(Expr::cust(FIRST_BYTE), "format")
            .from(self.records_table())
            .cond_where(self.scope())
            .and_where(Expr::cust(schema::PENDING))
            .and_where(Expr::cust("LENGTH(input) > 0"))
            .order_by("id", Order::Asc)
            .to_owned();
        if !readable.is_empty() {
            let readable = readable.iter().map(|format| vec![*format]);
            query.and_where(Expr::cust(FIRST_BYTE).is_not_in(readable));
        }
        self.database
            .query_all_raw(self.limited(&query, limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .iter()
            .map(foreign)
            .collect()
    }

    pub(super) async fn unfinished_records(
        &self,
        name: String,
        limit: usize,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        let table = self.records_table();
        let query = self
            .select()
            .and_where(Expr::col((table.clone(), "name")).eq(name))
            .and_where(Expr::cust(schema::PENDING))
            .order_by((table, "id"), Order::Asc)
            .to_owned();
        let rows = self
            .database
            .query_all_raw(self.limited(&query, limit as u64))
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        // 无法按当前记录格式解码的行在按名扫描时跳过并计入告警日志，避免单行异常中断整页扫描。
        let total = rows.len();
        let records: Vec<StoredTask> = rows
            .into_iter()
            .filter_map(|row| record::decode(row, self.audit).ok())
            .collect();
        if records.len() < total {
            let skipped = total - records.len();
            tracing::warn!(
                skipped,
                "unfinished Task records this binary cannot read were skipped while listing them by name"
            );
        }
        Ok(records)
    }
}

fn corrupt<E>(_: E) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}

fn foreign(row: &QueryResult) -> Result<ForeignFormatRecord, TaskStoreError> {
    let kind = row.try_get::<i64>("", "kind").map_err(corrupt)?;
    let version = row.try_get::<i64>("", "version").map_err(corrupt)?;
    let format = row.try_get::<Vec<u8>>("", "format").map_err(corrupt)?;
    Ok(ForeignFormatRecord {
        id: record::task_id(row)?,
        task_type: StoredTaskType {
            kind: super::condition::key_from_column(kind),
            name: row.try_get("", "name").map_err(corrupt)?,
            version: u32::try_from(version).map_err(corrupt)?,
        },
        status: record::status(row.try_get::<i64>("", "state").map_err(corrupt)?)?,
        format: *format.first().ok_or(TaskStoreError::CorruptRecord)?,
    })
}
