use super::{unavailable, SqlAuthStore, SUBJECTS};
use crate::AuthError;
use kxed_core::audit::AUDIT_COLUMNS;
use sea_orm::sea_query::Query;
use sea_orm::{ConnAcquireErr, ConnectionTrait, DatabaseConnection, DbErr};

impl SqlAuthStore {
    /// 业务池在一半期限内给不出连接时改由探测连接复查：池被负载占满不算存储故障，存储本身无应答仍失败。
    /// 借出的池内连接已被对端断开时同样复查，但这不是池被占满，不计 pool_exhausted。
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
            Some(Err(error)) if stale(&error) => {
                return self.check(probe).await.map_err(unavailable);
            }
            Some(result) => return result.map_err(unavailable),
        }
        self.check(probe).await.map_err(unavailable)?;
        crate::stateful::store::exhausted::record();
        Ok(())
    }

    #[cfg(all(test, feature = "storage-sqlite"))]
    pub(crate) fn rechecks_connection_failure(error: &DbErr) -> bool {
        stale(error)
    }

    #[cfg(all(test, any(feature = "storage-postgres", feature = "storage-mysql")))]
    pub(crate) fn probe_connection(&self) -> Option<&DatabaseConnection> {
        self.probe.as_ref()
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

/// 与 SeaORM plugin 的探测复查同一口径（含 PG `57P01` 等服务端断开的错误码）；取连接超时与池已关闭不属于单条连接。
fn stale(error: &DbErr) -> bool {
    let cause = kxed_plugin_seaorm::ErrorCause::of(error);
    cause.connection && !matches!(cause.kind, "pool_timeout" | "pool_closed")
}

/// 探测连接归 `SqlAuthStore` 所有：只沿用业务池的驱动级连接选项，不带池级钩子（如 PG 的 `schema_search_path`），单连接、首次复查时才建连。
pub(super) fn probe_pool(database: &DatabaseConnection) -> Option<DatabaseConnection> {
    match &database.inner {
        #[cfg(feature = "storage-sqlite")]
        sea_orm::DatabaseConnectionType::SqlxSqlitePoolConnection(_) => {
            Some(sea_orm::SqlxSqliteConnector::from_sqlx_sqlite_pool(single(
                database.get_sqlite_connection_pool(),
                ping,
            )))
        }
        #[cfg(feature = "storage-postgres")]
        sea_orm::DatabaseConnectionType::SqlxPostgresPoolConnection(_) => {
            Some(sea_orm::SqlxPostgresConnector::from_sqlx_postgres_pool(
                single(database.get_postgres_connection_pool(), ping),
            ))
        }
        #[cfg(feature = "storage-mysql")]
        sea_orm::DatabaseConnectionType::SqlxMySqlPoolConnection(_) => {
            Some(sea_orm::SqlxMySqlConnector::from_sqlx_mysql_pool(single(
                database.get_mysql_connection_pool(),
                replies_in_sync,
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
type Checked<'c> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<(), sea_orm::SqlxError>> + Send + 'c>,
>;

#[cfg(any(
    feature = "storage-sqlite",
    feature = "storage-postgres",
    feature = "storage-mysql"
))]
type ReleaseCheck<C> = for<'c> fn(&'c mut C) -> Checked<'c>;

#[cfg(any(feature = "storage-sqlite", feature = "storage-postgres"))]
fn ping<C: sea_orm::sqlx::Connection>(connection: &mut C) -> Checked<'_> {
    Box::pin(connection.ping())
}

/// SQLx 的 ping 与预处理被取消时不登记待读的回包，之后每条语句读到上一条的回复，只 ping 会读到错位的 OK 而放行；
/// 回读本次的序号对得上才算回包没有错位。
#[cfg(feature = "storage-mysql")]
fn replies_in_sync(connection: &mut sea_orm::sqlx::MySqlConnection) -> Checked<'_> {
    use sea_orm::sqlx::Row;
    use std::sync::atomic::{AtomicI64, Ordering};
    static SEQUENCE: AtomicI64 = AtomicI64::new(1);
    Box::pin(async move {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let check = format!("SELECT CAST({sequence} AS SIGNED)");
        let row = sea_orm::sqlx::raw_sql(sea_orm::sqlx::AssertSqlSafe(check))
            .fetch_one(connection)
            .await?;
        if row.try_get::<i64, _>(0)? != sequence {
            return Err(sea_orm::SqlxError::Protocol(
                "connection replies are out of sync".to_owned(),
            ));
        }
        Ok(())
    })
}

#[cfg(any(
    feature = "storage-sqlite",
    feature = "storage-postgres",
    feature = "storage-mysql"
))]
fn single<DB: sea_orm::sqlx::Database>(
    pool: &sea_orm::sqlx::Pool<DB>,
    check: ReleaseCheck<DB::Connection>,
) -> sea_orm::sqlx::Pool<DB> {
    sea_orm::sqlx::pool::PoolOptions::new()
        .max_connections(1)
        .after_release(move |connection: &mut DB::Connection, _| {
            Box::pin(async move {
                match tokio::time::timeout(PROBE_RELEASE, check(connection)).await {
                    Ok(checked) => checked.map(|()| true),
                    Err(_) => Err(sea_orm::SqlxError::Io(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "probe connection release check timed out",
                    ))),
                }
            })
        })
        .connect_lazy_with((*pool.connect_options()).clone())
}

/// SQLx 归还连接时还有一次无期限的 ping，被期限打断的复查会让它占住唯一连接；先在期限内确认应答，超时返回错误让 SQLx 硬关闭。
/// 期限取最小 `operation_timeout`（1 秒）的一半，任何配置下都不超过本次期限的一半。
#[cfg(any(
    feature = "storage-sqlite",
    feature = "storage-postgres",
    feature = "storage-mysql"
))]
const PROBE_RELEASE: std::time::Duration = std::time::Duration::from_millis(500);
