use crate::storage::sql::driver::Driver;
use crate::storage::TaskStoreError;
use kxed_core::audit::ActorIdKind;
use sea_orm::DatabaseConnection;

/// PostgreSQL 在事务外用 `CONCURRENTLY` 给已有表补建索引：建索引期间不挡写入；这条会话把客户端断开检查关掉，调用方到期放弃后服务端仍把索引建完并生效。
/// 返回 `false` 时没有处理，由迁移事务补建。
#[cfg(feature = "storage-postgres")]
pub(super) async fn add(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<bool, TaskStoreError> {
    use sea_orm::sqlx::Connection;
    use sea_orm::DatabaseConnectionType;
    if !driver.concurrent_indexes()
        || !matches!(
            database.inner,
            DatabaseConnectionType::SqlxPostgresPoolConnection(_)
        )
    {
        return Ok(false);
    }
    // 会话设置与会话级锁只留在这条连接上，用完关闭，不回到连接池。
    let mut session = database
        .get_postgres_connection_pool()
        .acquire()
        .await
        .map_err(crate::storage::backend::unavailable)?
        .detach();
    let built = build(&mut session, database, driver, kind).await;
    let closed = session
        .close()
        .await
        .map_err(crate::storage::backend::unavailable);
    built.and(closed).map(|()| true)
}

#[cfg(not(feature = "storage-postgres"))]
pub(super) async fn add(
    _: &DatabaseConnection,
    _: &dyn Driver,
    _: ActorIdKind,
) -> Result<bool, TaskStoreError> {
    Ok(false)
}

#[cfg(feature = "storage-postgres")]
async fn build(
    session: &mut sea_orm::sqlx::PgConnection,
    database: &DatabaseConnection,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<(), TaskStoreError> {
    use crate::storage::sql::driver::{create_index, pgsql};
    use sea_orm::sqlx::{raw_sql, AssertSqlSafe, Row};
    let unavailable = |error: sea_orm::sqlx::Error| crate::storage::backend::unavailable(error);
    // 非 0 的 client_connection_check_interval 会在客户端断开后中止语句；PostgreSQL 14 以下没有这个参数，查询无行。
    raw_sql("SET statement_timeout = 0; SET lock_timeout = 0; SELECT set_config(name, '0', false) FROM pg_settings WHERE name = 'client_connection_check_interval'")
        .execute(&mut *session)
        .await
        .map_err(unavailable)?;
    // 排队等锁的语句带着快照，CONCURRENTLY 要等这些快照结束，两边会互等；所以只试取，取不到隔一会儿再试。
    while !raw_sql(pgsql::SESSION_MIGRATION_LOCK)
        .fetch_one(&mut *session)
        .await
        .and_then(|row| row.try_get::<bool, _>(0))
        .map_err(unavailable)?
    {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    for index in super::catalog::inspect(database, driver, kind)
        .await?
        .indexes
    {
        // 上一次 CONCURRENTLY 被中断会留下同名的 INVALID 索引，IF NOT EXISTS 会跳过它，必须先删掉。
        let invalid = format!(
            "SELECT 1 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_index i ON i.indexrelid = c.oid WHERE pg_catalog.pg_table_is_visible(c.oid) AND c.relname = '{}' AND NOT i.indisvalid",
            index.name
        );
        if exists(database, invalid).await? {
            // 别处正在构建的索引同样是 INVALID，删掉会白费那次构建；不删，启动返回 Unavailable。
            let building = format!(
                "SELECT 1 FROM pg_catalog.pg_stat_progress_create_index p JOIN pg_catalog.pg_class c ON c.oid = p.relid WHERE pg_catalog.pg_table_is_visible(c.oid) AND c.relname = '{}'",
                super::super::TABLE
            );
            if exists(database, building).await? {
                return Err(crate::storage::backend::unavailable(format!(
                    "another session is building an index on {}",
                    super::super::TABLE
                )));
            }
            let statement = format!("DROP INDEX CONCURRENTLY IF EXISTS {}", index.name);
            raw_sql(AssertSqlSafe(statement))
                .execute(&mut *session)
                .await
                .map_err(unavailable)?;
        }
        raw_sql(AssertSqlSafe(create_index(
            super::super::TABLE,
            index,
            true,
        )))
        .execute(&mut *session)
        .await
        .map_err(unavailable)?;
    }
    raw_sql(pgsql::SESSION_MIGRATION_UNLOCK)
        .execute(&mut *session)
        .await
        .map(drop)
        .map_err(unavailable)
}

#[cfg(feature = "storage-postgres")]
async fn exists(database: &DatabaseConnection, query: String) -> Result<bool, TaskStoreError> {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let statement = Statement::from_string(
        DbBackend::Postgres,
        format!("SELECT EXISTS ({query}) AS found"),
    );
    database
        .query_one_raw(statement)
        .await
        .map_err(crate::storage::backend::unavailable)?
        .map(|row| row.try_get::<bool>("", "found"))
        .transpose()
        .map(|found| found.unwrap_or(false))
        .map_err(crate::storage::backend::unavailable)
}
