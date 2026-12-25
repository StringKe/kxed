use super::tables::I18nTables;
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::comments::{
    self, CommentedColumn, TableComments, column_comment, table_comment,
};
use kxed_i18n::I18nError;

/// 默认数据库动态翻译覆盖表名。
pub const TRANSLATIONS_TABLE: &str = "kxed_translations";

pub(super) const LOCALE_BYTES: usize = 32;
pub(super) const MESSAGE_KEY_BYTES: usize = 255;

pub(super) const TRANSLATIONS_TABLE_COMMENT: &str = "动态翻译覆盖：按语言与消息键覆盖内置翻译文案";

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
        ensure_comments(db, dialect, &self.tables).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let table = &self.tables.translations;
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
            .await?;
        Ok(())
    }
}

pub(super) async fn ensure_comments(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &I18nTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let spec = TableComments {
        table: &tables.translations,
        comment: TRANSLATIONS_TABLE_COMMENT,
        columns: vec![
            CommentedColumn {
                name: "locale",
                definition: format!("VARCHAR({LOCALE_BYTES}) NOT NULL"),
                comment: "语言标签，BCP 47（如 zh-CN）",
            },
            CommentedColumn {
                name: "message_key",
                definition: format!("VARCHAR({MESSAGE_KEY_BYTES}) NOT NULL"),
                comment: "翻译消息键",
            },
            CommentedColumn {
                name: "value",
                definition: "TEXT NOT NULL".into(),
                comment: "覆盖后的译文",
            },
            CommentedColumn {
                name: "updated_at",
                definition: "BIGINT NOT NULL".into(),
                comment: "最近更新时刻，Unix 毫秒 UTC",
            },
        ],
        indexes: Vec::new(),
    };
    comments::ensure(db, dialect, &spec).await
}

struct TranslationsComments {
    tables: I18nTables,
    migration_name: String,
}

impl MigrationName for TranslationsComments {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[async_trait]
impl MigrationTrait for TranslationsComments {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        ensure_comments(db, dialect, &self.tables).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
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
    let migration_name = if tables == I18nTables::default() {
        "m20261220_000003_kxed_translations_comments".to_owned()
    } else {
        format!("m20261220_000003_{}_comments", tables.translations)
    };
    vec![
        Box::new(TranslationsTable {
            tables: tables.clone(),
        }),
        Box::new(TranslationsComments {
            tables,
            migration_name,
        }),
    ]
}

pub(super) fn create_statement(dialect: SqlDialect, tables: &I18nTables) -> String {
    let options = crate::seaorm::sql::table_options(dialect);
    let table = &tables.translations;
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (\
         locale VARCHAR({LOCALE_BYTES}) NOT NULL{}, \
         message_key VARCHAR({MESSAGE_KEY_BYTES}) NOT NULL{}, \
         value TEXT NOT NULL{}, \
         updated_at BIGINT NOT NULL{}, \
         PRIMARY KEY (locale, message_key)){options}{}",
        column_comment(dialect, "语言标签，BCP 47（如 zh-CN）"),
        column_comment(dialect, "翻译消息键"),
        column_comment(dialect, "覆盖后的译文"),
        column_comment(dialect, "最近更新时刻，Unix 毫秒 UTC"),
        table_comment(dialect, TRANSLATIONS_TABLE_COMMENT)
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
                ddl.contains("utf8mb4_bin"),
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
