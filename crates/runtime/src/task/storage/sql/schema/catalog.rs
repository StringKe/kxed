use super::{builds, ADDED_INDEXES};
use crate::task::storage::sql::control::CONTROL;
use crate::task::storage::sql::driver::{Driver, Index};
use crate::task::storage::TaskStoreError;
use kxed_core::audit::{actor_id_type, timestamp_type, ActorIdKind, SqlDialect, AUDIT_COLUMNS};
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ConnectionTrait, Statement};
use std::collections::HashMap;

const TABLES: &str = "'kxed_task_records', 'kxed_cron_schedules', 'kxed_cron_occurrences', 'kxed_task_graphs', 'kxed_task_graph_children'";
const INDEXES: &str = "'kxed_task_idempotency', 'kxed_task_due', 'kxed_task_retention', 'kxed_cron_due', 'kxed_cron_expiry'";
/// 表级幂等约束加完整 lease、expiry 索引的表结构同样可用（其 due 索引已收录本命名空间全部记录，跳过补充格式索引以避免大表锁阻塞）。
const WIDE_INDEXES: &str =
    "'kxed_task_due', 'kxed_task_lease', 'kxed_task_expiry', 'kxed_cron_due', 'kxed_cron_expiry'";
const AUDITED: [&str; 5] = [
    "kxed_task_records",
    "kxed_cron_schedules",
    "kxed_cron_occurrences",
    "kxed_task_graphs",
    "kxed_task_graph_children",
];

/// 启动初始化时在已存在表上检测并按需补齐的扩展整型列。
pub(super) const RECORD_COLUMNS: [&str; 7] = [
    "cp_generation",
    "cp_attempt",
    "cp_sequence",
    "unexplained",
    "dead_unix_ms",
    "priority",
    "exclusive_mode",
];

/// 不受支持的毫秒时间列名及对应现行列名；检测到不支持列时直接拒绝启动。
const UNSUPPORTED_COLUMNS: [(&str, &str); 2] = [
    ("due_unix_millis", "due_unix_ms"),
    ("dead_unix_millis", "dead_unix_ms"),
];

/// `kxed_task_control` 上不受支持的时间列名及对应现行列名。
pub(in crate::task::storage::sql) const UNSUPPORTED_CONTROL_COLUMN: (&str, &str) =
    ("until_unix_millis", "until_unix_ms");

/// 检测到不支持的列名时写 error 日志并返回 `SchemaMismatch`。
pub(in crate::task::storage::sql) fn unsupported_column(
    table: &str,
    (column, current): (&str, &str),
) -> TaskStoreError {
    tracing::error!(
        table,
        column,
        expected = current,
        "task storage table {table} still has the column {column} from before it was renamed {current}: stop every process and rename the column to {current} before starting this version"
    );
    TaskStoreError::SchemaMismatch
}

/// `kxed_task_records` 上的可空互斥键扩展列（无互斥要求时为 NULL）。
pub(super) const EXCLUSIVE_COLUMN: &str = "exclusive_key";

/// `kxed_task_records` 上的可空定长 25 字节 trace 上下文扩展列。
pub(super) const TRACE_COLUMN: &str = "trace_parent";

pub(super) fn trace_type(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::Postgres => "BYTEA",
        _ => "BINARY(25)",
    }
}

pub(super) struct Catalog {
    pub(super) objects: bool,
    /// 表与基础索引齐全时仍缺失的扩展索引及所在表。
    pub(super) indexes: Vec<(&'static str, &'static Index)>,
    /// 已存在表缺失的审计列与扩展列；新建表在建表语句中一次建齐。
    pub(super) missing: Vec<(&'static str, &'static str)>,
}

impl Catalog {
    pub(super) fn complete(&self) -> bool {
        self.objects && self.indexes.is_empty() && self.missing.is_empty()
    }

    pub(super) fn lacks(&self, index: &Index) -> bool {
        self.indexes
            .iter()
            .any(|(_, missing)| missing.name == index.name)
    }
}

