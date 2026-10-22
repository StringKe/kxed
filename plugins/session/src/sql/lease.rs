use super::{unavailable, SqlSessionStore};
use crate::SessionKey;
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::time::Duration;
use time::OffsetDateTime;
use tower_sessions::session_store;

pub(super) const LEASE_TABLE: &str = "kxed_session_leases";

/// 应用时钟的 Unix 毫秒；租约与 record 一样按应用时钟判定到期。
pub(super) fn now_unix_ms() -> i64 {
    i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
}

impl SqlSessionStore {
    /// 先删掉这个 key 上已到期的租约，再按主键冲突插入；两条语句之间别人插入时插入落空，按已被占用返回。
    pub(super) async fn insert_lease(
        &self,
        key: SessionKey,
        owner: u128,
        lease_duration: Duration,
    ) -> session_store::Result<bool> {
        let now = now_unix_ms();
        let expired = Query::delete()
            .from_table(LEASE_TABLE)
            .and_where(Expr::col("id").eq(key.to_string()))
            .and_where(Expr::col("expires_unix_ms").lte(now))
            .to_owned();
        self.database.execute(&expired).await.map_err(unavailable)?;
        let lease_ms = i64::try_from(lease_duration.as_millis()).unwrap_or(i64::MAX);
        let values = [
            key.to_string().into(),
            owner_text(owner).into(),
            now.saturating_add(lease_ms).into(),
        ];
        let result = if self.backend() == DbBackend::MySql {
            let statement = Statement::from_sql_and_values(DbBackend::MySql, "INSERT IGNORE INTO kxed_session_leases (id, owner, expires_unix_ms) VALUES (?, ?, ?)", values);
            self.database.execute_raw(statement).await
        } else {
            let insert = Query::insert()
                .into_table(LEASE_TABLE)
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
            .from_table(LEASE_TABLE)
            .and_where(Expr::col("id").eq(key.to_string()))
            .and_where(Expr::col("owner").eq(owner_text(owner)))
            .to_owned();
        self.database.execute(&delete).await.map_err(unavailable)?;
        Ok(())
    }
}

fn owner_text(owner: u128) -> String {
    format!("{owner:032x}")
}
