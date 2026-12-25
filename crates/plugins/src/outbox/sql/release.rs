//! `SqlLeaseTable` 的还租、释放与归属删除实现。

use super::{SqlLeaseTable, bounded_error};
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr, Value};
use crate::seaorm::sql::{placeholders, statement};

impl<'a> SqlLeaseTable<'a> {
    /// 交还指定 `owners` 仍持有的租约；`refund_attempt` 为 true 时退还本次认领计入的尝试次数。
    pub async fn surrender_leases<C: ConnectionTrait>(
        &self,
        db: &C,
        owners: &[String],
        reset_lease_until: Value,
        refund_attempt: bool,
    ) -> Result<u64, DbErr> {
        self.surrender_leases_except_i64(db, owners, &[], reset_lease_until, refund_attempt)
            .await
    }

    /// 交还指定 `owners` 仍持有的租约，并跳过 `excluded_ids`（例如已外发但超时的未知结果行）。
    pub async fn surrender_leases_except_i64<C: ConnectionTrait>(
        &self,
        db: &C,
        owners: &[String],
        excluded_ids: &[i64],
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
        let mut sql = format!(
            "UPDATE {} SET lease_owner = NULL, {} = ?{} WHERE {}lease_owner IN ({})",
            self.table,
            self.lease_until_col,
            refund_expr,
            status_filter,
            placeholders(owners.len())
        );
        if !excluded_ids.is_empty() {
            sql.push_str(&format!(
                " AND id NOT IN ({})",
                placeholders(excluded_ids.len())
            ));
        }
        let mut values = Vec::with_capacity(2 + owners.len() + excluded_ids.len());
        values.push(reset_lease_until);
        if let Some(status) = self.pending_status {
            values.push(Value::from(status));
        }
        values.extend(owners.iter().map(|owner| Value::from(owner.as_str())));
        values.extend(excluded_ids.iter().copied().map(Value::from));
        let result = db
            .execute_raw(statement(db.get_database_backend(), &sql, values))
            .await?;
        Ok(result.rows_affected())
    }

    /// 释放 `owner` 持有的 `i64` 主键行并把下次可领时间推到 `retry_at_ms`，记录截断后的 `last_error`。
    /// `refund_attempt` 为 true 时扣减本次领取计入的尝试次数（且不会扣为负值）。
    #[allow(clippy::too_many_arguments)]
    pub async fn release_owned_i64<C: ConnectionTrait>(
        &self,
        db: &C,
        owner: &str,
        ids: &[i64],
        retry_at_ms: i64,
        error: &str,
        refund_attempt: bool,
    ) -> Result<u64, DbErr> {
        if ids.is_empty() {
            return Ok(0);
        }
        let refund_expr = if refund_attempt {
            ", attempts = CASE WHEN attempts > 0 THEN attempts - 1 ELSE 0 END"
        } else {
            ""
        };
        let sql = format!(
            "UPDATE {} SET lease_owner = NULL, {} = ?, last_error = ?{} \
             WHERE lease_owner = ? AND id IN ({})",
            self.table,
            self.lease_until_col,
            refund_expr,
            placeholders(ids.len())
        );
        let mut values = Vec::with_capacity(3 + ids.len());
        values.push(Value::from(retry_at_ms));
        values.push(Value::from(bounded_error(error)));
        values.push(Value::from(owner));
        values.extend(ids.iter().copied().map(Value::from));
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

    /// 按可选 `owner` 守卫释放指定字符串主键行的租约，重置为 `reset_lease_until`。
    pub async fn release_claimed_str<C: ConnectionTrait>(
        &self,
        db: &C,
        owner: Option<&str>,
        ids: &[String],
        reset_lease_until: Value,
    ) -> Result<u64, DbErr> {
        if ids.is_empty() {
            return Ok(0);
        }
        let status_filter = if self.pending_status.is_some() {
            "status = ? AND "
        } else {
            ""
        };
        let owner_filter = if owner.is_some() {
            " AND lease_owner = ?"
        } else {
            ""
        };
        let sql = format!(
            "UPDATE {} SET lease_owner = NULL, {} = ? WHERE {}id IN ({}){}",
            self.table,
            self.lease_until_col,
            status_filter,
            placeholders(ids.len()),
            owner_filter
        );
        let mut values = Vec::with_capacity(3 + ids.len());
        values.push(reset_lease_until);
        if let Some(status) = self.pending_status {
            values.push(Value::from(status));
        }
        values.extend(ids.iter().map(|id| Value::from(id.as_str())));
        if let Some(owner) = owner {
            values.push(Value::from(owner));
        }
        let result = db
            .execute_raw(statement(db.get_database_backend(), &sql, values))
            .await?;
        Ok(result.rows_affected())
    }
}

#[cfg(test)]
mod tests {
    use super::SqlLeaseTable;

    #[test]
    fn dynamic_table_name_and_extra_predicate_render_expected_candidate_sql() {
        let table_name = format!("{}_outbox", "tenant_a");
        let lease = SqlLeaseTable {
            table: &table_name,
            lease_until_col: "lease_until_ms",
            lease_until_nullable: false,
            next_attempt_col: Some("next_attempt_at_ms"),
            next_attempt_from: None,
            pending_status: Some("pending"),
            extra_due_predicate: Some("attempts < max_attempts"),
            increment_attempts_on_claim: true,
            order_by: "id",
        };
        assert_eq!(
            lease.candidate_sql(),
            "SELECT id FROM tenant_a_outbox WHERE status = ? AND next_attempt_at_ms <= ? AND lease_until_ms <= ? AND attempts < max_attempts ORDER BY id LIMIT ?"
        );
    }
}
