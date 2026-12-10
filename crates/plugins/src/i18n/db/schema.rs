use super::tables::I18nTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::SqlDialect;
use kxed_i18n::I18nError;

/// 默认数据库动态翻译覆盖表名。
pub const TRANSLATIONS_TABLE: &str = "kxed_translations";

pub(super) const LOCALE_BYTES: usize = 32;
pub(super) const MESSAGE_KEY_BYTES: usize = 255;

/// 动态翻译覆盖表的建表迁移，由 [`translations_migrations`] / [`translations_migrations_for`] 交给应用 Migrator 执行。
pub(crate) struct TranslationsTable {
    tables: I18nTables,
}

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
        db.execute_unprepared(&create_statement(dialect, &self.tables))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let table = &self.tables.translations;
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
            .await?;
        Ok(())
    }
}

/// 返回默认动态翻译覆盖表 `kxed_translations` 的迁移列表，供应用并入自己的 `Migrator::migrations()`。
pub fn translations_migrations() -> Vec<Box<dyn MigrationTrait>> {
    translations_migrations_unchecked(I18nTables::default())
}

/// 返回指定 [`I18nTables`] 动态翻译覆盖表的迁移列表。
pub fn translations_migrations_for(
    tables: I18nTables,
) -> Result<Vec<Box<dyn MigrationTrait>>, I18nError> {
    tables.validate()?;
    Ok(translations_migrations_unchecked(tables))
}

pub(crate) fn translations_migrations_unchecked(
    tables: I18nTables,
) -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(TranslationsTable { tables })]
}

pub(super) fn create_statement(dialect: SqlDialect, tables: &I18nTables) -> String {
    let options = crate::seaorm::sql::table_options(dialect);
    let table = &tables.translations;
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (\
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
    use crate::i18n::db::tables::I18nTables;
    use crate::seaorm::SqlDialect;

    #[test]
    fn translations_ddl_supports_sqlite_postgres_and_mysql() {
        let tables = I18nTables::default();
        for dialect in [
            SqlDialect::Sqlite,
            SqlDialect::Postgres,
            SqlDialect::MySql,
            SqlDialect::TiDb,
        ] {
            let ddl = create_statement(dialect, &tables);
            assert!(ddl.contains("kxed_translations"), "{ddl}");
            assert!(ddl.contains("locale VARCHAR(32) NOT NULL"), "{ddl}");
            assert!(ddl.contains("message_key VARCHAR(255) NOT NULL"), "{ddl}");
            assert!(ddl.contains("PRIMARY KEY (locale, message_key)"), "{ddl}");
            assert_eq!(
                ddl.ends_with("utf8mb4_bin"),
                dialect.is_mysql_family(),
                "{dialect:?}"
            );
        }
        let custom = I18nTables::with_prefix("cms").unwrap();
        let ddl = create_statement(SqlDialect::Postgres, &custom);
        assert!(
            ddl.contains("CREATE TABLE IF NOT EXISTS cms_translations ("),
            "{ddl}"
        );
    }
}
