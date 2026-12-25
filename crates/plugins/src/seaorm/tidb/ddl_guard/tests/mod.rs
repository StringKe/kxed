use super::{
    DEFAULT_DUPLICATE_SAMPLE_LIMIT, build_mysql_add_index_ddl, drop_index_if_exists, ensure_index,
    ensure_index_with_comment, index_exists, reject_duplicates,
};
use crate::seaorm::SqlDialect;
use crate::seaorm::audit::{columns_with_comments, columns_with_default_comments};
use kxed_core::audit::ActorIdKind;
use sea_orm::sea_query::{MysqlQueryBuilder, Table};

#[test]
fn build_mysql_add_index_ddl_escapes_comments_and_rejects_bad_identifiers() {
    let sql = build_mysql_add_index_ddl(
        "ig_orders",
        "uk_ig_orders_no",
        &["target_id", "order_no"],
        true,
        Some("订单唯一键 'strict'"),
    )
    .unwrap();
    assert_eq!(
        sql,
        "ALTER TABLE `ig_orders` ADD UNIQUE INDEX `uk_ig_orders_no` (`target_id`, `order_no`) COMMENT '订单唯一键 ''strict'''"
    );

    assert!(build_mysql_add_index_ddl("bad;drop", "idx_a", &["id"], false, None).is_err());
    assert!(build_mysql_add_index_ddl("ok_tbl", "idx_a", &[], false, None).is_err());
}

#[test]
fn audit_columns_with_comments_renders_mysql_comments_and_skips_sqlite() {
    let mut mysql_stmt = Table::create();
    mysql_stmt.table("demo_orders");
    for col in columns_with_default_comments(SqlDialect::TiDb, ActorIdKind::BigInt) {
        mysql_stmt.col(col);
    }
    let mysql_sql = mysql_stmt.to_string(MysqlQueryBuilder);
    assert!(mysql_sql.contains("COMMENT '创建时间'"), "{mysql_sql}");
    assert!(mysql_sql.contains("COMMENT '软删除时间'"), "{mysql_sql}");

    let custom = columns_with_comments(SqlDialect::MySql, ActorIdKind::BigInt, |name| match name {
        "created_at" => Some("自定义创建时刻"),
        _ => None,
    });
    let mut custom_stmt = Table::create();
    custom_stmt.table("demo_custom");
    for col in custom {
        custom_stmt.col(col);
    }
    let custom_sql = custom_stmt.to_string(MysqlQueryBuilder);
    assert!(
        custom_sql.contains("COMMENT '自定义创建时刻'"),
        "{custom_sql}"
    );
    assert!(!custom_sql.contains("COMMENT '更新时间'"), "{custom_sql}");
}

#[cfg(any(feature = "seaorm-sqlite", feature = "seaorm-postgres"))]
mod ownership;

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_ddl_guard_index_lifecycle_and_duplicate_rejection() {
    use sea_orm::{ConnectionTrait, Database};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared("CREATE TABLE e4_items (id INTEGER PRIMARY KEY, tenant TEXT, code TEXT)")
        .await
        .unwrap();

    assert!(
        !index_exists(&db, "e4_items", "idx_e4_tenant_code")
            .await
            .unwrap()
    );
    ensure_index_with_comment(
        &db,
        "e4_items",
        "idx_e4_tenant_code",
        &["tenant", "code"],
        false,
        Some("租户编码索引"),
    )
    .await
    .unwrap();
    assert!(
        index_exists(&db, "e4_items", "idx_e4_tenant_code")
            .await
            .unwrap()
    );
    assert!(
        drop_index_if_exists(&db, "e4_items", "idx_e4_tenant_code")
            .await
            .unwrap()
    );
    assert!(
        !drop_index_if_exists(&db, "e4_items", "idx_e4_tenant_code")
            .await
            .unwrap()
    );

    // 含 NULL 的重复行允许建唯一键；非空重复组必须被 reject_duplicates 拦截并返回样例。
    db.execute_unprepared(
        "INSERT INTO e4_items (id, tenant, code) VALUES \
         (1, 't1', NULL), (2, 't1', NULL), (3, 't1', 'A'), (4, 't1', 'A')",
    )
    .await
    .unwrap();
    let err = ensure_index(
        &db,
        "e4_items",
        "uk_e4_tenant_code",
        &["tenant", "code"],
        true,
    )
    .await
    .expect_err("duplicate non-null keys must be rejected");
    let msg = err.to_string();
    assert!(msg.contains("t1|A x2"), "{msg}");
    assert!(
        !index_exists(&db, "e4_items", "uk_e4_tenant_code")
            .await
            .unwrap()
    );

    db.execute_unprepared("DELETE FROM e4_items WHERE id = 4")
        .await
        .unwrap();
    reject_duplicates(
        &db,
        "e4_items",
        "uk_e4_tenant_code",
        &["tenant", "code"],
        DEFAULT_DUPLICATE_SAMPLE_LIMIT,
    )
    .await
    .unwrap();
    ensure_index(
        &db,
        "e4_items",
        "uk_e4_tenant_code",
        &["tenant", "code"],
        true,
    )
    .await
    .unwrap();
    assert!(
        index_exists(&db, "e4_items", "uk_e4_tenant_code")
            .await
            .unwrap()
    );
}

