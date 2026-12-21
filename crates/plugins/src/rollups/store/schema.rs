use super::tables::RollupTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::seaorm::sql::comments::{
    self, column_comment, table_comment, CommentedColumn, CommentedIndex, TableComments,
};
use crate::seaorm::sql::indexes::Index;
use crate::seaorm::SqlDialect;

const WINDOWS_TABLE_COMMENT: &str = "汇总账本窗口：每个汇总任务记录发布水位、重扫与重建进度";
const MARKS_TABLE_COMMENT: &str = "汇总账本标记：记录各汇总任务已处理的时间切片";
const MARKS_ROLLUP_CREATED_INDEX_COMMENT: &str = "按汇总任务与创建时间查询标记";
const MARKS_CREATED_INDEX_COMMENT: &str = "按创建时间清理过期标记";

pub(super) fn migrations(tables: RollupTables) -> Vec<Box<dyn MigrationTrait>> {
    vec![
        Box::new(RollupLedgerTables {
            tables: tables.clone(),
        }),
        Box::new(RollupCommentsMigration { tables }),
    ]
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
        ensure_comments(db, dialect, &self.tables).await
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

struct RollupCommentsMigration {
    tables: RollupTables,
}

impl MigrationName for RollupCommentsMigration {
    fn name(&self) -> &str {
        "m20261220_000007_kxed_rollups_comments"
    }
}

#[async_trait]
impl MigrationTrait for RollupCommentsMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        ensure_comments(db, dialect, &self.tables).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

/// 为已存在的 MySQL / TiDB 汇总账本表补齐表、列与索引注释；其余方言直接返回。
async fn ensure_comments(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &RollupTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let specs = [
        TableComments {
            table: &tables.windows,
            comment: WINDOWS_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "rollup",
                    definition: "VARCHAR(128) NOT NULL".into(),
                    comment: "汇总任务名称，主键",
                },
                CommentedColumn {
                    name: "version",
                    definition: "INTEGER NOT NULL DEFAULT 1".into(),
                    comment: "汇总定义版本，定义变更时递增",
                },
                CommentedColumn {
                    name: "published_at",
                    definition: "BIGINT NULL".into(),
                    comment: "最近成功发布时刻，Unix 微秒 UTC",
                },
                CommentedColumn {
                    name: "schema_changed_at",
                    definition: "BIGINT NULL".into(),
                    comment: "汇总定义结构最近变更时刻，Unix 微秒 UTC",
                },
                CommentedColumn {
                    name: "rescanned_on",
                    definition: "VARCHAR(10) NULL".into(),
                    comment: "最近一次完成全量重扫的 UTC 日期（YYYY-MM-DD）",
                },
                CommentedColumn {
                    name: "rebuild_from",
                    definition: "VARCHAR(10) NULL".into(),
                    comment: "待重建回填的起始 UTC 日期",
                },
                CommentedColumn {
                    name: "rebuild_next",
                    definition: "VARCHAR(10) NULL".into(),
                    comment: "待重建回填的下一个 UTC 日期",
                },
                CommentedColumn {
                    name: "rebuild_after",
                    definition: "BIGINT NULL".into(),
                    comment: "回填完成后继续重建的最早时刻，Unix 微秒 UTC",
                },
                CommentedColumn {
                    name: "rescan_from",
                    definition: "VARCHAR(10) NULL".into(),
                    comment: "待重扫的起始 UTC 日期",
                },
                CommentedColumn {
                    name: "rescan_next",
                    definition: "VARCHAR(10) NULL".into(),
                    comment: "待重扫的下一个 UTC 日期",
                },
                CommentedColumn {
                    name: "crash_count",
                    definition: "INTEGER NOT NULL DEFAULT 0".into(),
                    comment: "当日连续崩溃次数",
                },
                CommentedColumn {
                    name: "crash_day",
                    definition: "VARCHAR(10) NULL".into(),
                    comment: "崩溃计数所属 UTC 日期",
                },
                CommentedColumn {
                    name: "paused_until",
                    definition: "BIGINT NULL".into(),
                    comment: "暂停汇总直到该时刻，Unix 微秒 UTC",
                },
                CommentedColumn {
                    name: "updated_at",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "最近更新时刻，Unix 微秒 UTC",
                },
            ],
            indexes: Vec::new(),
        },
        TableComments {
            table: &tables.marks,
            comment: MARKS_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "id",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "标记记录 ID（雪花编号）",
                },
                CommentedColumn {
                    name: "rollup",
                    definition: "VARCHAR(128) NOT NULL".into(),
                    comment: "所属汇总任务名称",
                },
                CommentedColumn {
                    name: "slice_json",
                    definition: "TEXT NOT NULL".into(),
                    comment: "切片标记内容 JSON",
                },
                CommentedColumn {
                    name: "created_at",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "创建时刻，Unix 微秒 UTC",
                },
            ],
            indexes: vec![
                CommentedIndex {
                    name: tables.marks_rollup_created_index(),
                    unique: false,
                    columns: "rollup, created_at",
                    comment: MARKS_ROLLUP_CREATED_INDEX_COMMENT,
                },
                CommentedIndex {
                    name: tables.marks_created_index(),
                    unique: false,
                    columns: "created_at",
                    comment: MARKS_CREATED_INDEX_COMMENT,
                },
            ],
        },
    ];
    for spec in &specs {
        comments::ensure(db, dialect, spec).await?;
    }
    Ok(())
}