/// 已有审计列的类型与配置不符时返回 `SchemaMismatch`，调用方不得再执行任何 DDL。
pub(super) async fn inspect(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<Catalog, TaskStoreError> {
    let (objects, indexes) = objects(database, driver).await?;
    Ok(Catalog {
        objects,
        indexes,
        missing: missing_columns(database, driver, kind).await?,
    })
}

async fn objects(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
) -> Result<(bool, Vec<(&'static str, &'static Index)>), TaskStoreError> {
    // 已有 schema 上的 CREATE INDEX IF NOT EXISTS 仍会锁表，扩容时必须避开 DDL。
    let mut query = Query::select()
        .expr_as(
            Expr::cust(format!("({})", driver.catalog(TABLES, INDEXES))),
            "narrow_count",
        )
        .expr_as(
            Expr::cust(format!("({})", driver.catalog(TABLES, WIDE_INDEXES))),
            "wide_count",
        )
        .to_owned();
    for (_, index) in ADDED_INDEXES {
        let name = format!("'{}'", index.name);
        query.expr_as(
            Expr::cust(format!("({})", driver.catalog(TABLES, &name))),
            index.name,
        );
    }
    let row = database
        .query_one(&query)
        .await
        .map_err(crate::task::storage::backend::unavailable)?
        .ok_or(TaskStoreError::Unavailable)?;
    let count = |column| {
        row.try_get::<i64>("", column)
            .map_err(crate::task::storage::backend::unavailable)
    };
    let narrow = count("narrow_count")? == 10;
    let wide = count("wide_count")? == 10;
    let mut missing = Vec::new();
    if narrow && !wide {
        for (table, index) in ADDED_INDEXES {
            if builds(driver, index) && count(index.name)? != 6 {
                missing.push((table, index));
            }
        }
    }
    Ok((narrow || wide, missing))
}

async fn missing_columns(
    database: &impl ConnectionTrait,
    driver: &dyn Driver,
    kind: ActorIdKind,
) -> Result<Vec<(&'static str, &'static str)>, TaskStoreError> {
    let probed: Vec<&str> = AUDIT_COLUMNS
        .into_iter()
        .chain(RECORD_COLUMNS)
        .chain([TRACE_COLUMN, EXCLUSIVE_COLUMN, "namespace"])
        .chain(UNSUPPORTED_COLUMNS.map(|(unsupported, _)| unsupported))
        .chain([UNSUPPORTED_CONTROL_COLUMN.0])
        .collect();
    let tables: Vec<&str> = AUDITED.into_iter().chain([CONTROL]).collect();
    let statement = Statement::from_string(
        database.get_database_backend(),
        driver.columns(&tables, &probed),
    );
    let mut found = HashMap::new();
    for row in database
        .query_all_raw(statement)
        .await
        .map_err(crate::task::storage::backend::unavailable)?
    {
        let text = |column| {
            row.try_get::<String>("", column)
                .map_err(crate::task::storage::backend::unavailable)
        };
        found.insert(
            (text("table_name")?, text("column_name")?),
            text("column_type")?,
        );
    }
    // 在对其余表执行补列与补索引前先行校验控制表列名，避免 MySQL 与 TiDB 隐式提交部分 DDL 后中断。
    if found.contains_key(&(CONTROL.to_owned(), UNSUPPORTED_CONTROL_COLUMN.0.to_owned())) {
        return Err(unsupported_column(CONTROL, UNSUPPORTED_CONTROL_COLUMN));
    }
    let dialect = driver.dialect().audit;
    let mut missing = Vec::new();
    for table in AUDITED {
        let key = |column: &str| (table.to_owned(), column.to_owned());
        if !found.contains_key(&key("namespace")) {
            continue;
        }
        // 只看是否存在：TiDB 把 BIGINT 报告成 bigint(20)，比对类型只会误判。
        if table == "kxed_task_records" {
            if let Some(pair) = UNSUPPORTED_COLUMNS
                .into_iter()
                .find(|(unsupported, _)| found.contains_key(&key(unsupported)))
            {
                return Err(unsupported_column(table, pair));
            }
            let nullable = [TRACE_COLUMN, EXCLUSIVE_COLUMN];
            for column in RECORD_COLUMNS.into_iter().chain(nullable) {
                if !found.contains_key(&key(column)) {
                    missing.push((table, column));
                }
            }
        }
        for column in AUDIT_COLUMNS {
            let expected = reported_type(dialect, &declared_type(dialect, kind, column));
            match found.get(&key(column)) {
                None => missing.push((table, column)),
                Some(actual) if actual.eq_ignore_ascii_case(&expected) => {}
                Some(actual) => {
                    tracing::error!(
                        table,
                        column,
                        actual = %actual,
                        expected = %expected,
                        "task storage audit column type does not match the configured actor id kind"
                    );
                    return Err(TaskStoreError::SchemaMismatch);
                }
            }
        }
    }
    Ok(missing)
}

pub(super) fn declared_type(dialect: SqlDialect, kind: ActorIdKind, column: &str) -> String {
    if column.ends_with("_at") {
        timestamp_type(dialect).to_owned()
    } else if column.ends_with("_by_id") {
        actor_id_type(dialect, kind)
    } else {
        format!("VARCHAR({})", kxed_core::audit::MAX_ACTOR_TYPE_BYTES)
    }
}

/// PostgreSQL 的 `format_type` 报告规范名，其余数据库报告声明时的写法。
fn reported_type(dialect: SqlDialect, declared: &str) -> String {
    let declared = declared.to_ascii_lowercase();
    if dialect != SqlDialect::Postgres {
        return declared;
    }
    if let Some(precision) = declared.strip_prefix("timestamptz") {
        return format!("timestamp{precision} with time zone");
    }
    match declared.strip_prefix("varchar") {
        Some(length) => format!("character varying{length}"),
        None => declared,
    }
}