#[cfg(feature = "seaorm-mysql")]
#[tokio::test]
#[ignore = "需要设置 KXED_TEST_SEAORM_DATABASE_URL 指向真实 TiDB/MySQL 实例"]
async fn tidb_ddl_guard_and_audit_column_comments_end_to_end() {
    use sea_orm::{ConnectionTrait, Database, Statement};

    let url = std::env::var("KXED_TEST_SEAORM_DATABASE_URL")
        .expect("set KXED_TEST_SEAORM_DATABASE_URL to TiDB/MySQL");
    let db = Database::connect(&url).await.expect("connect TiDB");

    let table = "e4_tidb_guard_demo";
    db.execute_unprepared(&format!("DROP TABLE IF EXISTS `{table}`"))
        .await
        .unwrap();

    // 1. 使用 audit::columns_with_default_comments 在真实 TiDB 建表并回读中文列注释。
    let mut create = Table::create();
    create
        .table(sea_orm::sea_query::Alias::new(table))
        .col(
            sea_orm::sea_query::ColumnDef::new(sea_orm::sea_query::Alias::new("id"))
                .big_integer()
                .not_null()
                .primary_key(),
        )
        .col(
            sea_orm::sea_query::ColumnDef::new(sea_orm::sea_query::Alias::new("tenant"))
                .string_len(64)
                .null(),
        )
        .col(
            sea_orm::sea_query::ColumnDef::new(sea_orm::sea_query::Alias::new("code"))
                .string_len(64)
                .null(),
        );
    for col in columns_with_default_comments(SqlDialect::TiDb, ActorIdKind::BigInt) {
        create.col(col);
    }
    db.execute_unprepared(&create.to_string(MysqlQueryBuilder))
        .await
        .unwrap();

    let comment_row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "SELECT column_comment AS c FROM information_schema.columns \
                 WHERE table_schema = DATABASE() AND table_name = '{table}' AND column_name = 'created_at'"
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(comment_row.try_get::<String>("", "c").unwrap(), "创建时间");

    // 2. 索引不存在 -> 建普通索引（带中文注释）-> 验证注释 -> 列序漂移自动重建 -> 唯一键查重拦截 -> 清重后升级唯一键 -> 幂等删除。
    assert!(!index_exists(&db, table, "idx_e4_tc").await.unwrap());
    ensure_index_with_comment(
        &db,
        table,
        "idx_e4_tc",
        &["code", "tenant"],
        false,
        Some("旧顺序索引"),
    )
    .await
    .unwrap();
    assert!(index_exists(&db, table, "idx_e4_tc").await.unwrap());

    db.execute_unprepared(&format!(
        "INSERT INTO `{table}` (id, tenant, code) VALUES (1, 't1', 'dup'), (2, 't1', 'dup')"
    ))
    .await
    .unwrap();
    let dup_err = ensure_index_with_comment(
        &db,
        table,
        "idx_e4_tc",
        &["tenant", "code"],
        true,
        Some("租户编码唯一键"),
    )
    .await
    .expect_err("duplicate must block unique index");
    assert!(dup_err.to_string().contains("t1|dup x2"), "{dup_err}");

    db.execute_unprepared(&format!("DELETE FROM `{table}` WHERE id = 2"))
        .await
        .unwrap();
    ensure_index_with_comment(
        &db,
        table,
        "idx_e4_tc",
        &["tenant", "code"],
        true,
        Some("租户编码唯一键"),
    )
    .await
    .unwrap();
    // 再次调用完全幂等。
    ensure_index_with_comment(
        &db,
        table,
        "idx_e4_tc",
        &["tenant", "code"],
        true,
        Some("租户编码唯一键"),
    )
    .await
    .unwrap();

    let idx_comment_row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "SELECT MAX(index_comment) AS c, CAST(MAX(non_unique) AS SIGNED) AS nu \
                 FROM information_schema.statistics \
                 WHERE table_schema = DATABASE() AND table_name = '{table}' AND index_name = 'idx_e4_tc'"
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        idx_comment_row.try_get::<String>("", "c").unwrap(),
        "租户编码唯一键"
    );
    assert_eq!(idx_comment_row.try_get::<i64>("", "nu").unwrap(), 0);

    assert!(drop_index_if_exists(&db, table, "idx_e4_tc").await.unwrap());
    assert!(!drop_index_if_exists(&db, table, "idx_e4_tc").await.unwrap());

    db.execute_unprepared(&format!("DROP TABLE IF EXISTS `{table}`"))
        .await
        .unwrap();
}
