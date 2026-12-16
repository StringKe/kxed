//! `AuditLogQuery` 的 `changes` JSON 载荷字段 SQL 下推：统一兼容 SQLite / MySQL / TiDB / PostgreSQL。

use sea_orm::sea_query::{Cond, Expr, ExprTrait, SelectStatement, SimpleExpr};
use sea_orm::{DatabaseBackend, DbErr};

/// 按 `changes` JSON 载荷字段筛选审计日志的条件：路径按 `.` 分段（仅允许 ASCII 字母、数字、`_`、`-`）。
/// 匹配时将标量值转为文本精确比较（`42` 与 `"42"` 均命中 `"42"`）；`allow_missing` 为真时一并保留字段缺失或为 `null` 的行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditPayloadFilter {
    pub path: String,
    pub values: Vec<String>,
    pub allow_missing: bool,
}

impl AuditPayloadFilter {
    /// 要求 `changes` 对应路径的值精确等于 `value`。
    pub fn eq(path: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            values: vec![value.into()],
            allow_missing: false,
        }
    }

    /// 要求 `changes` 对应路径的值命中 `values` 之一。
    pub fn is_in<V>(path: impl Into<String>, values: impl IntoIterator<Item = V>) -> Self
    where
        V: Into<String>,
    {
        Self {
            path: path.into(),
            values: values.into_iter().map(Into::into).collect(),
            allow_missing: false,
        }
    }

    /// 要求 `changes` 对应路径等于 `value`，或该字段不存在 / 为 `null`。
    pub fn eq_or_missing(path: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            values: vec![value.into()],
            allow_missing: true,
        }
    }

    /// 要求 `changes` 对应路径命中 `values` 之一，或该字段不存在 / 为 `null`。
    pub fn in_or_missing<V>(path: impl Into<String>, values: impl IntoIterator<Item = V>) -> Self
    where
        V: Into<String>,
    {
        Self {
            path: path.into(),
            values: values.into_iter().map(Into::into).collect(),
            allow_missing: true,
        }
    }
}

pub(super) fn apply_payload_filter(
    select: &mut SelectStatement,
    backend: DatabaseBackend,
    filter: &AuditPayloadFilter,
) -> Result<(), DbErr> {
    let segments = validate_path(&filter.path)?;
    let extracted = extract_text_expr(backend, &segments);
    let is_missing = missing_expr(backend, &segments);
    if filter.values.is_empty() {
        if filter.allow_missing {
            select.and_where(is_missing);
        } else {
            select.and_where(Expr::val(1).eq(0));
        }
        return Ok(());
    }
    let matched = match_expr(backend, extracted, &segments, &filter.values);
    if filter.allow_missing {
        select.cond_where(Cond::any().add(is_missing).add(matched));
    } else {
        select.and_where(matched);
    }
    Ok(())
}

fn validate_path(path: &str) -> Result<Vec<&str>, DbErr> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(DbErr::Custom(
            "audit payload filter path must not be empty".to_owned(),
        ));
    }
    let segments: Vec<&str> = trimmed.split('.').collect();
    if segments.iter().any(|seg| {
        seg.is_empty()
            || !seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    }) {
        return Err(DbErr::Custom(format!(
            "audit payload filter path `{path}` contains unsupported characters"
        )));
    }
    Ok(segments)
}

fn json_path(segments: &[&str]) -> String {
    let mut out = String::from("$");
    for seg in segments {
        out.push('.');
        out.push_str(seg);
    }
    out
}

fn extract_text_expr(backend: DatabaseBackend, segments: &[&str]) -> SimpleExpr {
    match backend {
        DatabaseBackend::Sqlite => {
            let path = json_path(segments);
            Expr::cust(format!("CAST(json_extract(changes, '{path}') AS TEXT)"))
        }
        DatabaseBackend::MySql => {
            let path = json_path(segments);
            Expr::cust(format!("JSON_UNQUOTE(JSON_EXTRACT(changes, '{path}'))"))
        }
        DatabaseBackend::Postgres => {
            let pg_array = segments
                .iter()
                .map(|seg| format!("'{seg}'"))
                .collect::<Vec<_>>()
                .join(", ");
            Expr::cust(format!("(changes::jsonb #>> ARRAY[{pg_array}])"))
        }
        _ => {
            let path = json_path(segments);
            Expr::cust(format!("CAST(json_extract(changes, '{path}') AS TEXT)"))
        }
    }
}

fn missing_expr(backend: DatabaseBackend, segments: &[&str]) -> SimpleExpr {
    match backend {
        DatabaseBackend::MySql => {
            let path = json_path(segments);
            Expr::cust(format!(
                "(JSON_EXTRACT(changes, '{path}') IS NULL OR JSON_TYPE(JSON_EXTRACT(changes, '{path}')) = 'NULL')"
            ))
        }
        _ => extract_text_expr(backend, segments).is_null(),
    }
}

fn match_expr(
    backend: DatabaseBackend,
    extracted: SimpleExpr,
    segments: &[&str],
    values: &[String],
) -> SimpleExpr {
    let in_values = if values.len() == 1 {
        extracted.eq(values[0].as_str())
    } else {
        extracted.is_in(values.iter().map(String::as_str))
    };
    match backend {
        // MySQL/TiDB 的 JSON_UNQUOTE(JSON_EXTRACT(..., path)) 对 JSON null 返回字符串 "null"，需显式排除 NULL 类型。
        DatabaseBackend::MySql => {
            let path = json_path(segments);
            let not_json_null = Expr::cust(format!(
                "(JSON_EXTRACT(changes, '{path}') IS NOT NULL AND JSON_TYPE(JSON_EXTRACT(changes, '{path}')) <> 'NULL')"
            ));
            not_json_null.and(in_values)
        }
        _ => in_values,
    }
}
