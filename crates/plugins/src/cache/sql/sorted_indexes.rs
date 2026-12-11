use crate::cache::CacheTables;
use crate::seaorm::{dialect, SqlDialect};
use sea_orm::{ConnectionTrait, DbErr, Statement};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

pub(super) struct CacheSortedSetsIndexesMigration {
    pub(super) tables: CacheTables,
}

impl MigrationName for CacheSortedSetsIndexesMigration {
    fn name(&self) -> &str {
        "m20261211_000001_kxed_cache_sorted_sets_indexes"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for CacheSortedSetsIndexesMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_sorted_sets_indexes(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        revert_sorted_sets_indexes(db, sql_dialect, &self.tables).await
    }
}

/// 幂等升级 `sorted_sets` 索引：重建 `(set_key, score DESC, member ASC)` 并补齐 `(set_key, expires_at)`。
pub(super) async fn ensure_sorted_sets_indexes(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &CacheTables,
) -> Result<(), DbErr> {
    let sorted_table = &tables.sorted_sets;
    let rank_index = tables.sorted_rank_index();
    let expiry_index = tables.sorted_expiry_index();

    if sql_dialect.is_mysql_family() {
        match mysql_score_collation(connection, sorted_table, &rank_index).await? {
            Some(collation) if collation.eq_ignore_ascii_case("D") => {}
            Some(_) => {
                connection
                    .execute_unprepared(&format!("DROP INDEX {rank_index} ON {sorted_table}"))
                    .await?;
                exec_mysql_create_index(
                    connection,
                    &format!(
                        "CREATE INDEX {rank_index} ON {sorted_table} (set_key, score DESC, member ASC)"
                    ),
                )
                .await?;
            }
            None => {
                exec_mysql_create_index(
                    connection,
                    &format!(
                        "CREATE INDEX {rank_index} ON {sorted_table} (set_key, score DESC, member ASC)"
                    ),
                )
                .await?;
            }
        }
        if !mysql_index_exists(connection, sorted_table, &expiry_index).await? {
            exec_mysql_create_index(
                connection,
                &format!("CREATE INDEX {expiry_index} ON {sorted_table} (set_key, expires_at)"),
            )
            .await?;
        }
        return Ok(());
    }

    connection
        .execute_unprepared(&format!("DROP INDEX IF EXISTS {rank_index}"))
        .await?;
    connection
        .execute_unprepared(&format!(
            "CREATE INDEX IF NOT EXISTS {rank_index} ON {sorted_table} (set_key, score DESC, member ASC)"
        ))
        .await?;
    connection
        .execute_unprepared(&format!(
            "CREATE INDEX IF NOT EXISTS {expiry_index} ON {sorted_table} (set_key, expires_at)"
        ))
        .await?;
    Ok(())
}

async fn revert_sorted_sets_indexes(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &CacheTables,
) -> Result<(), DbErr> {
    let sorted_table = &tables.sorted_sets;
    let rank_index = tables.sorted_rank_index();
    let expiry_index = tables.sorted_expiry_index();

    if sql_dialect.is_mysql_family() {
        if mysql_index_exists(connection, sorted_table, &expiry_index).await? {
            connection
                .execute_unprepared(&format!("DROP INDEX {expiry_index} ON {sorted_table}"))
                .await?;
        }
        if mysql_index_exists(connection, sorted_table, &rank_index).await? {
            connection
                .execute_unprepared(&format!("DROP INDEX {rank_index} ON {sorted_table}"))
                .await?;
        }
        exec_mysql_create_index(
            connection,
            &format!("CREATE INDEX {rank_index} ON {sorted_table} (set_key, score, member)"),
        )
        .await?;
        return Ok(());
    }

    connection
        .execute_unprepared(&format!("DROP INDEX IF EXISTS {expiry_index}"))
        .await?;
    connection
        .execute_unprepared(&format!("DROP INDEX IF EXISTS {rank_index}"))
        .await?;
    connection
        .execute_unprepared(&format!(
            "CREATE INDEX IF NOT EXISTS {rank_index} ON {sorted_table} (set_key, score, member)"
        ))
        .await?;
    Ok(())
}

async fn mysql_index_exists(
    connection: &impl ConnectionTrait,
    table_name: &str,
    index_name: &str,
) -> Result<bool, DbErr> {
    let sql = format!(
        "SELECT CAST(COUNT(*) AS SIGNED) FROM information_schema.statistics \
         WHERE table_schema = DATABASE() AND table_name = '{table_name}' AND index_name = '{index_name}'"
    );
    let stmt = Statement::from_string(connection.get_database_backend(), sql);
    let count = connection
        .query_one_raw(stmt)
        .await?
        .and_then(|row| row.try_get_by_index::<i64>(0).ok())
        .unwrap_or(0);
    Ok(count > 0)
}

async fn mysql_score_collation(
    connection: &impl ConnectionTrait,
    table_name: &str,
    index_name: &str,
) -> Result<Option<String>, DbErr> {
    let sql = format!(
        "SELECT CAST(COLLATION AS CHAR) FROM information_schema.statistics \
         WHERE table_schema = DATABASE() AND table_name = '{table_name}' \
         AND index_name = '{index_name}' AND column_name = 'score' LIMIT 1"
    );
    let stmt = Statement::from_string(connection.get_database_backend(), sql);
    let row = connection.query_one_raw(stmt).await?;
    Ok(row.and_then(|row| row.try_get_by_index::<Option<String>>(0).ok().flatten()))
}

async fn exec_mysql_create_index(
    connection: &impl ConnectionTrait,
    sql: &str,
) -> Result<(), DbErr> {
    if let Err(error) = connection.execute_unprepared(sql).await {
        let text = error.to_string().to_ascii_lowercase();
        if text.contains("duplicate key name") || text.contains("1061") {
            return Ok(());
        }
        return Err(error);
    }
    Ok(())
}
