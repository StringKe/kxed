//! 跨方言（SQLite / PostgreSQL / MySQL / TiDB）SQL Outbox 公共建表、原子租约认领与还租底座。

use crate::seaorm::sea_orm::{ConnectionTrait, DbErr, QueryResult, Value};
use crate::seaorm::sql::{bounded_text, placeholders, statement};
use crate::seaorm::SqlDialect;

/// MySQL / TiDB 建表默认表选项。
#[allow(unused_imports)]
pub(crate) use crate::seaorm::sql::MYSQL_OPTIONS;

/// Outbox `last_error` 列统一截断字节上限。
pub const MAX_ERROR_BYTES: usize = 512;

/// 按统一字节上限截断错误文本（不切碎 UTF-8 字符）。
pub fn bounded_error(error: &str) -> String {
    bounded_text(error, MAX_ERROR_BYTES)
}

/// MySQL 与 TiDB 不支持 `CREATE INDEX IF NOT EXISTS`，生成随建表语句内联的索引片段；其余方言返回空串。
pub fn inline_indexes(dialect: SqlDialect, indexes: &[(&str, &str)]) -> String {
    if !dialect.is_mysql_family() {
        return String::new();
    }
    indexes
        .iter()
        .map(|(name, cols)| format!(", INDEX {name} ({cols})"))
        .collect()
}

/// 非 MySQL/TiDB 方言生成独立的 `CREATE INDEX IF NOT EXISTS` 语句列表。
pub fn create_index_statements(
    dialect: SqlDialect,
    table: &str,
    indexes: &[(&str, &str)],
) -> Vec<String> {
    if dialect.is_mysql_family() {
        return Vec::new();
    }
    indexes
        .iter()
        .map(|(name, cols)| format!("CREATE INDEX IF NOT EXISTS {name} ON {table} ({cols})"))
        .collect()
}

/// 跨方言 SQL Outbox 表的租约与认领描述符。
///
/// 采用三步条件 UPDATE 原子认领协议（`SELECT id` -> `UPDATE ... WHERE <due> AND id IN (...)` -> `SELECT <cols> WHERE lease_owner = ?`），
/// 在 SQLite、PostgreSQL、MySQL 与 TiDB 上均逐行原子且不依赖 `SKIP LOCKED`。
#[derive(Clone, Copy, Debug)]
pub struct SqlLeaseTable {
    pub table: &'static str,
    pub lease_until_col: &'static str,
    pub lease_until_nullable: bool,
    pub next_attempt_col: Option<&'static str>,
    pub pending_status: Option<&'static str>,
    pub increment_attempts_on_claim: bool,
    pub order_by: &'static str,
}

impl SqlLeaseTable {
    fn lease_expired_expr(&self) -> String {
        if self.lease_until_nullable {
            format!(
                "({col} IS NULL OR {col} <= ?)",
                col = self.lease_until_col
            )
        } else {
            format!("{} <= ?", self.lease_until_col)
        }
    }

    fn due_where_clause(&self) -> String {
        let mut parts = Vec::with_capacity(3);
        if self.pending_status.is_some() {
            parts.push("status = ?".to_owned());
        }
        if let Some(col) = self.next_attempt_col {
            parts.push(format!("{col} <= ?"));
        }
        parts.push(self.lease_expired_expr());
        parts.join(" AND ")
    }

    fn due_values(&self, now_ms: i64) -> Vec<Value> {
        let mut vals = Vec::with_capacity(3);
        if let Some(status) = self.pending_status {
            vals.push(Value::from(status));
        }
        if self.next_attempt_col.is_some() {
            vals.push(Value::from(now_ms));
        }
        vals.push(Value::from(now_ms));
        vals
    }

    /// 候选行查询 SQL（供测试验证查询计划及内部认领复用）。
    pub fn candidate_sql(&self) -> String {
        format!(
            "SELECT id FROM {} WHERE {} ORDER BY {} LIMIT ?",
            self.table,
            self.due_where_clause(),
            self.order_by
        )
    }

    /// 原子认领 `i64` 主键的到期 Outbox 行，返回按 `order_by` 排序的原始行。
    pub async fn claim_i64<C: ConnectionTrait>(
        &self,
        db: &C,
        select_cols: &str,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> Result<Vec<QueryResult>, DbErr> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let backend = db.get_database_backend();
        let mut cand_vals = self.due_values(now_ms);
        cand_vals.push(Value::from(i64::from(limit)));
        let rows = db
            .query_all_raw(statement(backend, &self.candidate_sql(), cand_vals))
            .await?;
        let ids: Vec<Value> = rows
            .iter()
            .map(|row| row.try_get_by_index::<i64>(0).map(Value::from))
            .collect::<Result<_, _>>()?;
        self.claim_ids(db, select_cols, owner, now_ms, lease_until_ms, ids)
            .await
    }

