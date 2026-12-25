use super::comments::{
    DEAD_LETTER_INDEX_COMMENT, DEAD_LETTER_TABLE_COMMENT, OUTBOX_CLAIM_INDEX_COMMENT,
    OUTBOX_KEY_INDEX_COMMENT, OUTBOX_OWNER_INDEX_COMMENT, OUTBOX_TABLE_COMMENT,
    PROGRESS_TABLE_COMMENT, ensure_comments,
};
use super::sql::{begin, failed};
use super::tables::SearchSyncTables;
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::seaorm::sql::comments::{column_comment, table_comment};
use crate::seaorm::sql::indexes::{self, Index};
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
        let dialect = crate::seaorm::dialect(db)
            .await
            .map_err(failed("search sync dialect detection"))?;
        return ensure_comments(db, dialect, tables)
            .await
            .map_err(failed("search sync comments"));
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
    indexes::repair(db, &specs(tables))
        .await
        .map_err(failed("search sync index repair"))?;
    ensure_comments(db, dialect, tables)
        .await
        .map_err(failed("search sync comments"))
}

pub(super) fn specs(tables: &SearchSyncTables) -> [Index<'_>; 4] {
    [
        Index::new(
            &tables.outbox,
            tables.outbox_claim_index(),
            "id, lease_until",
        )
        .with_comment(OUTBOX_CLAIM_INDEX_COMMENT),
        Index::new(
            &tables.outbox,
            tables.outbox_key_index(),
            "index_name, item_key, id",
        )
        .with_comment(OUTBOX_KEY_INDEX_COMMENT),
        Index::new(&tables.outbox, tables.outbox_owner_index(), "lease_owner")
            .with_comment(OUTBOX_OWNER_INDEX_COMMENT),
        Index::new(
            &tables.dead_letter,
            tables.dead_letter_index_name(),
            "index_name, id",
        )
        .with_comment(DEAD_LETTER_INDEX_COMMENT),
    ]
}

pub(super) fn create_statements(dialect: SqlDialect, tables: &SearchSyncTables) -> Vec<String> {
    let (id, options) = (dialect.snowflake_pk(), dialect.table_options());
    let mysql = dialect.is_mysql_family();
    let c = |text| column_comment(dialect, text);
    let indexes = specs(tables);
    let inline = |table: &str| -> String {
        indexes
            .iter()
            .filter(|index| mysql && index.table == table)
            .map(Index::inline)
            .collect()
    };
    let outbox = &tables.outbox;
    let dead_letter = &tables.dead_letter;
    let progress = &tables.progress;

    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {outbox} ({id}{}, index_name VARCHAR(128) NOT NULL{}, \
             item_key VARCHAR(255) NOT NULL{}, created_at BIGINT NOT NULL{}, \
             lease_owner VARCHAR(96) NULL{}, lease_until BIGINT NOT NULL DEFAULT 0{}, \
             attempts INT NOT NULL DEFAULT 0{}, last_error VARCHAR(512) NULL{}{}){options}{}",
            c("同步任务 ID（雪花编号）"),
            c("目标索引名称"),
            c("被同步条目的业务键"),
            c("入队时刻，Unix 毫秒 UTC"),
            c("当前领取同步任务的实例标识"),
            c("领取租约到期时刻，Unix 毫秒 UTC"),
            c("已尝试同步次数"),
            c("最近一次同步错误"),
            inline(outbox),
            table_comment(dialect, OUTBOX_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {dead_letter} ({id}{}, index_name VARCHAR(128) NOT NULL{}, \
             item_key VARCHAR(255) NOT NULL{}, seq BIGINT NOT NULL{}, reason VARCHAR(512) NOT NULL{}, \
             attempts INT NOT NULL{}, failed_at BIGINT NOT NULL{}{}){options}{}",
            c("死信记录 ID（雪花编号）"),
            c("目标索引名称"),
            c("被同步条目的业务键"),
            c("原 outbox 记录序号"),
            c("进入死信的原因"),
            c("最终尝试次数"),
            c("最终失败时刻，Unix 毫秒 UTC"),
            inline(dead_letter),
            table_comment(dialect, DEAD_LETTER_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {progress} (target_index VARCHAR(160) NOT NULL PRIMARY KEY{}, \
             index_name VARCHAR(128) NOT NULL{}, last_key VARCHAR(255) NULL{}, \
             started_seq BIGINT NOT NULL{}, rows_done BIGINT NOT NULL{}, state VARCHAR(16) NOT NULL{}, \
             updated_at BIGINT NOT NULL{}, previous_index VARCHAR(160) NULL{}){options}{}",
            c("本次重建的目标索引名称，主键"),
            c("数据来源索引名称"),
            c("最近导入到的业务键，用于断点续导"),
            c("重建开始时的 outbox 序号"),
            c("已导入的行数"),
            c("导入状态（running/completed 等）"),
            c("最近更新时刻，Unix 毫秒 UTC"),
            c("切换前使用的旧索引名称"),
            table_comment(dialect, PROGRESS_TABLE_COMMENT)
        ),
    ];
    if !mysql {
        statements.extend(indexes.iter().map(Index::separate));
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
    indexes::current(db, &probes, &specs(tables))
        .await
        .map_err(failed("search sync migration check"))
}

#[cfg(feature = "seaorm-migration")]
/// 返回默认表名的检索同步 SeaORM 迁移，可并入应用 `Migrator::migrations()` 或由 `SearchPlugin` 自动发布。
pub fn search_sync_migrations() -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    search_sync_migrations_with_tables(SearchSyncTables::default())
}

