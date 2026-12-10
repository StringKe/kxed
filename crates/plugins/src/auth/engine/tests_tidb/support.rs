use super::dataset::ParityRow;
use crate::auth::engine::filter::SqlFilterPlan;
use sea_orm::sea_query::{Alias, MysqlQueryBuilder, Query};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};
use std::collections::BTreeSet;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_TIDB_URL: &str = "mysql://root@127.0.0.1:4000";
static DB_NONCE: AtomicU64 = AtomicU64::new(0);

fn tidb_base_url() -> String {
    std::env::var("KXED_TEST_TIDB_URL")
        .unwrap_or_else(|_| DEFAULT_TIDB_URL.to_owned())
        .trim_end_matches('/')
        .to_owned()
}

fn next_temp_db_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = DB_NONCE.fetch_add(1, Ordering::Relaxed);
    format!("test_kxed_authz_r{}_{}_{}", std::process::id(), nanos, seq)
}

/// 创建独立临时库、执行测试并在返回或 panic 后无条件清理临时库。
pub(super) async fn with_temp_tidb<F, Fut>(f: F)
where
    F: FnOnce(DatabaseConnection, String) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let base_url = tidb_base_url();
    let db_name = next_temp_db_name();

    let admin_conn = Database::connect(&base_url)
        .await
        .unwrap_or_else(|err| panic!("无法连接本机 TiDB/MySQL ({base_url}): {err}"));

    let ver_row = admin_conn
        .query_one_raw(Statement::from_string(
            DbBackend::MySql,
            "SELECT VERSION() AS ver, @@collation_server AS col".to_owned(),
        ))
        .await
        .expect("查询 TiDB/MySQL 版本失败")
        .expect("VERSION() 应返回一行");
    let server_version: String = ver_row.try_get("", "ver").unwrap_or_default();
    let server_collation: String = ver_row.try_get("", "col").unwrap_or_default();
    println!(
        "[tidb-parity] server={server_version} collation_server={server_collation} temp_db={db_name}"
    );

    admin_conn
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("CREATE DATABASE `{db_name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_bin"),
        ))
        .await
        .unwrap_or_else(|err| panic!("创建临时库 `{db_name}` 失败: {err}"));

    let db_url = format!("{base_url}/{db_name}");
    let db_name_for_task = db_name.clone();
    // 通过 tokio::spawn 隔离 panic，保证无论成功或失败都能执行 DROP DATABASE。
    let outcome = tokio::spawn(async move {
        let db = Database::connect(&db_url)
            .await
            .unwrap_or_else(|err| panic!("连接临时库 `{db_name_for_task}` 失败: {err}"));
        f(db, db_name_for_task).await;
    })
    .await;

    let drop_res = admin_conn
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("DROP DATABASE IF EXISTS `{db_name}`"),
        ))
        .await;
    if let Err(err) = drop_res {
        eprintln!("[tidb-parity] 警告：清理临时库 `{db_name}` 失败: {err}");
    } else {
        println!("[tidb-parity] dropped temp_db={db_name}");
    }

    if let Err(join_err) = outcome {
        if join_err.is_panic() {
            std::panic::resume_unwind(join_err.into_panic());
        }
        panic!("测试任务异常中止: {join_err}");
    }
}

pub(super) async fn seed_records_table(db: &DatabaseConnection, rows: &[ParityRow]) {
    db.execute_raw(Statement::from_string(
        DbBackend::MySql,
        r#"CREATE TABLE records (
            id BIGINT PRIMARY KEY,
            tenant_id VARCHAR(64) NOT NULL,
            owner_id VARCHAR(64) NOT NULL,
            scope VARCHAR(64) NOT NULL,
            region VARCHAR(64) NOT NULL,
            amount BIGINT NOT NULL,
            locked BOOLEAN NOT NULL,
            reviewer_tag VARCHAR(64) NULL,
            audit_level BIGINT NULL
        ) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin"#
            .to_owned(),
    ))
    .await
    .expect("创建 records 表失败");

    for r in rows {
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::MySql,
            "INSERT INTO records (id, tenant_id, owner_id, scope, region, amount, locked, reviewer_tag, audit_level) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vec![
                r.id.into(),
                r.tenant_id.into(),
                r.owner_id.into(),
                r.scope.into(),
                r.region.into(),
                r.amount.into(),
                r.locked.into(),
                r.reviewer_tag.map(str::to_owned).into(),
                r.audit_level.into(),
            ],
        ))
        .await
        .expect("写入 records 数据失败");
    }
}

pub(super) async fn query_tidb_ids(
    db: &DatabaseConnection,
    sql_plan: &SqlFilterPlan,
    all_rows: &[ParityRow],
) -> (BTreeSet<i64>, String) {
    match sql_plan {
        SqlFilterPlan::AlwaysAllow => (
            all_rows.iter().map(|r| r.id).collect(),
            "<AlwaysAllow>".to_owned(),
        ),
        SqlFilterPlan::AlwaysDeny => (BTreeSet::new(), "<AlwaysDeny>".to_owned()),
        SqlFilterPlan::Condition(cond) => {
            let (sql, values) = Query::select()
                .column(Alias::new("id"))
                .from(Alias::new("records"))
                .cond_where(cond.clone())
                .build(MysqlQueryBuilder);
            let qrows = db
                .query_all_raw(Statement::from_sql_and_values(
                    DbBackend::MySql,
                    sql.clone(),
                    values.0,
                ))
                .await
                .unwrap_or_else(|err| panic!("TiDB 执行 SQL 失败: {err}\nSQL: {sql}"));
            let ids = qrows
                .into_iter()
                .map(|row| row.try_get::<i64>("", "id").unwrap())
                .collect();
            (ids, sql)
        }
    }
}
