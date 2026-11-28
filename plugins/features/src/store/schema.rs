use super::{FEATURES_TABLE, WRITE_LOCK_TABLE};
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

pub(crate) struct FeaturesWriteLock;

impl MigrationName for FeaturesWriteLock {
    fn name(&self) -> &str {
        "m20261115_000002_kxed_features_write_lock"
    }
}

#[async_trait]
impl MigrationTrait for FeaturesWriteLock {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = kxed_plugin_seaorm::dialect(db).await?;
        let options = if dialect.is_mysql_family() {
            MYSQL_OPTIONS
        } else {
            ""
        };
        db.execute_unprepared(&format!(
            "CREATE TABLE IF NOT EXISTS {WRITE_LOCK_TABLE} (id INT NOT NULL PRIMARY KEY, revision INT NOT NULL){options}"
        ))
        .await?;
        let conflict = if dialect.is_mysql_family() {
            "ON DUPLICATE KEY UPDATE id = VALUES(id)"
        } else {
            "ON CONFLICT (id) DO NOTHING"
        };
        db.execute_unprepared(&format!(
            "INSERT INTO {WRITE_LOCK_TABLE} (id, revision) VALUES (1, 0) {conflict}"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(&format!("DROP TABLE IF EXISTS {WRITE_LOCK_TABLE}"))
            .await?;
        Ok(())
    }
}

/// 将既有覆盖表 `scope` 列宽幂等扩展至 `VARCHAR(321)`，对齐 `<guard(<=64)>:<subject(<=256)>` 上界。
pub(crate) struct FeaturesScopeWidth;

impl MigrationName for FeaturesScopeWidth {
    fn name(&self) -> &str {
        "m20261127_000003_kxed_features_scope_width"
    }
}

#[async_trait]
impl MigrationTrait for FeaturesScopeWidth {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = kxed_plugin_seaorm::dialect(db).await?;
        if let Some(sql) = widen_scope_statement(dialect) {
            db.execute_unprepared(&sql).await?;
        }
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

pub(super) fn widen_scope_statement(dialect: SqlDialect) -> Option<String> {
    match dialect {
        SqlDialect::Postgres => Some(format!(
            "ALTER TABLE {FEATURES_TABLE} ALTER COLUMN scope TYPE VARCHAR({MAX_SCOPE_BYTES})"
        )),
        SqlDialect::MySql | SqlDialect::TiDb => Some(format!(
            "ALTER TABLE {FEATURES_TABLE} MODIFY COLUMN scope VARCHAR({MAX_SCOPE_BYTES}) COLLATE utf8mb4_bin NOT NULL"
        )),
        SqlDialect::Sqlite => None,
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
    use super::{create_statement, widen_scope_statement};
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
                statement.contains("scope VARCHAR(321) NOT NULL"),
                "{statement}"
            );
            assert_eq!(
                statement.ends_with("utf8mb4_bin"),
                dialect.is_mysql_family(),
                "{dialect:?}"
            );
        }
        assert!(widen_scope_statement(SqlDialect::Sqlite).is_none());
        assert!(widen_scope_statement(SqlDialect::Postgres)
            .unwrap()
            .contains("VARCHAR(321)"));
        assert!(widen_scope_statement(SqlDialect::MySql)
            .unwrap()
            .contains("VARCHAR(321) COLLATE utf8mb4_bin"));
    }
}