#[cfg(feature = "seaorm-migration")]
/// 按自定义 [`SearchSyncTables`] 生成检索同步 SeaORM 迁移。
pub fn search_sync_migrations_with_tables(
    tables: SearchSyncTables,
) -> Vec<Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait>> {
    let migration_name = if tables == SearchSyncTables::default() {
        "m20261221_000001_kxed_search_sync_tables".to_owned()
    } else {
        format!("m20261221_000001_{}", tables.outbox)
    };
    vec![Box::new(SearchSyncTablesMigration {
        tables,
        migration_name,
    })]
}

#[cfg(feature = "seaorm-migration")]
struct SearchSyncTablesMigration {
    tables: SearchSyncTables,
    migration_name: String,
}

#[cfg(feature = "seaorm-migration")]
impl crate::seaorm::sea_orm_migration::MigrationName for SearchSyncTablesMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "seaorm-migration")]
#[crate::seaorm::sea_orm_migration::async_trait::async_trait]
impl crate::seaorm::sea_orm_migration::MigrationTrait for SearchSyncTablesMigration {
    async fn up(
        &self,
        manager: &crate::seaorm::sea_orm_migration::SchemaManager,
    ) -> Result<(), crate::seaorm::sea_orm::DbErr> {
        self.tables
            .validate()
            .map_err(|err| crate::seaorm::sea_orm::DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        create(db, dialect, &self.tables)
            .await
            .map_err(|err| crate::seaorm::sea_orm::DbErr::Custom(err.to_string()))
    }

    async fn down(
        &self,
        manager: &crate::seaorm::sea_orm_migration::SchemaManager,
    ) -> Result<(), crate::seaorm::sea_orm::DbErr> {
        self.tables
            .validate()
            .map_err(|err| crate::seaorm::sea_orm::DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        for table in [
            self.tables.progress.as_str(),
            self.tables.dead_letter.as_str(),
            self.tables.outbox.as_str(),
        ] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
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
            assert!(
                statements[0]
                    .contains("id BIGINT NOT NULL PRIMARY KEY COMMENT '同步任务 ID（雪花编号）'")
            );
            assert!(statements[0].contains("INDEX kxed_search_outbox_claim"));
            assert!(
                statements[1]
                    .contains("id BIGINT NOT NULL PRIMARY KEY COMMENT '死信记录 ID（雪花编号）'")
            );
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
