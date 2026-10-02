use super::{unavailable, SqlAuthStore, SUBJECTS};
use crate::AuthError;
use kxed_core::audit::AUDIT_COLUMNS;
use sea_orm::sea_query::Query;
use sea_orm::{ConnAcquireErr, ConnectionTrait, DatabaseConnection, DbErr};

impl SqlAuthStore {
    /// 业务池在一半期限内给不出连接时改由探测连接复查：池被负载占满不算存储故障，存储本身无应答仍失败。
    pub(super) async fn check_health(&self) -> Result<(), AuthError> {
        let Some(probe) = &self.probe else {
            return self.check(&self.database).await.map_err(unavailable);
        };
        let business = self.check(&self.database);
        let outcome = match crate::stateful::store::timed::remaining() {
            Some(remaining) => tokio::time::timeout(remaining / 2, business).await.ok(),
            None => Some(business.await),
        };
        match outcome {
            None | Some(Err(DbErr::ConnectionAcquire(ConnAcquireErr::Timeout))) => {}
            Some(result) => return result.map_err(unavailable),
        }
        self.check(probe).await.map_err(unavailable)?;
        crate::stateful::store::exhausted::record();
        Ok(())
    }

    async fn check(&self, database: &DatabaseConnection) -> Result<(), DbErr> {
        let query = self.select().columns(AUDIT_COLUMNS).limit(1).to_owned();
        // 只核对列类型、不解析 body：单条坏记录由读到它的认证报 store_corrupt，不让整个存储判为不可用。
        if let Some(row) = database.query_one(&query).await? {
            row.try_get::<String>("", "id")?;
            row.try_get::<String>("", "body")?;
            row.try_get::<i64>("", "last_seen_at")?;
            row.try_get::<Option<String>>("", "cookie_id")?;
        }
        let query = Query::select()
            .from(SUBJECTS)
            .column("account")
            .columns(AUDIT_COLUMNS)
            .cond_where(self.scope())
            .limit(1)
            .to_owned();
        database.query_one(&query).await?;
        Ok(())
    }
}

/// 探测连接归 `SqlAuthStore` 所有：沿用业务池的连接选项，单连接、首次复查时才建连。
pub(super) fn probe_pool(database: &DatabaseConnection) -> Option<DatabaseConnection> {
    match &database.inner {
        #[cfg(feature = "storage-sqlite")]
        sea_orm::DatabaseConnectionType::SqlxSqlitePoolConnection(_) => {
            Some(sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(single(
                database.get_sqlite_connection_pool(),
            )))
        }
        #[cfg(feature = "storage-postgres")]
        sea_orm::DatabaseConnectionType::SqlxPostgresPoolConnection(_) => {
            Some(sea_orm::SqlxPostgresConnector::from_sqlx_postgres_pool(
                single(database.get_postgres_connection_pool()),
            ))
        }
        #[cfg(feature = "storage-mysql")]
        sea_orm::DatabaseConnectionType::SqlxMySqlPoolConnection(_) => {
            Some(sea_orm::SqlxMySqlConnector::from_sqlx_mysql_pool(single(
                database.get_mysql_connection_pool(),
            )))
        }
        _ => None,
    }
}

#[cfg(any(
    feature = "storage-sqlite",
    feature = "storage-postgres",
    feature = "storage-mysql"
))]
fn single<DB: sea_orm::sqlx::Database>(pool: &sea_orm::sqlx::Pool<DB>) -> sea_orm::sqlx::Pool<DB> {
    sea_orm::sqlx::pool::PoolOptions::new()
        .max_connections(1)
        .connect_lazy_with((*pool.connect_options()).clone())
}
