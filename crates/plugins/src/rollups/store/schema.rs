use super::tables::RollupTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::SqlDialect;

pub(super) fn migrations(tables: RollupTables) -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(RollupLedgerTables { tables })]
}

struct RollupLedgerTables {
    tables: RollupTables,
}

impl MigrationName for RollupLedgerTables {
    fn name(&self) -> &str {
        "m20261129_000001_kxed_rollups_ledger_tables"
    }
}

#[async_trait]
impl MigrationTrait for RollupLedgerTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        for statement in create_statements(dialect, &self.tables) {
            db.execute_unprepared(&statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for table in [&self.tables.marks, &self.tables.windows] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

pub(super) fn create_statements(dialect: SqlDialect, tables: &RollupTables) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id_col, options) = crate::seaorm::sql::snowflake_pk(dialect);
    let windows_table = &tables.windows;
    let marks_table = &tables.marks;
    let idx_rollup_created = tables.marks_rollup_created_index();
    let idx_created = tables.marks_created_index();
    let inline_marks = if mysql {
        format!(
            ", INDEX {idx_rollup_created} (rollup, created_at), INDEX {idx_created} (created_at)"
        )
    } else {
        String::new()
    };
    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {windows_table} (\
             rollup VARCHAR(128) NOT NULL PRIMARY KEY, \
             version INTEGER NOT NULL DEFAULT 1, \
             published_at BIGINT NULL, \
             schema_changed_at BIGINT NULL, \
             rescanned_on VARCHAR(10) NULL, \
             rebuild_from VARCHAR(10) NULL, \
             rebuild_next VARCHAR(10) NULL, \
             rebuild_after BIGINT NULL, \
             rescan_from VARCHAR(10) NULL, \
             rescan_next VARCHAR(10) NULL, \
             crash_count INTEGER NOT NULL DEFAULT 0, \
             crash_day VARCHAR(10) NULL, \
             paused_until BIGINT NULL, \
             updated_at BIGINT NOT NULL\
             ){options}"
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {marks_table} (\
             {id_col}, \
             rollup VARCHAR(128) NOT NULL, \
             slice_json TEXT NOT NULL, \
             created_at BIGINT NOT NULL\
             {inline_marks}){options}"
        ),
    ];
    if !mysql {
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {idx_rollup_created} ON {marks_table} (rollup, created_at)"
        ));
        statements.push(format!(
            "CREATE INDEX IF NOT EXISTS {idx_created} ON {marks_table} (created_at)"
        ));
    }
    statements
}

pub(super) fn probes(tables: &RollupTables) -> [String; 2] {
    let windows_table = &tables.windows;
    let marks_table = &tables.marks;
    [
        format!(
            "SELECT rollup, version, published_at, schema_changed_at, rescanned_on, \
             rebuild_from, rebuild_next, rebuild_after, rescan_from, rescan_next, \
             crash_count, crash_day, paused_until, updated_at \
             FROM {windows_table} WHERE 1 = 0"
        ),
        format!("SELECT id, rollup, slice_json, created_at FROM {marks_table} WHERE 1 = 0"),
    ]
}

#[cfg(test)]
mod tests {
    use super::create_statements;
    use crate::rollups::store::tables::RollupTables;
    use crate::seaorm::SqlDialect;

    #[test]
    fn ledger_ddl_inlines_indexes_only_on_mysql_and_tidb() {
        let tables = RollupTables::default();
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let statements = create_statements(dialect, &tables);
            assert_eq!(statements.len(), 2, "{dialect:?}");
            assert!(statements[1].contains("id BIGINT NOT NULL PRIMARY KEY"));
            assert!(!statements[1].contains("AUTO_INCREMENT"));
            assert!(statements[1].contains("INDEX idx_kxed_rollup_marks_rollup_created"));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect, &tables);
            assert_eq!(statements.len(), 4, "{dialect:?}");
            assert!(statements[2].starts_with("CREATE INDEX IF NOT EXISTS"));
            assert!(statements[3].starts_with("CREATE INDEX IF NOT EXISTS"));
        }
        let custom = RollupTables::new("biz_windows", "biz_marks").unwrap();
        let statements = create_statements(SqlDialect::Postgres, &custom);
        assert!(statements[0].contains("CREATE TABLE IF NOT EXISTS biz_windows"));
        assert!(statements[1].contains("CREATE TABLE IF NOT EXISTS biz_marks"));
        assert!(statements[2].contains("idx_biz_marks_rollup_created ON biz_marks"));
        assert!(statements[3].contains("idx_biz_marks_created ON biz_marks"));
    }
}
