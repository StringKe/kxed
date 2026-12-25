use super::{SqlSessionStore, unavailable};
use crate::session::SessionKey;
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::time::Duration;
use time::OffsetDateTime;
use tower_sessions_core::session_store;

pub(super) fn now_unix_ms() -> i64 {
    i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
}

impl SqlSessionStore {
    /// 先清理该键上已到期的租约再按主键冲突插入；并发竞争下仅一方影响行数为 1。
    pub(super) async fn insert_lease(
        &self,
        key: SessionKey,
        owner: u128,
        lease_duration: Duration,
    ) -> session_store::Result<bool> {
        let now = now_unix_ms();
        let storage_id = self.storage_id(key);
        let expired = Query::delete()
            .from_table(self.tables.leases.clone())
            .and_where(Expr::col("id").eq(storage_id.clone()))
            .and_where(Expr::col("expires_unix_ms").lte(now))
            .to_owned();
        self.database.execute(&expired).await.map_err(unavailable)?;
        let lease_ms = i64::try_from(lease_duration.as_millis()).unwrap_or(i64::MAX);
        let values = [
            storage_id.into(),
            owner_text(owner).into(),
            now.saturating_add(lease_ms).into(),
        ];
        let result = if self.backend() == DbBackend::MySql {
            let sql = format!(
                "INSERT IGNORE INTO {} (id, owner, expires_unix_ms) VALUES (?, ?, ?)",
                self.tables.leases
            );
            let statement = Statement::from_sql_and_values(DbBackend::MySql, sql, values);
            self.database.execute_raw(statement).await
        } else {
            let insert = Query::insert()
                .into_table(self.tables.leases.clone())
                .columns(["id", "owner", "expires_unix_ms"])
                .values_panic(values.map(Expr::val))
                .on_conflict(OnConflict::column("id").do_nothing().to_owned())
                .to_owned();
            self.database.execute(&insert).await
        };
        Ok(result.map_err(unavailable)?.rows_affected() == 1)
    }

    pub(super) async fn delete_lease(
        &self,
        key: SessionKey,
        owner: u128,
    ) -> session_store::Result<()> {
        let delete = Query::delete()
            .from_table(self.tables.leases.clone())
            .and_where(Expr::col("id").eq(self.storage_id(key)))
            .and_where(Expr::col("owner").eq(owner_text(owner)))
            .to_owned();
        self.database.execute(&delete).await.map_err(unavailable)?;
        Ok(())
    }
}

fn owner_text(owner: u128) -> String {
    format!("{owner:032x}")
}
