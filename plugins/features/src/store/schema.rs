use super::FEATURES_TABLE;
use crate::{MAX_FEATURE_NAME_BYTES, MAX_SCOPE_BYTES};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, DbErr};
use kxed_plugin_seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugin_seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use kxed_plugin_seaorm::SqlDialect;

/// scope 按字节比较：`user:Alice` 与 `user:alice` 是两个对象。
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

/// 覆盖表的建表迁移，由 `FeaturesPlugin::migrations()` 交给应用的 Migrator。
pub(crate) struct FeaturesTables;

impl MigrationName for FeaturesTables {
    fn name(&self) -> &str {
        "m20261023_000001_kxed_features"
    }
}

#[async_trait]
impl MigrationTrait for FeaturesTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = kxed_plugin_seaorm::dialect(db).await?;
        db.execute_unprepared(&create_statement(dialect)).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {FEATURES_TABLE}"))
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
        "CREATE TABLE IF NOT EXISTS {FEATURES_TABLE} (feature VARCHAR({MAX_FEATURE_NAME_BYTES}) NOT NULL, \
         scope VARCHAR({MAX_SCOPE_BYTES}) NOT NULL, active INT NOT NULL, updated_at BIGINT NOT NULL, \
         PRIMARY KEY (feature, scope)){options}"
    )
}

#[cfg(test)]
mod tests {
    use super::create_statement;
    use kxed_plugin_seaorm::SqlDialect;

    /// 列宽与公开上限相同；只有 MySQL 族带字符集与按字节比较的排序规则。
    #[test]
    fn the_table_holds_the_longest_name_and_scope() {
        for dialect in [
            SqlDialect::Postgres,
            SqlDialect::Sqlite,
            SqlDialect::MySql,
            SqlDialect::TiDb,
        ] {
            let statement = create_statement(dialect);
            assert!(
                statement.contains("feature VARCHAR(64) NOT NULL"),
                "{statement}"
            );
            assert!(
                statement.contains("scope VARCHAR(255) NOT NULL"),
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
