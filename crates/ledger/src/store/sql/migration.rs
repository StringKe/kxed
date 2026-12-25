//! 复式账本 SQL 存储的托管 SeaORM 迁移定义，供 `PluginMigrations` 与应用 `Migrator` 统一聚合。

use kxed_plugins::seaorm::dialect as detect_dialect;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DbErr};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

use super::schema::create_tables;
use super::tables::LedgerTables;

/// 返回使用默认表名（`kxed_ledger_*`）的托管 SeaORM 迁移集合。
pub fn ledger_migrations() -> Vec<Box<dyn MigrationTrait>> {
    ledger_migrations_with_tables(LedgerTables::default())
}

/// 返回使用自定义表名配置的托管 SeaORM 迁移集合。
pub fn ledger_migrations_with_tables(tables: LedgerTables) -> Vec<Box<dyn MigrationTrait>> {
    let migration_name = if tables == LedgerTables::default() {
        "m20261221_000001_kxed_ledger_tables".to_owned()
    } else {
        format!("m20261221_000001_{}", tables.groups)
    };
    vec![Box::new(LedgerTablesMigration {
        migration_name,
        tables,
    })]
}

struct LedgerTablesMigration {
    migration_name: String,
    tables: LedgerTables,
}

impl MigrationName for LedgerTablesMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for LedgerTablesMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let dialect = detect_dialect(db).await?;
        create_tables(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        for table in [
            self.tables.tombstones.as_str(),
            self.tables.transfers.as_str(),
            self.tables.events.as_str(),
            self.tables.accounts.as_str(),
            self.tables.groups.as_str(),
        ] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{ledger_migrations, ledger_migrations_with_tables};
    use crate::store::sql::LedgerTables;
    use crate::store::sql::schema::create_statements;
    use kxed_plugins::seaorm::SqlDialect;

    #[test]
    fn mysql_and_tidb_ddl_include_options_longblob_inline_index_and_chinese_comments() {
        let defaults = LedgerTables::default();
        for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
            let stmts = create_statements(dialect, &defaults);
            assert_eq!(stmts.len(), 5, "{dialect:?}");
            assert!(!stmts.iter().any(|s| s.contains("CREATE INDEX")));
            for stmt in &stmts {
                assert!(
                    stmt.contains("ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"),
                    "{stmt}"
                );
                assert!(stmt.contains("COMMENT = '复式账本"), "{stmt}");
            }
            assert!(stmts[0].contains("snapshot_blob LONGBLOB NULL COMMENT '"));
            assert!(stmts[1].contains("payload LONGBLOB NOT NULL COMMENT '"));
            assert!(stmts[2].contains(
                "INDEX kxed_ledger_events_group_seq (group_id, commit_seq) COMMENT '按分片与提交序号顺序扫描账本事件流'"
            ));
            assert!(stmts[3].contains("refunded_amount VARCHAR(32) NOT NULL COMMENT '"));
            assert!(stmts[4].contains("target_transfer_id VARCHAR(32) NOT NULL COMMENT '"));
        }
    }

    #[test]
    fn sqlite_and_postgres_ddl_use_expected_blob_types_and_separate_index() {
        let tables = LedgerTables::with_prefix("pay").unwrap();
        let pg = create_statements(SqlDialect::Postgres, &tables);
        assert_eq!(pg.len(), 6);
        assert!(pg[0].contains("snapshot_blob BYTEA NULL"));
        assert!(pg[1].contains("payload BYTEA NOT NULL"));
        assert!(!pg.iter().any(|s| s.contains("COMMENT")));
        assert!(pg[5].starts_with("CREATE INDEX IF NOT EXISTS idx_pay_ledger_events_group_seq"));

        let sqlite = create_statements(SqlDialect::Sqlite, &tables);
        assert_eq!(sqlite.len(), 6);
        assert!(sqlite[0].contains("snapshot_blob BLOB NULL"));
        assert!(sqlite[1].contains("payload BLOB NOT NULL"));
        assert!(!sqlite.iter().any(|s| s.contains("COMMENT")));
        assert!(
            sqlite[5].starts_with("CREATE INDEX IF NOT EXISTS idx_pay_ledger_events_group_seq")
        );
    }

    #[test]
    fn migration_names_reflect_default_and_custom_tables() {
        let default_migs = ledger_migrations();
        assert_eq!(default_migs.len(), 1);
        assert_eq!(
            default_migs[0].name(),
            "m20261221_000001_kxed_ledger_tables"
        );

        let custom_migs = ledger_migrations_with_tables(LedgerTables::with_prefix("fin").unwrap());
        assert_eq!(custom_migs.len(), 1);
        assert_eq!(custom_migs[0].name(), "m20261221_000001_fin_ledger_groups");
    }
}
