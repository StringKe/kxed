//! 记录取值的默认文本化与安全判定。table、infolist 与 widget 共用同一套规则，取值一律走转义文本而不是 trusted HTML，否则记录里的一段 `<script>` 就变成注入面。

use serde_json::Value;

/// 把记录取值写成一行文本。数组按逗号展开，对象写成紧凑 JSON，缺席与 Null 都是空串，显示成什么由调用方的 placeholder 决定。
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

/// ISO 8601 日期时间改写成 `YYYY-MM-DD HH:mm:ss`：`T` 换成空格、去掉小数秒。不换算时区，时区标记原样跟在后面，`Z` 写成 `UTC`；不是这种形状的取值原样返回。
pub(crate) fn standard_date_time(state: &str) -> String {
    let Some((date, rest)) = state.split_once('T') else {
        return state.to_string();
    };
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' || rest.is_empty() {
        return state.to_string();
    }
    let (time, zone) = rest.split_at(rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len()));
    let time = time.split_once('.').map_or(time, |(whole, _)| whole);
    match zone {
        "" => format!("{date} {time}"),
        "Z" | "z" => format!("{date} {time} UTC"),
        offset => format!("{date} {time} {offset}"),
    }
}

/// 取值的真假判定。表单开关、布尔单选、表格与详情共用这一份，同一记录值在各处结论一致。
pub fn is_truthy(value: Option<&Value>) -> bool {
    boolean_state(value) == Some(true)
}

/// 三态布尔判定：认不出真假的取值返回 `None`，由调用方决定按缺席还是按原值处理。
pub(crate) fn boolean_state(value: Option<&Value>) -> Option<bool> {
    match value? {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => number.as_f64().map(|number| number != 0.0),
        Value::String(text) => text_state(text),
        _ => None,
    }
}

/// 文本形态的布尔判定。数字文本按数值判定，store 里的 `2` 与 `1.0` 经文本路径后结论不变。
pub(crate) fn text_state(text: &str) -> Option<bool> {
    let text = text.trim().to_ascii_lowercase();
    match text.as_str() {
        "true" | "on" | "yes" => Some(true),
        "false" | "off" | "no" => Some(false),
        other => other
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
            .map(|number| number != 0.0),
    }
}

/// 只放行能安全写进 inline style 的颜色：`#` 加 3/4/6/8 位十六进制，或纯字母的具名色。放开任意字符串等于让 `red;position:fixed` 这类声明直接进样式。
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
