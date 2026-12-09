use super::{duration_ms, now_unix_ms, unavailable, SqlCacheStore};
use crate::cache::CacheError;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::time::Duration;

impl SqlCacheStore {
    /// 先清理该键上已到期的锁记录再按主键冲突插入；并发竞争下仅一方影响行数为 1。
    pub(crate) async fn lock(
        &self,
        key: &str,
        owner: &str,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        let now = now_unix_ms();
        let storage_key = self.storage_key(key);
        let locks_table = &self.tables().locks;
        let expired = Query::delete()
            .from_table(Alias::new(locks_table))
            .and_where(Expr::col(Alias::new("key")).eq(storage_key.clone()))
            .and_where(Expr::col(Alias::new("expires_at")).lte(now))
            .to_owned();
        self.database()
            .execute(&expired)
            .await
            .map_err(unavailable)?;

        let expires_at = now.saturating_add(duration_ms(ttl));
        let result = if self.backend() == DbBackend::MySql {
            let statement = Statement::from_sql_and_values(
                DbBackend::MySql,
                format!(
                    "INSERT IGNORE INTO {locks_table} (`key`, owner, expires_at) VALUES (?, ?, ?)"
                ),
                [storage_key.into(), owner.into(), expires_at.into()],
            );
            self.database().execute_raw(statement).await
        } else {
            let insert = Query::insert()
                .into_table(Alias::new(locks_table))
                .columns([
                    Alias::new("key"),
                    Alias::new("owner"),
                    Alias::new("expires_at"),
                ])
                .values_panic([storage_key.into(), owner.into(), expires_at.into()])
                .on_conflict(
                    OnConflict::column(Alias::new("key"))
                        .do_nothing()
                        .to_owned(),
                )
                .to_owned();
            self.database().execute(&insert).await
        };
        Ok(result.map_err(unavailable)?.rows_affected() == 1)
    }

    pub(crate) async fn renew(
        &self,
        key: &str,
        owner: &str,
        ttl: Duration,
    ) -> Result<bool, CacheError> {
        let now = now_unix_ms();
        let expires_at = now.saturating_add(duration_ms(ttl));
        let update = Query::update()
            .table(Alias::new(&self.tables().locks))
            .value(Alias::new("expires_at"), expires_at)
            .and_where(Expr::col(Alias::new("key")).eq(self.storage_key(key)))
            .and_where(Expr::col(Alias::new("owner")).eq(owner))
            .and_where(Expr::col(Alias::new("expires_at")).gt(now))
            .to_owned();
        let result = self
            .database()
            .execute(&update)
            .await
            .map_err(unavailable)?;
        Ok(result.rows_affected() > 0)
    }

    pub(crate) async fn unlock(&self, key: &str, owner: &str) -> Result<bool, CacheError> {
        let delete = Query::delete()
            .from_table(Alias::new(&self.tables().locks))
            .and_where(Expr::col(Alias::new("key")).eq(self.storage_key(key)))
            .and_where(Expr::col(Alias::new("owner")).eq(owner))
            .to_owned();
        let result = self
            .database()
            .execute(&delete)
            .await
            .map_err(unavailable)?;
        Ok(result.rows_affected() > 0)
    }
}
