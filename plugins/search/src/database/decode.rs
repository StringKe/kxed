use kxed_plugin_seaorm::sea_orm::{DbErr, FromQueryResult, QueryResult};
use serde_json::Value;

#[derive(Clone, Copy, Debug)]
pub(super) enum CellKind {
    Integer,
    Float,
    Text,
    /// 维度字段的列类型由业务表决定，按常见标量类型依次尝试。
    Any,
}

pub(super) fn cell(row: &QueryResult, column: &str, kind: CellKind) -> Result<Value, DbErr> {
    match kind {
        CellKind::Integer => row
            .try_get::<Option<i64>>("", column)
            .map(|value| value.map_or(Value::Null, Value::from)),
        CellKind::Float => row
            .try_get::<Option<f64>>("", column)
            .map(|value| value.map_or(Value::Null, Value::from)),
        CellKind::Text => row
            .try_get::<Option<String>>("", column)
            .map(|value| value.map_or(Value::Null, Value::from)),
        CellKind::Any => any(row, column),
    }
}

/// sqlx 严格按列类型解码，类型不符时返回错误，因此逐个尝试；都不符时交给 SeaORM 的 JSON 解码。
fn any(row: &QueryResult, column: &str) -> Result<Value, DbErr> {
    if let Ok(value) = row.try_get::<Option<i64>>("", column) {
        return Ok(value.map_or(Value::Null, Value::from));
    }
    if let Ok(value) = row.try_get::<Option<i32>>("", column) {
        return Ok(value.map_or(Value::Null, Value::from));
    }
    if let Ok(value) = row.try_get::<Option<i16>>("", column) {
        return Ok(value.map_or(Value::Null, Value::from));
    }
    if let Ok(value) = row.try_get::<Option<f64>>("", column) {
        return Ok(value.map_or(Value::Null, Value::from));
    }
    if let Ok(value) = row.try_get::<Option<String>>("", column) {
        return Ok(value.map_or(Value::Null, Value::from));
    }
    if let Ok(value) = row.try_get::<Option<bool>>("", column) {
        return Ok(value.map_or(Value::Null, Value::from));
    }
    let object = Value::from_query_result(row, "")?;
    Ok(object.get(column).cloned().unwrap_or(Value::Null))
}

/// 原生 SQL 的列名与顺序取自结果集，每列按运行期值的类型解码。
pub(super) fn raw_row(row: &QueryResult, columns: &[String]) -> Result<Vec<Value>, DbErr> {
    columns.iter().map(|column| any(row, column)).collect()
}
