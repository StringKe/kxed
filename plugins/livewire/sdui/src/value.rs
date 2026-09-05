//! 记录取值的默认文本化与安全判定。table、infolist 与 widget 共用同一套规则，
//! 取值一律走转义文本而不是 trusted HTML，否则记录里的一段 `<script>` 就变成注入面。

use serde_json::Value;

/// 把记录取值写成一行文本。数组按逗号展开，对象写成紧凑 JSON，
/// 缺席与 Null 都是空串，显示成什么由调用方的 placeholder 决定。
pub fn cell_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| cell_text(Some(item)))
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Some(other) => other.to_string(),
    }
}

/// 按 char 计数截断，不按字节切，否则多字节字符会被切成半个码位。
pub fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let head: String = text.chars().take(limit).collect();
    format!("{}...", head.trim_end())
}

/// 取值的真假判定，与 field store 的 checkbox 语义一致。
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|number| number != 0.0),
        Some(Value::String(text)) => matches!(text.as_str(), "true" | "1" | "on" | "yes"),
        _ => false,
    }
}

/// 只放行能安全写进 inline style 的颜色：`#` 加 3/4/6/8 位十六进制，或纯字母的具名色。
/// 放开任意字符串等于让 `red;position:fixed` 这类声明直接进样式。
pub fn css_color(value: &str) -> Option<&str> {
    let text = value.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let shaped = matches!(hex.len(), 3 | 4 | 6 | 8);
        return (shaped && hex.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(text);
    }
    let named =
        !text.is_empty() && text.len() <= 32 && text.bytes().all(|byte| byte.is_ascii_alphabetic());
    named.then_some(text)
}