pub(super) fn create_statements(dialect: SqlDialect, tables: &RollupTables) -> Vec<String> {
    let mysql = dialect.is_mysql_family();
    let (id_col, options) = crate::seaorm::sql::snowflake_pk(dialect);
    let windows_table = &tables.windows;
    let marks_table = &tables.marks;
    let idx_rollup_created = Index::new(
        marks_table,
        tables.marks_rollup_created_index(),
        "rollup, created_at",
    )
    .with_comment(MARKS_ROLLUP_CREATED_INDEX_COMMENT);
    let idx_created = Index::new(marks_table, tables.marks_created_index(), "created_at")
        .with_comment(MARKS_CREATED_INDEX_COMMENT);
    let inline_marks = if mysql {
        format!("{}{}", idx_rollup_created.inline(), idx_created.inline())
    } else {
        String::new()
    };
    let c = |text| column_comment(dialect, text);
    let mut statements = vec![
        format!(
            "CREATE TABLE IF NOT EXISTS {windows_table} (\
             rollup VARCHAR(128) NOT NULL PRIMARY KEY{}, \
             version INTEGER NOT NULL DEFAULT 1{}, \
             published_at BIGINT NULL{}, \
             schema_changed_at BIGINT NULL{}, \
             rescanned_on VARCHAR(10) NULL{}, \
             rebuild_from VARCHAR(10) NULL{}, \
             rebuild_next VARCHAR(10) NULL{}, \
             rebuild_after BIGINT NULL{}, \
             rescan_from VARCHAR(10) NULL{}, \
             rescan_next VARCHAR(10) NULL{}, \
             crash_count INTEGER NOT NULL DEFAULT 0{}, \
             crash_day VARCHAR(10) NULL{}, \
             paused_until BIGINT NULL{}, \
             updated_at BIGINT NOT NULL{}\
             ){options}{}",
            c("汇总任务名称，主键"),
            c("汇总定义版本，定义变更时递增"),
            c("最近成功发布时刻，Unix 微秒 UTC"),
            c("汇总定义结构最近变更时刻，Unix 微秒 UTC"),
            c("最近一次完成全量重扫的 UTC 日期（YYYY-MM-DD）"),
            c("待重建回填的起始 UTC 日期"),
            c("待重建回填的下一个 UTC 日期"),
            c("回填完成后继续重建的最早时刻，Unix 微秒 UTC"),
            c("待重扫的起始 UTC 日期"),
            c("待重扫的下一个 UTC 日期"),
            c("当日连续崩溃次数"),
            c("崩溃计数所属 UTC 日期"),
            c("暂停汇总直到该时刻，Unix 微秒 UTC"),
            c("最近更新时刻，Unix 微秒 UTC"),
            table_comment(dialect, WINDOWS_TABLE_COMMENT)
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {marks_table} (\
             {id_col}{}, \
             rollup VARCHAR(128) NOT NULL{}, \
             slice_json TEXT NOT NULL{}, \
             created_at BIGINT NOT NULL{}\
             {inline_marks}){options}{}",
            c("标记记录 ID（雪花编号）"),
            c("所属汇总任务名称"),
            c("切片标记内容 JSON"),
            c("创建时刻，Unix 微秒 UTC"),
            table_comment(dialect, MARKS_TABLE_COMMENT)
        ),
    ];
    if !mysql {
        statements.push(idx_rollup_created.separate());
        statements.push(idx_created.separate());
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
            assert!(
                statements[1]
                    .contains("id BIGINT NOT NULL PRIMARY KEY COMMENT '标记记录 ID（雪花编号）'"),
                "{dialect:?}: {}",
                statements[1]
            );
            assert!(!statements[1].contains("AUTO_INCREMENT"));
            assert!(statements[1].contains("INDEX idx_kxed_rollup_marks_rollup_created"));
        }
        for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
            let statements = create_statements(dialect, &tables);
            assert_eq!(statements.len(), 4, "{dialect:?}");
            assert!(statements[1].contains("id BIGINT NOT NULL PRIMARY KEY,"));
            assert!(!statements[1].contains("COMMENT '"));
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
