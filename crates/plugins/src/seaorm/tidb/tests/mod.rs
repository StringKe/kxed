use super::{
    ColumnCommentExt, RangePartition, TiDbTableOptions, TiFlashOutcome, create_table_with_options,
    ensure_tiflash_replica, render_create_index, render_create_table,
};
use kxed_core::audit::SqlDialect;
use sea_orm::sea_query::{Alias, ColumnDef, Index, Table};
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};

fn sample_events_table(dialect: SqlDialect) -> sea_orm::sea_query::TableCreateStatement {
    let mut id_col = ColumnDef::new(Alias::new("id"));
    id_col
        .big_integer()
        .not_null()
        .primary_key()
        .comment_for_dialect(dialect, "雪花主键");

    let mut created_col = ColumnDef::new(Alias::new("created_at"));
    created_col
        .big_integer()
        .not_null()
        .comment_for_dialect(dialect, "事件时间戳（毫秒）");

    Table::create()
        .table(Alias::new("an_events"))
        .if_not_exists()
        .col(&mut id_col)
        .col(&mut created_col)
        .to_owned()
}

fn full_options() -> TiDbTableOptions {
    TiDbTableOptions::new()
        .with_charset_utf8mb4()
        .with_nonclustered_pk()
        .with_shard_row_id_bits(4)
        .with_pre_split_regions(4)
        .with_ttl("created_at", "180 DAY")
        .with_range_partition(
            "created_at",
            &[
                RangePartition::less_than("p_202601", "1769904000000"),
                RangePartition::less_than("p_202602", "1772323200000"),
                RangePartition::max_value("p_max"),
            ],
        )
        .with_table_comment("分析事件明细表（高并发写入）")
}

#[test]
fn tidb_renders_full_native_ddl_with_nonclustered_shard_ttl_comment_and_range_partition() {
    let stmt = sample_events_table(SqlDialect::TiDb);
    let sql = render_create_table(&stmt, SqlDialect::TiDb, &full_options()).unwrap();
    assert!(
        sql.contains("PRIMARY KEY /*T![clustered_index] NONCLUSTERED */"),
        "{sql}"
    );
    assert!(
        sql.contains("ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"),
        "{sql}"
    );
    assert!(sql.contains("SHARD_ROW_ID_BITS = 4"), "{sql}");
    assert!(sql.contains("PRE_SPLIT_REGIONS = 4"), "{sql}");
    assert!(
        sql.contains(
            "/*T![ttl] TTL = `created_at` + INTERVAL 180 DAY */ /*T![ttl] TTL_ENABLE = 'ON' */"
        ),
        "{sql}"
    );
    assert!(
        sql.contains("COMMENT = '分析事件明细表（高并发写入）'"),
        "{sql}"
    );
    assert!(sql.contains("COMMENT '雪花主键'"), "{sql}");
    assert!(
        sql.ends_with(
            "PARTITION BY RANGE (created_at) (PARTITION `p_202601` VALUES LESS THAN (1769904000000), PARTITION `p_202602` VALUES LESS THAN (1772323200000), PARTITION `p_max` VALUES LESS THAN MAXVALUE)"
        ),
        "{sql}"
    );
}

#[test]
fn tidb_injects_nonclustered_after_table_level_composite_primary_key() {
    let stmt = Table::create()
        .table(Alias::new("an_daily_rollups"))
        .if_not_exists()
        .col(ColumnDef::new(Alias::new("id")).big_integer().not_null())
        .col(ColumnDef::new(Alias::new("day_key")).integer().not_null())
        .primary_key(
            Index::create()
                .col(Alias::new("id"))
                .col(Alias::new("day_key")),
        )
        .to_owned();
    let opts = TiDbTableOptions::new()
        .with_nonclustered_pk()
        .with_shard_row_id_bits(4);
    let sql = render_create_table(&stmt, SqlDialect::TiDb, &opts).unwrap();
    assert!(
        sql.contains("PRIMARY KEY (`id`, `day_key`) /*T![clustered_index] NONCLUSTERED */"),
        "{sql}"
    );
}

#[test]
fn mysql_keeps_standard_options_and_strips_tidb_only_extensions() {
    let stmt = sample_events_table(SqlDialect::MySql);
    let sql = render_create_table(&stmt, SqlDialect::MySql, &full_options()).unwrap();
    assert!(!sql.contains("NONCLUSTERED"), "{sql}");
    assert!(!sql.contains("SHARD_ROW_ID_BITS"), "{sql}");
    assert!(!sql.contains("PRE_SPLIT_REGIONS"), "{sql}");
    assert!(!sql.contains("TTL"), "{sql}");
    assert!(
        sql.contains("ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci"),
        "{sql}"
    );
    assert!(
        sql.contains("COMMENT = '分析事件明细表（高并发写入）'"),
        "{sql}"
    );
    assert!(sql.contains("PARTITION BY RANGE (created_at)"), "{sql}");
}

