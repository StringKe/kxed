use serde_json::{Number, Value};
use time::macros::format_description;
use time::{Date, PrimitiveDateTime};

/// JSON 结果里每个值都是展示文本，按 schema 的类型名还原：整数与浮点转数字，Boolean 转布尔，Decimal 保留文本以免丢精度，其余类型保持文本。
pub(crate) fn cell(data_type: &str, raw: Option<&str>) -> Value {
    let Some(raw) = raw else {
        return Value::Null;
    };
    let base = base_type(data_type);
    let decoded = match base {
        "Int8" | "Int16" | "Int32" | "Int64" => raw.parse::<i64>().ok().map(Value::from),
        "UInt8" | "UInt16" | "UInt32" | "UInt64" => raw.parse::<u64>().ok().map(Value::from),
        "Float32" | "Float64" => raw
            .parse::<f64>()
            .ok()
            .and_then(Number::from_f64)
            .map(Value::Number),
        "Boolean" => match raw {
            "true" | "1" => Some(Value::Bool(true)),
            "false" | "0" => Some(Value::Bool(false)),
            _ => None,
        },
        _ => None,
    };
    decoded.unwrap_or_else(|| Value::String(raw.to_owned()))
}

/// `Nullable(Int64)` 取 `Int64`，`Decimal(38, 2)` 取 `Decimal`。
fn base_type(data_type: &str) -> &str {
    let inner = data_type
        .strip_prefix("Nullable(")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(data_type);
    inner.split('(').next().unwrap_or(inner).trim()
}

/// 时间桶列是 UTC 会话下的 `YYYY-MM-DD HH:MM:SS[.ffffff]` 或 `YYYY-MM-DD`，统一为与其他引擎相同的 `YYYY-MM-DDTHH:MM:SSZ`；无法识别时保留原文。
pub(crate) fn bucket(value: Value) -> Value {
    let Value::String(text) = &value else {
        return value;
    };
    let parsed = text
        .get(..19)
        .and_then(|head| {
            PrimitiveDateTime::parse(
                head,
                format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
            )
            .ok()
        })
        .or_else(|| {
            Date::parse(text, format_description!("[year]-[month]-[day]"))
                .ok()
                .map(|date| date.midnight())
        });
    match parsed {
        Some(moment) => Value::String(
            moment
                .format(format_description!(
                    "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
                ))
                .unwrap_or_default(),
        ),
        None => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cells_follow_schema_types() {
        assert_eq!(
            cell("UInt64", Some("18446744073709551615")),
            json!(u64::MAX)
        );
        assert_eq!(cell("Nullable(Int32)", Some("-3")), json!(-3));
        assert_eq!(cell("Nullable(Int32)", None), Value::Null);
        assert_eq!(cell("Float64", Some("2.5")), json!(2.5));
        assert_eq!(cell("Float64", Some("NaN")), json!("NaN"));
        assert_eq!(cell("Boolean", Some("true")), json!(true));
        assert_eq!(cell("Decimal(38, 2)", Some("12.30")), json!("12.30"));
        assert_eq!(cell("String", Some("7")), json!("7"));
        assert_eq!(cell("Int64", Some("oops")), json!("oops"));
    }

    #[test]
    fn buckets_become_rfc3339_utc() {
        let stamp = json!("2026-09-28 00:00:00.000000");
        assert_eq!(bucket(stamp), json!("2026-09-28T00:00:00Z"));
        assert_eq!(bucket(json!("2026-09-21")), json!("2026-09-21T00:00:00Z"));
        assert_eq!(bucket(json!("garbage")), json!("garbage"));
        assert_eq!(bucket(Value::Null), Value::Null);
    }
}
