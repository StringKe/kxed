use super::sql::{begin, failed};
use super::tables::SearchSyncTables;
use crate::outbox::sql::inline_indexes;
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::seaorm::SqlDialect;
use crate::search::SearchError;

/// 建立默认表名的 outbox、dead letter 与导入进度三张表，可重复执行。
pub async fn migrate(db: &DatabaseConnection) -> Result<(), SearchError> {
    migrate_tables(db, &SearchSyncTables::default()).await
}

/// 建立指定 [`SearchSyncTables`] 的 outbox、dead letter 与导入进度三张表，可重复执行。
/// 目录里已有完整结构时不执行 DDL；PostgreSQL 用带 `lock_timeout` 的事务与 advisory lock 串行化多进程同时迁移。
pub async fn migrate_tables(
    db: &DatabaseConnection,
    tables: &SearchSyncTables,
) -> Result<(), SearchError> {
    tables.validate()?;
    if current(db, tables).await? {
        return Ok(());
    }
    let dialect = crate::seaorm::dialect(db)
        .await
        .map_err(failed("search sync dialect detection"))?;
    if dialect == SqlDialect::Postgres {
        let transaction = begin(db).await?;
        let lock_name = format!("search_sync:{}", tables.outbox);
        crate::seaorm::lock_for_ddl_named(&transaction, &lock_name)
            .await
            .map_err(failed("search sync migration lock"))?;
        create(&transaction, dialect, tables).await?;
        transaction
            .commit()
            .await
            .map_err(failed("search sync migration"))
    } else {
        create(db, dialect, tables).await
    }
}

async fn create(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &SearchSyncTables,
) -> Result<(), SearchError> {
    for statement in create_statements(dialect, tables) {
        db.execute_unprepared(&statement)
            .await
            .map_err(failed("search sync migration"))?;
    }
    Ok(())
}

pub(super) fn create_statements(dialect: SqlDialect, tables: &SearchSyncTables) -> Vec<String> {
    let (id, options) = (dialect.snowflake_pk(), dialect.table_options());
    let mysql = dialect.is_mysql_family();
    let outbox_claim = tables.outbox_claim_index();
    let outbox_key = tables.outbox_key_index();
    let outbox_owner = tables.outbox_owner_index();
    let dead_letter_idx = tables.dead_letter_index_name();
    let outbox_indexes = [
        (outbox_claim.as_str(), "id, lease_until"),
        (outbox_key.as_str(), "index_name, item_key, id"),
        (outbox_owner.as_str(), "lease_owner"),
    ];
    let dead_letter_indexes = [(dead_letter_idx.as_str(), "index_name, id")];
    let outbox = &tables.outbox;
    let dead_letter = &tables.dead_letter;
    let progress = &tables.progress;

    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {outbox} ({id}, index_name VARCHAR(128) NOT NULL, \
             item_key VARCHAR(255) NOT NULL, created_at BIGINT NOT NULL, \
             lease_owner VARCHAR(96) NULL, lease_until BIGINT NOT NULL DEFAULT 0, \
             attempts INT NOT NULL DEFAULT 0, last_error VARCHAR(512) NULL{}){options}",
            inline_indexes(dialect, &outbox_indexes)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {dead_letter} ({id}, index_name VARCHAR(128) NOT NULL, \
             item_key VARCHAR(255) NOT NULL, seq BIGINT NOT NULL, reason VARCHAR(512) NOT NULL, \
             attempts INT NOT NULL, failed_at BIGINT NOT NULL{}){options}",
            inline_indexes(dialect, &dead_letter_indexes)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {progress} (target_index VARCHAR(160) NOT NULL PRIMARY KEY, \
             index_name VARCHAR(128) NOT NULL, last_key VARCHAR(255) NULL, \
             started_seq BIGINT NOT NULL, rows_done BIGINT NOT NULL, state VARCHAR(16) NOT NULL, \
             updated_at BIGINT NOT NULL, previous_index VARCHAR(160) NULL){options}"
        ),
    ];
    if !mysql {
        let separate = outbox_indexes
            .iter()
            .map(|index| (outbox.as_str(), *index))
            .chain(
                dead_letter_indexes
                    .iter()
                    .map(|index| (dead_letter.as_str(), *index)),
            );
        for (table, (name, columns)) in separate {
            statements.push(format!(
                "CREATE INDEX IF NOT EXISTS {name} ON {table} ({columns})"
            ));
        }
    }
    statements
}

async fn current(db: &DatabaseConnection, tables: &SearchSyncTables) -> Result<bool, SearchError> {
    let outbox = &tables.outbox;
    let dead_letter = &tables.dead_letter;
    let progress = &tables.progress;
    let probes = [
        format!(
            "SELECT id, index_name, item_key, created_at, lease_owner, lease_until, attempts, \
             last_error FROM {outbox} WHERE 1 = 0"
        ),
        format!(
            "SELECT id, index_name, item_key, seq, reason, attempts, failed_at \
             FROM {dead_letter} WHERE 1 = 0"
        ),
        format!(
            "SELECT target_index, index_name, last_key, started_seq, rows_done, state, updated_at, \
             previous_index FROM {progress} WHERE 1 = 0"
        ),
    ];
    let index_names = [
        tables.outbox_claim_index(),
        tables.outbox_key_index(),
        tables.outbox_owner_index(),
        tables.dead_letter_index_name(),
    ];
    let indexes: Vec<&str> = index_names.iter().map(String::as_str).collect();
    crate::seaorm::schema_current(db, &probes, &indexes)
        .await
        .map_err(failed("search sync migration check"))
}

#[cfg(test)]
mod tests {
    use super::create_statements;
    use crate::seaorm::SqlDialect;
    use crate::search::sync::tables::SearchSyncTables;

    #[test]
    fn search_sync_ddl_inlines_indexes_on_mysql_and_tidb_without_auto_id_cache() {
        let tables = SearchSyncTables::default();
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let statements = create_statements(dialect, &tables);
            assert_eq!(statements.len(), 3, "{dialect:?}");
            assert!(
                !statements[0].contains("AUTO_ID_CACHE"),
                "{:?}",
                statements[0]
            );
            assert!(statements[0].contains("INDEX kxed_search_outbox_claim"));
            assert!(statements[1].contains("INDEX kxed_search_dead_letter_index"));
            assert!(statements[2].contains("previous_index VARCHAR(160) NULL"));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect, &tables);
            assert_eq!(statements.len(), 7, "{dialect:?}");
            assert!(
                statements[3].starts_with("CREATE INDEX IF NOT EXISTS kxed_search_outbox_claim")
            );
        }
        let custom = SearchSyncTables::with_prefix("app").unwrap();
        let statements = create_statements(SqlDialect::Postgres, &custom);
        assert!(statements[0].contains("CREATE TABLE IF NOT EXISTS app_search_outbox"));
        assert!(statements[1].contains("CREATE TABLE IF NOT EXISTS app_search_dead_letter"));
        assert!(statements[2].contains("CREATE TABLE IF NOT EXISTS app_search_import_progress"));
        assert!(statements[3].contains("app_search_outbox_claim ON app_search_outbox"));
    }
}
