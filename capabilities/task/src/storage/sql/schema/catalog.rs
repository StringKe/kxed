use super::{builds, ADDED_INDEXES};
use crate::storage::sql::control::CONTROL;
use crate::storage::sql::driver::{Driver, Index};
use crate::storage::TaskStoreError;
use kxed_core::audit::{actor_id_type, timestamp_type, ActorIdKind, SqlDialect, AUDIT_COLUMNS};
use sea_orm::sea_query::{Expr, Query};
use sea_orm::{ConnectionTrait, Statement};
use std::collections::HashMap;

const TABLES: &str = "'kxed_task_records', 'kxed_cron_schedules', 'kxed_cron_occurrences', 'kxed_task_graphs', 'kxed_task_graph_children'";
const INDEXES: &str = "'kxed_task_idempotency', 'kxed_task_due', 'kxed_task_retention', 'kxed_cron_due', 'kxed_cron_expiry'";
/// 表级幂等约束加完整 lease、expiry 索引的表同样可用；在已有大表上增删索引会长时间阻塞写入。
/// 这类表的 due 索引收录全部记录且以 namespace 开头，格式扫描本就只读本 namespace，不补建格式索引。
const WIDE_INDEXES: &str =
    "'kxed_task_due', 'kxed_task_lease', 'kxed_task_expiry', 'kxed_cron_due', 'kxed_cron_expiry'";
const AUDITED: [&str; 5] = [
    "kxed_task_records",
    "kxed_cron_schedules",
    "kxed_cron_occurrences",
    "kxed_task_graphs",
    "kxed_task_graph_children",
];

/// 晚于建表加入 `kxed_task_records` 的整数列，启动时在已有表上补齐。
pub(super) const RECORD_COLUMNS: [&str; 7] = [
    "cp_generation",
    "cp_attempt",
    "cp_sequence",
    "unexplained",
    "dead_unix_ms",
    "priority",
    "exclusive_mode",
];

/// 后缀由 `_millis` 改为 `_ms` 的列（旧名, 现名）。迁移不改列名：表上还有旧列时补列会让新旧两列并存，读写又找不到现名列，只能拒绝启动。
const RENAMED_COLUMNS: [(&str, &str); 2] = [
    ("due_unix_millis", "due_unix_ms"),
    ("dead_unix_millis", "dead_unix_ms"),
];

/// `kxed_task_control` 上同样改过名的列（旧名, 现名）。
pub(in crate::storage::sql) const RENAMED_CONTROL_COLUMN: (&str, &str) =
    ("until_unix_millis", "until_unix_ms");

/// 表上还留着改名前的列：写一条点名表与旧列的 error 日志，返回 `SchemaMismatch`。
pub(in crate::storage::sql) fn renamed_column(
    table: &str,
    (column, current): (&str, &str),
) -> TaskStoreError {
    tracing::error!(
        table,
        column,
        renamed = current,
        "task storage table {table} still has the column {column} from before it was renamed {current}: stop every process and rename it as described in docs/UPGRADING.md#duration-suffixes before starting this version"
    );
    TaskStoreError::SchemaMismatch
}

/// 晚于建表加入 `kxed_task_records` 的可空列：互斥键，没有互斥要求的记录为 NULL。
pub(super) const EXCLUSIVE_COLUMN: &str = "exclusive_key";

/// 晚于建表加入 `kxed_task_records` 的可空列：提交时的 trace 上下文，定长 25 字节。
pub(super) const TRACE_COLUMN: &str = "trace_parent";

pub(super) fn trace_type(dialect: SqlDialect) -> &'static str {
    match dialect {
        SqlDialect::Postgres => "BYTEA",
        _ => "BINARY(25)",
    }
}

pub(super) struct Catalog {
    pub(super) objects: bool,
    /// 表与其余索引齐全时仍缺的后加索引与所在的表。
    pub(super) indexes: Vec<(&'static str, &'static Index)>,
    /// 已存在的表上缺少的审计列与后加整数列；尚未建立的表随建表带上全部列。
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
        .map_err(crate::storage::backend::unavailable)?
        .ok_or(TaskStoreError::Unavailable)?;
    let count = |column| {
        row.try_get::<i64>("", column)
            .map_err(crate::storage::backend::unavailable)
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
        .chain(RENAMED_COLUMNS.map(|(old, _)| old))
        .chain([RENAMED_CONTROL_COLUMN.0])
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
        .map_err(crate::storage::backend::unavailable)?
    {
        let text = |column| {
            row.try_get::<String>("", column)
                .map_err(crate::storage::backend::unavailable)
        };
        found.insert(
            (text("table_name")?, text("column_name")?),
            text("column_type")?,
        );
    }
    // 控制表在其余表补列与补索引之后才建或核对，旧列要在这里一并拦下，否则 MySQL 与 TiDB 上已隐式提交的 DDL 收不回。
    if found.contains_key(&(CONTROL.to_owned(), RENAMED_CONTROL_COLUMN.0.to_owned())) {
        return Err(renamed_column(CONTROL, RENAMED_CONTROL_COLUMN));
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
            if let Some(renamed) = RENAMED_COLUMNS
                .into_iter()
                .find(|(old, _)| found.contains_key(&key(old)))
            {
                return Err(renamed_column(table, renamed));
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
        "VARCHAR(32)".to_owned()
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