    /// 原子认领字符串主键的到期 Outbox 行，返回按 `order_by` 排序的原始行。
    pub async fn claim_str<C: ConnectionTrait>(
        &self,
        db: &C,
        select_cols: &str,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> Result<Vec<QueryResult>, DbErr> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let backend = db.get_database_backend();
        let mut cand_vals = self.due_values(now_ms);
        cand_vals.push(Value::from(i64::from(limit)));
        let rows = db
            .query_all_raw(statement(backend, &self.candidate_sql(), cand_vals))
            .await?;
        let ids: Vec<Value> = rows
            .iter()
            .map(|row| row.try_get_by_index::<String>(0).map(Value::from))
            .collect::<Result<_, _>>()?;
        self.claim_ids(db, select_cols, owner, now_ms, lease_until_ms, ids)
            .await
    }

    async fn claim_ids<C: ConnectionTrait>(
        &self,
        db: &C,
        select_cols: &str,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
        ids: Vec<Value>,
    ) -> Result<Vec<QueryResult>, DbErr> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let backend = db.get_database_backend();
        let set_attempts = if self.increment_attempts_on_claim {
            ", attempts = attempts + 1"
        } else {
            ""
        };
        let update_sql = format!(
            "UPDATE {} SET lease_owner = ?, {} = ?{} WHERE {} AND id IN ({})",
            self.table,
            self.lease_until_col,
            set_attempts,
            self.due_where_clause(),
            placeholders(ids.len())
        );
        let mut update_vals = Vec::with_capacity(5 + ids.len());
        update_vals.push(Value::from(owner));
        update_vals.push(Value::from(lease_until_ms));
        update_vals.extend(self.due_values(now_ms));
        update_vals.extend(ids);
        let updated = db
            .execute_raw(statement(backend, &update_sql, update_vals))
            .await?;
        if updated.rows_affected() == 0 {
            return Ok(Vec::new());
        }

        let (read_sql, read_vals) = if let Some(status) = self.pending_status {
            (
                format!(
                    "SELECT {select_cols} FROM {} WHERE status = ? AND lease_owner = ? ORDER BY {}",
                    self.table, self.order_by
                ),
                vec![Value::from(status), Value::from(owner)],
            )
        } else {
            (
                format!(
                    "SELECT {select_cols} FROM {} WHERE lease_owner = ? ORDER BY {}",
                    self.table, self.order_by
                ),
                vec![Value::from(owner)],
            )
        };
        db.query_all_raw(statement(backend, &read_sql, read_vals))
            .await
    }

    /// 交还指定 `owners` 仍持有的租约；`refund_attempt` 为 true 时退还本次认领计入的尝试次数。
    pub async fn surrender_leases<C: ConnectionTrait>(
        &self,
        db: &C,
        owners: &[String],
        reset_lease_until: Value,
        refund_attempt: bool,
    ) -> Result<u64, DbErr> {
        if owners.is_empty() {
            return Ok(0);
        }
        let refund_expr = if refund_attempt {
            ", attempts = CASE WHEN attempts > 0 THEN attempts - 1 ELSE 0 END"
        } else {
            ""
        };
        let status_filter = if self.pending_status.is_some() {
            "status = ? AND "
        } else {
            ""
        };
        let sql = format!(
            "UPDATE {} SET lease_owner = NULL, {} = ?{} WHERE {}lease_owner IN ({})",
            self.table,
            self.lease_until_col,
            refund_expr,
            status_filter,
            placeholders(owners.len())
        );
        let mut values = Vec::with_capacity(2 + owners.len());
        values.push(reset_lease_until);
        if let Some(status) = self.pending_status {
            values.push(Value::from(status));
        }
        values.extend(owners.iter().map(|owner| Value::from(owner.as_str())));
        let result = db
            .execute_raw(statement(db.get_database_backend(), &sql, values))
            .await?;
        Ok(result.rows_affected())
    }

    /// 仅删除仍由 `owner` 持有的 `i64` 主键行。
    pub async fn delete_owned_i64<C: ConnectionTrait>(
        &self,
        db: &C,
        owner: &str,
        ids: &[i64],
    ) -> Result<u64, DbErr> {
        if ids.is_empty() {
            return Ok(0);
        }
        let sql = format!(
            "DELETE FROM {} WHERE lease_owner = ? AND id IN ({})",
            self.table,
            placeholders(ids.len())
        );
        let mut values = Vec::with_capacity(1 + ids.len());
        values.push(Value::from(owner));
        values.extend(ids.iter().copied().map(Value::from));
        let result = db
            .execute_raw(statement(db.get_database_backend(), &sql, values))
            .await?;
        Ok(result.rows_affected())
    }
}
