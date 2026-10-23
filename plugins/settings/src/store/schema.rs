use super::{NAME_BYTES, SETTINGS_TABLE};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DbErr};
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use kxed_plugin_seaorm::SqlDialect;

/// 组名按字节比较，与编译期校验的 `[a-z0-9_.-]` 一致。
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

/// 设置表的建表迁移，由 `SettingsPlugin::migrations()` 交给应用的 Migrator。
pub(crate) struct SettingsTables;

impl MigrationName for SettingsTables {
    fn name(&self) -> &str {
        "m20261023_000002_kxed_settings"
    }
}

#[async_trait]
impl MigrationTrait for SettingsTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = kxed_plugin_seaorm::dialect(db).await?;
        db.execute_unprepared(&create_statement(dialect)).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {SETTINGS_TABLE}"))
            .await?;
        Ok(())
    }
}

pub(super) fn create_statement(dialect: SqlDialect) -> String {
    let options = if dialect.is_mysql_family() {
        MYSQL_OPTIONS
    } else {
        ""
    };
    format!(
        "CREATE TABLE IF NOT EXISTS {SETTINGS_TABLE} (name VARCHAR({NAME_BYTES}) NOT NULL, \
         payload TEXT NOT NULL, version BIGINT NOT NULL, updated_at BIGINT NOT NULL, \
         PRIMARY KEY (name)){options}"
    )
}

#[cfg(test)]
mod tests {
    use super::create_statement;
    use kxed_plugin_seaorm::SqlDialect;

    /// 只有 MySQL 族带字符集与按字节比较的排序规则。
    #[test]
    fn the_table_holds_the_longest_group_name() {
        for dialect in [
            SqlDialect::Postgres,
            SqlDialect::Sqlite,
            SqlDialect::MySql,
            SqlDialect::TiDb,
        ] {
            let statement = create_statement(dialect);
            assert!(
                statement.contains("name VARCHAR(64) NOT NULL"),
                "{statement}"
            );
            assert_eq!(
                statement.ends_with("utf8mb4_bin"),
                dialect.is_mysql_family(),
                "{dialect:?}"
            );
        }
    }
}
