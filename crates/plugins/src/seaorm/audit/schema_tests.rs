use super::schema::{
    columns, columns_with_comments, columns_with_comments_and_options,
    columns_with_default_comments, columns_with_default_comments_and_options, columns_with_options,
    AuditSchemaOptions,
};
use kxed_core::audit::{ActorIdKind, SqlDialect, MAX_ACTOR_TYPE_BYTES};
use sea_orm::sea_query::{
    ColumnDef, MysqlQueryBuilder, PostgresQueryBuilder, SqliteQueryBuilder, Table,
};

fn render_table(dialect: SqlDialect, cols: [ColumnDef; 9]) -> String {
    let mut create = Table::create();
    create
        .table("audit_demo")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key());
    for col in cols {
        create.col(col);
    }
    match dialect {
        SqlDialect::Sqlite => create.to_string(SqliteQueryBuilder),
        SqlDialect::MySql | SqlDialect::TiDb => create.to_string(MysqlQueryBuilder),
        SqlDialect::Postgres => create.to_string(PostgresQueryBuilder),
    }
}

#[test]
fn default_options_match_legacy_columns_across_all_dialects() {
    let defaults = AuditSchemaOptions::default();
    assert_eq!(defaults, AuditSchemaOptions::new());
    assert!(!defaults.is_nullable_actors());
    assert_eq!(defaults.actor_type_len(), MAX_ACTOR_TYPE_BYTES as u32);
    assert!(defaults.has_timestamp_defaults());

    for dialect in [
        SqlDialect::Sqlite,
        SqlDialect::MySql,
        SqlDialect::TiDb,
        SqlDialect::Postgres,
    ] {
        for kind in [
            ActorIdKind::BigInt,
            ActorIdKind::Uuid,
            ActorIdKind::Varchar(40),
        ] {
            assert_eq!(
                render_table(dialect, columns_with_options(dialect, kind, defaults)),
                render_table(dialect, columns(dialect, kind)),
                "{dialect:?} {kind:?}"
            );
            assert_eq!(
                render_table(
                    dialect,
                    columns_with_default_comments_and_options(dialect, kind, defaults),
                ),
                render_table(dialect, columns_with_default_comments(dialect, kind)),
                "{dialect:?} {kind:?}"
            );
            let comment = |name: &'static str| match name {
                "created_at" => Some("创建时刻"),
                "updated_by_type" => Some("更新人来源"),
                _ => None,
            };
            assert_eq!(
                render_table(
                    dialect,
                    columns_with_comments_and_options(dialect, kind, defaults, comment),
                ),
                render_table(dialect, columns_with_comments(dialect, kind, comment)),
                "{dialect:?} {kind:?}"
            );
        }
    }
}

fn assert_contains_all(sql: &str, snippets: &[&str]) {
    for snippet in snippets {
        assert!(sql.contains(snippet), "missing `{snippet}` in: {sql}");
    }
}

