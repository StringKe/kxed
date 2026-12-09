//! `JSONCompact` 回包的解码与按列类型规整。

use crate::search::SearchError;
use serde::Deserialize;
use serde_json::Value;

/// `JSONCompact` 结果：列名与按列类型规整后的值。
pub(in crate::analytics::clickhouse) struct Rows {
    pub(in crate::analytics::clickhouse) names: Vec<String>,
    pub(in crate::analytics::clickhouse) rows: Vec<Vec<Value>>,
}

#[derive(Deserialize)]
struct Compact {
    meta: Vec<Meta>,
    data: Vec<Vec<Value>>,
}

#[derive(Deserialize)]
struct Meta {
    name: String,
    #[serde(rename = "type")]
    ty: String,
}

/// 64 位整数默认以字符串输出，这里按列类型还原为 JSON 数字；浮点列统一为 f64。
pub(in crate::analytics::clickhouse) fn decode(
    text: &str,
    operation: &'static str,
) -> Result<Rows, SearchError> {
    let compact: Compact = serde_json::from_str(text).map_err(|_| {
        SearchError::Engine(format!(
            "clickhouse {operation} returned an unreadable result"
        ))
    })?;
    let kinds: Vec<Kind> = compact.meta.iter().map(|meta| Kind::of(&meta.ty)).collect();
    let rows = compact
        .data
        .into_iter()
        .map(|row| {
            row.into_iter()
                .zip(&kinds)
                .map(|(value, kind)| kind.normalize(value))
                .collect()
        })
        .collect();
    Ok(Rows {
        names: compact.meta.into_iter().map(|meta| meta.name).collect(),
        rows,
    })
}

#[derive(Clone, Copy)]
enum Kind {
    Signed,
    Unsigned,
    Float,
    Other,
}

impl Kind {
    fn of(ty: &str) -> Self {
        let mut inner = ty;
        for wrapper in ["Nullable(", "LowCardinality("] {
            if let Some(rest) = inner
                .strip_prefix(wrapper)
                .and_then(|rest| rest.strip_suffix(')'))
            {
                inner = rest;
            }
        }
        match inner {
            "Int8" | "Int16" | "Int32" | "Int64" => Self::Signed,
            "UInt8" | "UInt16" | "UInt32" | "UInt64" => Self::Unsigned,
            "Float32" | "Float64" => Self::Float,
            _ => Self::Other,
        }
    }

    fn normalize(self, value: Value) -> Value {
        match (self, &value) {
            (Self::Signed, Value::String(text)) => text.parse::<i64>().map_or(value, Value::from),
            (Self::Unsigned, Value::String(text)) => text.parse::<u64>().map_or(value, Value::from),
            (Self::Float, Value::Number(number)) => {
                number.as_f64().map_or(Value::Null, Value::from)
            }
            (Self::Float, Value::String(_)) => Value::Null,
            _ => value,
        }
    }
}

/// 结果只有一列时按行取出文本，供 key 列表与系统表查询使用。
pub(in crate::analytics::clickhouse) fn text_cell(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
