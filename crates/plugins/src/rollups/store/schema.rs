use super::{MARKS_TABLE_SUFFIX, WINDOWS_TABLE_SUFFIX};
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::SqlDialect;

const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

pub(super) fn migrations(prefix: String) -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(RollupLedgerTables { prefix })]
}

struct RollupLedgerTables {
    prefix: String,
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
        let windows = format!("{}{WINDOWS_TABLE_SUFFIX}", self.prefix);
        let marks = format!("{}{MARKS_TABLE_SUFFIX}", self.prefix);
        for statement in create_statements(dialect, &windows, &marks) {
            db.execute_unprepared(&statement).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let windows = format!("{}{WINDOWS_TABLE_SUFFIX}", self.prefix);
        let marks = format!("{}{MARKS_TABLE_SUFFIX}", self.prefix);
        for table in [marks, windows] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

pub(super) fn create_statements(
    dialect: SqlDialect,
    windows_table: &str,
    marks_table: &str,
) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id_col, options) = match dialect {
        SqlDialect::Postgres => ("id BIGSERIAL PRIMARY KEY", ""),
        SqlDialect::Sqlite => ("id INTEGER PRIMARY KEY AUTOINCREMENT", ""),
        SqlDialect::MySql | SqlDialect::TiDb => (
            "id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY",
            MYSQL_OPTIONS,
        ),
    };
    let idx_rollup_created = format!("idx_{marks_table}_rollup_created");
    let idx_created = format!("idx_{marks_table}_created");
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

pub(super) fn probes(windows_table: &str, marks_table: &str) -> [String; 2] {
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
    use crate::seaorm::SqlDialect;

    #[test]
    fn ledger_ddl_inlines_indexes_only_on_mysql_and_tidb() {
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let statements = create_statements(dialect, "kxed_rollup_windows", "kxed_rollup_marks");
            assert_eq!(statements.len(), 2, "{dialect:?}");
            assert!(statements[1].contains("AUTO_INCREMENT"));
            assert!(statements[1].contains("INDEX idx_kxed_rollup_marks_rollup_created"));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect, "kxed_rollup_windows", "kxed_rollup_marks");
            assert_eq!(statements.len(), 4, "{dialect:?}");
            assert!(statements[2].starts_with("CREATE INDEX IF NOT EXISTS"));
            assert!(statements[3].starts_with("CREATE INDEX IF NOT EXISTS"));
        }
    }
}