#[test]
fn nullable_actors_varchar32_and_no_timestamp_defaults_render_per_dialect() {
    let options = AuditSchemaOptions::new()
        .with_nullable_actors(true)
        .with_actor_type_len(32)
        .with_timestamp_defaults(false);
    assert!(options.is_nullable_actors());
    assert_eq!(options.actor_type_len(), 32);
    assert!(!options.has_timestamp_defaults());

    let sqlite_sql = render_table(
        SqlDialect::Sqlite,
        columns_with_options(SqlDialect::Sqlite, ActorIdKind::BigInt, options),
    );
    assert_contains_all(
        &sqlite_sql,
        &[
            "\"created_at\" TEXT NOT NULL,",
            "\"created_by_id\" INTEGER NULL,",
            "\"created_by_type\" VARCHAR(32) NULL,",
            "\"updated_at\" TEXT NOT NULL,",
            "\"updated_by_id\" INTEGER NULL,",
            "\"updated_by_type\" VARCHAR(32) NULL,",
            "\"deleted_at\" TEXT NULL,",
            "\"deleted_by_id\" INTEGER NULL,",
            "\"deleted_by_type\" VARCHAR(32) NULL",
        ],
    );
    assert!(!sqlite_sql.contains("DEFAULT"), "{sqlite_sql}");

    for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
        let sql = render_table(
            dialect,
            columns_with_default_comments_and_options(dialect, ActorIdKind::BigInt, options),
        );
        assert_contains_all(
            &sql,
            &[
                "`created_at` DATETIME(6) NOT NULL COMMENT '创建时间'",
                "`created_by_id` BIGINT NULL COMMENT '创建人 ID'",
                "`created_by_type` VARCHAR(32) NULL COMMENT '创建人类型'",
                "`updated_at` DATETIME(6) NOT NULL COMMENT '更新时间'",
                "`updated_by_id` BIGINT NULL COMMENT '更新人 ID'",
                "`updated_by_type` VARCHAR(32) NULL COMMENT '更新人类型'",
                "`deleted_by_type` VARCHAR(32) NULL COMMENT '删除人类型'",
            ],
        );
        assert!(!sql.contains("DEFAULT"), "{dialect:?}: {sql}");
    }

    let pg_sql = render_table(
        SqlDialect::Postgres,
        columns_with_default_comments_and_options(
            SqlDialect::Postgres,
            ActorIdKind::BigInt,
            options,
        ),
    );
    assert_contains_all(
        &pg_sql,
        &[
            "\"created_at\" TIMESTAMPTZ(6) NOT NULL,",
            "\"created_by_id\" BIGINT NULL,",
            "\"created_by_type\" VARCHAR(32) NULL,",
            "\"updated_at\" TIMESTAMPTZ(6) NOT NULL,",
            "\"updated_by_id\" BIGINT NULL,",
            "\"updated_by_type\" VARCHAR(32) NULL,",
            "\"deleted_by_type\" VARCHAR(32) NULL",
        ],
    );
    assert!(!pg_sql.contains("DEFAULT"), "{pg_sql}");
    assert!(!pg_sql.contains("COMMENT"), "{pg_sql}");
}

#[test]
fn individual_schema_options_change_only_their_target_columns() {
    let pg_nullable = render_table(
        SqlDialect::Postgres,
        columns_with_options(
            SqlDialect::Postgres,
            ActorIdKind::BigInt,
            AuditSchemaOptions::new().with_nullable_actors(true),
        ),
    );
    assert_contains_all(
        &pg_nullable,
        &[
            "\"created_at\" TIMESTAMPTZ(6) NOT NULL DEFAULT (CURRENT_TIMESTAMP)",
            "\"created_by_id\" BIGINT NULL,",
            "\"created_by_type\" VARCHAR(64) NULL,",
        ],
    );

    let mysql_width = render_table(
        SqlDialect::MySql,
        columns_with_options(
            SqlDialect::MySql,
            ActorIdKind::BigInt,
            AuditSchemaOptions::new().with_actor_type_len(32),
        ),
    );
    assert_contains_all(
        &mysql_width,
        &[
            "`created_by_id` BIGINT NOT NULL DEFAULT (0)",
            "`created_by_type` VARCHAR(32) NOT NULL DEFAULT ''",
            "`deleted_by_type` VARCHAR(32) NULL",
        ],
    );

    let tidb_no_ts = render_table(
        SqlDialect::TiDb,
        columns_with_options(
            SqlDialect::TiDb,
            ActorIdKind::BigInt,
            AuditSchemaOptions::new().with_timestamp_defaults(false),
        ),
    );
    assert_contains_all(
        &tidb_no_ts,
        &[
            "`created_at` DATETIME(6) NOT NULL,",
            "`updated_at` DATETIME(6) NOT NULL,",
            "`created_by_id` BIGINT NOT NULL DEFAULT 0",
            "`created_by_type` VARCHAR(64) NOT NULL DEFAULT ''",
        ],
    );
}

#[test]
fn custom_comments_with_options_render_on_mysql_and_ignore_on_sqlite() {
    let options = AuditSchemaOptions::new()
        .with_nullable_actors(true)
        .with_actor_type_len(1);
    let mysql_sql = render_table(
        SqlDialect::MySql,
        columns_with_comments_and_options(
            SqlDialect::MySql,
            ActorIdKind::BigInt,
            options,
            |name| match name {
                "created_by_type" => Some("来源标记"),
                _ => None,
            },
        ),
    );
    assert!(
        mysql_sql.contains("`created_by_type` VARCHAR(1) NULL COMMENT '来源标记'"),
        "{mysql_sql}"
    );
    assert!(!mysql_sql.contains("COMMENT '创建时间'"), "{mysql_sql}");

    let max_width = AuditSchemaOptions::new().with_actor_type_len(255);
    let sqlite_sql = render_table(
        SqlDialect::Sqlite,
        columns_with_comments_and_options(
            SqlDialect::Sqlite,
            ActorIdKind::BigInt,
            max_width,
            |_| Some("不应输出"),
        ),
    );
    assert!(
        sqlite_sql.contains("\"created_by_type\" VARCHAR(255) NOT NULL DEFAULT ''"),
        "{sqlite_sql}"
    );
    assert!(!sqlite_sql.contains("COMMENT"), "{sqlite_sql}");
}

