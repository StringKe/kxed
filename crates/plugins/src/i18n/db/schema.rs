use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::SqlDialect;

/// 数据库动态翻译覆盖表名。
pub const TRANSLATIONS_TABLE: &str = "kxed_translations";

pub(super) const LOCALE_BYTES: usize = 32;
pub(super) const MESSAGE_KEY_BYTES: usize = 255;

/// MySQL 族按字节排序比较 locale 与 key，与 BCP 47 规范化及 Fluent 大小写敏感键一致。
const MYSQL_OPTIONS: &str = " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin";

/// `kxed_translations` 表的建表迁移，由 [`translations_migrations`] 交给应用 Migrator 执行。
pub(crate) struct TranslationsTable;

impl MigrationName for TranslationsTable {
    fn name(&self) -> &str {
        "m20261130_000001_kxed_translations"
    }
}

#[async_trait]
impl MigrationTrait for TranslationsTable {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        db.execute_unprepared(&create_statement(dialect)).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {TRANSLATIONS_TABLE}"))
            .await?;
        Ok(())
    }
}

/// 返回动态翻译覆盖表 `kxed_translations` 的迁移列表，供应用并入自己的 `Migrator::migrations()`。
pub fn translations_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(TranslationsTable)]
}

pub(super) fn create_statement(dialect: SqlDialect) -> String {
    let options = if dialect.is_mysql_family() {
        MYSQL_OPTIONS
    } else {
        ""
    };
    format!(
        "CREATE TABLE IF NOT EXISTS {TRANSLATIONS_TABLE} (\
         locale VARCHAR({LOCALE_BYTES}) NOT NULL, \
         message_key VARCHAR({MESSAGE_KEY_BYTES}) NOT NULL, \
         value TEXT NOT NULL, \
         updated_at BIGINT NOT NULL, \
         PRIMARY KEY (locale, message_key)){options}"
    )
}

#[cfg(test)]
mod tests {
    use super::create_statement;
    use crate::seaorm::SqlDialect;

    #[test]
    fn translations_ddl_supports_sqlite_postgres_and_mysql() {
        for dialect in [
            SqlDialect::Sqlite,
            SqlDialect::Postgres,
            SqlDialect::MySql,
            SqlDialect::TiDb,
        ] {
            let ddl = create_statement(dialect);
            assert!(ddl.contains("locale VARCHAR(32) NOT NULL"), "{ddl}");
            assert!(ddl.contains("message_key VARCHAR(255) NOT NULL"), "{ddl}");
            assert!(ddl.contains("PRIMARY KEY (locale, message_key)"), "{ddl}");
            assert_eq!(
                ddl.ends_with("utf8mb4_bin"),
                dialect.is_mysql_family(),
                "{dialect:?}"
            );
        }
    }
}
