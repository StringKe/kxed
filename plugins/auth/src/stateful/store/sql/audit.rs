use super::{unavailable, AuthError, SqlAuthStore, TABLE};
use crate::AuthAudit;
use kxed_core::audit::{now_expr, ActorIdValue, SqlDialect, Stamp};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;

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
                SqlDialect::MySql | SqlDialect::Sqlite => Expr::val(id.as_bytes().to_vec()),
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

    /// 撤销命中的未删除记录：保留期为 0 时直接删除，否则软删除并把清理时刻提前到保留期结束。
    pub(super) async fn retire(
        &self,
        connection: &impl ConnectionTrait,
        condition: Cond,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        let condition = condition.add(Expr::col("deleted_at").is_null());
        let result = if audit.retention_seconds == 0 {
            let query = Query::delete()
                .from_table(TABLE)
                .cond_where(condition)
                .to_owned();
            connection.execute(&query).await
        } else {
            let keep = audit
                .now
                .saturating_add(i64::try_from(audit.retention_seconds).unwrap_or(i64::MAX));
            let id = self.actor_id(&audit.by.id);
            let kind = audit.by.actor_type.to_string();
            let query = Query::update()
                .table(TABLE)
                .value("updated_at", self.now())
                .value("updated_by_id", id.clone())
                .value("updated_by_type", kind.clone())
                .value("deleted_at", self.now())
                .value("deleted_by_id", id)
                .value("deleted_by_type", kind)
                .value(
                    "expires_at",
                    Expr::case(Expr::col("expires_at").gt(keep), keep)
                        .finally(Expr::col("expires_at")),
                )
                .cond_where(condition)
                .to_owned();
            connection.execute(&query).await
        };
        Ok(result.map_err(unavailable)?.rows_affected())
    }
}