#[test]
#[should_panic(expected = "audit actor_type_len must be in 1..=255")]
fn zero_actor_type_len_is_rejected() {
    let _ = AuditSchemaOptions::new().with_actor_type_len(0);
}

#[test]
#[should_panic(expected = "audit actor_type_len must be in 1..=255")]
fn oversized_actor_type_len_is_rejected() {
    let _ = AuditSchemaOptions::new().with_actor_type_len(256);
}

#[cfg(feature = "seaorm-sqlite")]
mod sqlite_runtime {
    use super::super::schema::backfill;
    use super::super::stamp::{from_micros, now};
    use super::super::DateTimeUtc;
    use super::*;
    use kxed_core::audit::{now_expr, timestamp_type};
    use sea_orm::sea_query::{Expr, ExprTrait, Query};
    use sea_orm::{
        ActiveModelTrait, ActiveValue::Set, ConnectionTrait, Database, EntityTrait, Value,
    };

    mod audit_record {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "audit_option_records")]
        pub struct Model {
            #[sea_orm(primary_key, auto_increment = false)]
            pub id: i64,
            pub title: String,
            pub created_at: DateTimeUtc,
            pub created_by_id: Option<i64>,
            pub created_by_type: Option<String>,
            pub updated_at: DateTimeUtc,
            pub updated_by_id: Option<i64>,
            pub updated_by_type: Option<String>,
            pub deleted_at: Option<DateTimeUtc>,
            pub deleted_by_id: Option<i64>,
            pub deleted_by_type: Option<String>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}
        impl ActiveModelBehavior for ActiveModel {}
    }

    fn record_with_null_actors(id: i64, title: &str, ts: DateTimeUtc) -> audit_record::ActiveModel {
        audit_record::ActiveModel {
            id: Set(id),
            title: Set(title.to_owned()),
            created_at: Set(ts),
            created_by_id: Set(None),
            created_by_type: Set(None),
            updated_at: Set(ts),
            updated_by_id: Set(None),
            updated_by_type: Set(None),
            deleted_at: Set(None),
            deleted_by_id: Set(None),
            deleted_by_type: Set(None),
        }
    }

    /// 可空操作者选项允许 SeaORM 实体写入 `Set(None)`；关闭时间默认值时省略时间列失败；默认非空模式继续拒绝 `Set(None)`。
    #[tokio::test]
    async fn sqlite_seaorm_nullable_actor_insert_succeeds_while_default_rejects_null() {
        let db_nullable = Database::connect("sqlite::memory:").await.unwrap();
        let options = AuditSchemaOptions::new()
            .with_nullable_actors(true)
            .with_actor_type_len(32)
            .with_timestamp_defaults(false);

        let mut create_nullable = Table::create();
        create_nullable
            .table("audit_option_records")
            .col(ColumnDef::new("id").big_integer().not_null().primary_key())
            .col(ColumnDef::new("title").string_len(64).not_null());
        for col in columns_with_options(SqlDialect::Sqlite, ActorIdKind::BigInt, options) {
            create_nullable.col(col);
        }
        db_nullable.execute(&create_nullable).await.unwrap();

        let ts = now();
        let inserted = record_with_null_actors(1, "seed-row", ts)
            .insert(&db_nullable)
            .await
            .unwrap();
        assert_eq!(
            (
                inserted.created_by_id,
                inserted.created_by_type.as_deref(),
                inserted.updated_by_id,
                inserted.updated_by_type.as_deref(),
            ),
            (None, None, None, None)
        );
        let loaded = audit_record::Entity::find_by_id(1)
            .one(&db_nullable)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded, inserted);

        let missing_timestamps = Query::insert()
            .into_table("audit_option_records")
            .columns(["id", "title"])
            .values_panic([2_i64.into(), "no-ts".into()])
            .to_owned();
        assert!(db_nullable.execute(&missing_timestamps).await.is_err());

        let db_strict = Database::connect("sqlite::memory:").await.unwrap();
        let mut create_strict = Table::create();
        create_strict
            .table("audit_option_records")
            .col(ColumnDef::new("id").big_integer().not_null().primary_key())
            .col(ColumnDef::new("title").string_len(64).not_null());
        for col in columns(SqlDialect::Sqlite, ActorIdKind::BigInt) {
            create_strict.col(col);
        }
        db_strict.execute(&create_strict).await.unwrap();

        let err = record_with_null_actors(1, "strict-null", ts)
            .insert(&db_strict)
            .await
            .expect_err("default non-nullable audit columns must reject NULL actors");
        assert!(err.to_string().contains("NOT NULL"), "{err}");
    }

    /// 毫秒对齐、整秒与普通微秒三种迁移时刻：按同一时刻绑定参数，等值命中存量行，keyset 游标不把它判为更大。
    #[tokio::test]
    async fn sqlite_backfill_matches_the_bound_timestamp_encoding() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        for micros in [
            1_700_000_000_123_000_i64,
            1_700_000_000_000_000,
            1_700_000_000_123_456,
        ] {
            let at = from_micros(micros);
            let table = format!("existing_{micros}");
            let create = Table::create()
                .table(table.clone())
                .col(ColumnDef::new("id").big_integer().not_null().primary_key())
                .to_owned();
            db.execute(&create).await.unwrap();
            let insert = Query::insert()
                .into_table(table.clone())
                .columns(["id"])
                .values_panic([1_i64.into()])
                .to_owned();
            db.execute(&insert).await.unwrap();

            backfill(&db, &table, ActorIdKind::BigInt, at)
                .await
                .unwrap();

            let matching = |condition: Expr| {
                Query::select()
                    .column("id")
                    .from(table.clone())
                    .and_where(condition)
                    .to_owned()
            };
            let equal = matching(Expr::col("created_at").eq(Value::from(at)));
            assert_eq!(db.query_all(&equal).await.unwrap().len(), 1, "{at}");
            let after = matching(Expr::col("updated_at").gt(Value::from(at)));
            assert!(db.query_all(&after).await.unwrap().is_empty(), "{at}");
        }
    }

    /// 默认值表达式里的 `'now'` 换成固定时刻，整秒、毫秒对齐与普通毫秒三种默认值都按绑定编码等值命中，keyset 不判为更大。
    #[tokio::test]
    async fn sqlite_whole_second_default_matches_the_bound_timestamp_encoding() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let expression = now_expr(SqlDialect::Sqlite);
        for (index, (instant, micros)) in [
            ("2023-11-14 22:13:20", 1_700_000_000_000_000_i64),
            ("2023-11-14 22:13:20.120", 1_700_000_000_120_000),
            ("2023-11-14 22:13:20.123", 1_700_000_000_123_000),
        ]
        .into_iter()
        .enumerate()
        {
            let fixed = expression.replace("'now'", &format!("'{instant}'"));
            assert_ne!(fixed, expression, "SQLite now expression must read 'now'");
            let table = format!("defaults_{index}");
            let create = Table::create()
                .table(table.clone())
                .col(ColumnDef::new("id").big_integer().not_null().primary_key())
                .col(
                    ColumnDef::new("created_at")
                        .custom(timestamp_type(SqlDialect::Sqlite).to_owned())
                        .not_null()
                        .default(Expr::cust(fixed)),
                )
                .to_owned();
            db.execute(&create).await.unwrap();
            let insert = Query::insert()
                .into_table(table.clone())
                .columns(["id"])
                .values_panic([1_i64.into()])
                .to_owned();
            db.execute(&insert).await.unwrap();
            let read = Query::select()
                .column("created_at")
                .from(table.clone())
                .to_owned();
            let row = db.query_one(&read).await.unwrap().unwrap();
            let at: DateTimeUtc = row.try_get("", "created_at").unwrap();
            assert_eq!(at, from_micros(micros));
            let matching = |condition: Expr| {
                Query::select()
                    .column("id")
                    .from(table.clone())
                    .and_where(condition)
                    .to_owned()
            };
            let equal = matching(Expr::col("created_at").eq(Value::from(at)));
            assert_eq!(db.query_all(&equal).await.unwrap().len(), 1, "{at}");
            let after = matching(Expr::col("created_at").gt(Value::from(at)));
            assert!(db.query_all(&after).await.unwrap().is_empty(), "{at}");
        }
    }
}