#[test]
fn sqlite_and_postgres_degrade_safely_without_mysql_or_tidb_clauses() {
    for dialect in [SqlDialect::Sqlite, SqlDialect::Postgres] {
        let stmt = sample_events_table(dialect);
        let sql = render_create_table(&stmt, dialect, &full_options()).unwrap();
        assert!(!sql.contains("ENGINE=InnoDB"), "{dialect:?}: {sql}");
        assert!(!sql.contains("NONCLUSTERED"), "{dialect:?}: {sql}");
        assert!(!sql.contains("SHARD_ROW_ID_BITS"), "{dialect:?}: {sql}");
        assert!(!sql.contains("TTL"), "{dialect:?}: {sql}");
        assert!(!sql.contains("PARTITION BY RANGE"), "{dialect:?}: {sql}");
        assert!(!sql.contains("COMMENT"), "{dialect:?}: {sql}");
    }
}

#[test]
fn options_validation_rejects_invalid_bits_ttl_and_partitions() {
    assert!(
        TiDbTableOptions::new()
            .with_shard_row_id_bits(16)
            .validate()
            .is_err()
    );
    assert!(
        TiDbTableOptions::new()
            .with_shard_row_id_bits(2)
            .with_pre_split_regions(4)
            .validate()
            .is_err()
    );
    assert!(
        TiDbTableOptions::new()
            .with_ttl("created_at", "0 DAY")
            .validate()
            .is_err()
    );
    assert!(
        TiDbTableOptions::new()
            .with_ttl("created_at; DROP TABLE x", "180 DAY")
            .validate()
            .is_err()
    );
    assert!(
        TiDbTableOptions::new()
            .with_range_partition("created_at", &[])
            .validate()
            .is_err()
    );
    assert!(
        TiDbTableOptions::new()
            .with_range_partition(
                "created_at",
                &[
                    RangePartition::max_value("p_max"),
                    RangePartition::less_than("p_after", "100"),
                ],
            )
            .validate()
            .is_err()
    );
}

#[tokio::test]
async fn index_comment_is_written_for_mysql_family_and_ignored_elsewhere() {
    let index = Index::create()
        .name("idx_an_events_created")
        .table(Alias::new("an_events"))
        .col(Alias::new("created_at"))
        .to_owned();
    let comment = Some("按时间查 'recent'");
    for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
        assert_eq!(
            render_create_index(&index, dialect, comment).unwrap(),
            "CREATE INDEX `idx_an_events_created` ON `an_events` (`created_at`) COMMENT '按时间查 ''recent'''"
        );
    }
    assert!(render_create_index(&index, SqlDialect::TiDb, Some("a\0b")).is_err());
    let postgres = render_create_index(&index, SqlDialect::Postgres, comment).unwrap();
    assert!(!postgres.contains("COMMENT"), "{postgres}");

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let table = render_create_table(
        &sample_events_table(SqlDialect::Sqlite),
        SqlDialect::Sqlite,
        &TiDbTableOptions::new(),
    )
    .unwrap();
    for sql in [
        table,
        render_create_index(&index, SqlDialect::Sqlite, comment).unwrap(),
    ] {
        db.execute_unprepared(&sql).await.unwrap();
    }
}

#[tokio::test]
async fn sqlite_executes_create_table_with_options_and_skips_tiflash_replica() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let stmt = sample_events_table(SqlDialect::Sqlite);
    create_table_with_options(&db, &stmt, &full_options())
        .await
        .unwrap();

    // 验证表真实创建且可读写
    db.execute_unprepared("INSERT INTO an_events (id, created_at) VALUES (100001, 1769900000000)")
        .await
        .unwrap();
    let row = db
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) AS c FROM an_events",
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<i64>("", "c").unwrap(), 1);

    // SQLite 下 ensure_tiflash_replica 安全跳过
    let outcome = ensure_tiflash_replica(&db, "an_events", 1).await.unwrap();
    assert_eq!(outcome, TiFlashOutcome::SkippedUnsupportedDialect);

    // 非法表名即使在 SQLite 下也立即拒绝
    assert!(
        ensure_tiflash_replica(&db, "an_events; DROP TABLE x", 1)
            .await
            .is_err()
    );
}

#[cfg(feature = "seaorm-migration")]
#[tokio::test]
async fn schema_manager_supports_create_table_with_options_and_ensure_tiflash_replica() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let manager = sea_orm_migration::SchemaManager::new(&db);
    let stmt = sample_events_table(SqlDialect::Sqlite);
    create_table_with_options(&manager, &stmt, &full_options())
        .await
        .unwrap();
    let outcome = ensure_tiflash_replica(&manager, "an_events", 1)
        .await
        .unwrap();
    assert_eq!(outcome, TiFlashOutcome::SkippedUnsupportedDialect);
}

mod tiflash_mock;
