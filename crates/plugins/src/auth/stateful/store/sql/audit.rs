use super::{AuthError, SqlAuthStore, active, unavailable};
use crate::auth::AuthAudit;
use kxed_core::audit::{ActorIdValue, SqlDialect, Stamp, now_expr};
use kxed_core::command::MAX_RUN_ROWS;
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, LockType, Order, Query};
use std::collections::BTreeSet;

impl SqlAuthStore {
    fn now(&self) -> Expr {
        Expr::cust(now_expr(self.dialect))
    }

    /// uuid 的编码与 SeaORM 对同一类型的编码一致：PostgreSQL 原生 uuid，其余后端 16 字节。
    fn actor_id(&self, value: &ActorIdValue) -> Expr {
        match value {
            ActorIdValue::Int(id) => Expr::val(*id),
            ActorIdValue::Text(id) => Expr::val(id.to_string()),
            ActorIdValue::Uuid(id) => match self.dialect {
                SqlDialect::Postgres => Expr::val(id.to_string()).cast_as("uuid"),
                SqlDialect::MySql | SqlDialect::TiDb | SqlDialect::Sqlite => {
                    Expr::val(id.as_bytes().to_vec())
                }
            },
        }
    }

    pub(super) fn created(&self, by: &Stamp) -> [(&'static str, Expr); 6] {
        let id = self.actor_id(&by.id);
        let kind = Expr::val(by.actor_type.to_string());
        [
            ("created_at", self.now()),
            ("created_by_id", id.clone()),
            ("created_by_type", kind.clone()),
            ("updated_at", self.now()),
            ("updated_by_id", id),
            ("updated_by_type", kind),
        ]
    }

    /// 撤销命中的未删除记录：保留期为 0 时直接物理删除，否则软删除并将 `expires_at` 设为保留期截止时刻以防审计列被提前清理。
    pub(super) async fn retire(
        &self,
        connection: &impl ConnectionTrait,
        condition: Cond,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        let condition = condition.add(Expr::col("deleted_at").is_null());
        let result = if audit.retention_secs == 0 {
            let query = Query::delete()
                .from_table(self.tables.records_iden())
                .cond_where(condition)
                .to_owned();
            connection.execute(&query).await
        } else {
            let keep = audit
                .now
                .saturating_add(i64::try_from(audit.retention_secs).unwrap_or(i64::MAX));
            let id = self.actor_id(&audit.by.id);
            let kind = audit.by.actor_type.to_string();
            let query = Query::update()
                .table(self.tables.records_iden())
                .value("updated_at", self.now())
                .value("updated_by_id", id.clone())
                .value("updated_by_type", kind.clone())
                .value("deleted_at", self.now())
                .value("deleted_by_id", id)
                .value("deleted_by_type", kind)
                .value("expires_at", keep)
                .value("expires_at_utc", super::query::ts_val(keep))
                .value("active_single_device_key", Option::<String>::None)
                .cond_where(condition)
                .to_owned();
            connection.execute(&query).await
        };
        Ok(result.map_err(unavailable)?.rows_affected())
    }

    pub(super) async fn prune_records(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        let query = Query::select()
            .from(self.tables.records_iden())
            .columns(["id", "account"])
            .cond_where(self.scope())
            .and_where(Expr::col("expires_at").lte(now))
            .order_by("expires_at", Order::Asc)
            .limit(limit.min(MAX_RUN_ROWS) as u64)
            .to_owned();
        let rows = self.database.query_all(&query).await.map_err(unavailable)?;
        let mut ids = Vec::with_capacity(rows.len());
        let mut accounts = BTreeSet::new();
        for row in rows {
            ids.push(row.try_get::<String>("", "id").map_err(unavailable)?);
            accounts.insert(row.try_get::<String>("", "account").map_err(unavailable)?);
        }
        if ids.is_empty() {
            return Ok(0);
        }
        let transaction = self.begin().await?;
        // 登录与撤销先锁账户行再经账户索引改会话；清理按账户排序先锁同一批账户行，按主键删除才不会与之形成相反的加锁顺序。
        let query = Query::select()
            .from(self.tables.subjects_iden())
            .column("account")
            .cond_where(self.scope())
            .and_where(Expr::col("account").is_in(accounts))
            .order_by("account", Order::Asc)
            .lock(LockType::Update)
            .to_owned();
        transaction.query_all(&query).await.map_err(unavailable)?;
        let query = Query::delete()
            .from_table(self.tables.records_iden())
            .cond_where(self.scope())
            .cond_where(active(now).not())
            .and_where(Expr::col("expires_at").lte(now))
            .and_where(Expr::col("id").is_in(ids))
            .to_owned();
        let deleted = transaction
            .execute(&query)
            .await
            .map_err(unavailable)?
            .rows_affected();
        transaction.commit().await.map_err(unavailable)?;
        Ok(deleted)
    }
}
