//! 多语言语种条目与 `<field>.<locale>` JSON 对象双向拆装辅助。

use super::LocalizedTabs;
use crate::sdui::table::escape_segment;
use serde_json::{Map, Value};

/// 多语言页签的单个语种条目：语言代码（用于字段路径后缀与 URL slug）、页签展示标签与可选的分组名。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalizedLocale {
    pub code: String,
    pub label: String,
    pub group: Option<String>,
}

impl LocalizedLocale {
    pub fn new(code: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            label: label.into(),
            group: None,
        }
    }

    /// 同 [`super::Tab::group`]。
    pub fn group(mut self, name: impl Into<String>) -> Self {
        self.group = Some(name.into());
        self
    }
}

impl From<&str> for LocalizedLocale {
    fn from(code: &str) -> Self {
        Self::new(code, code)
    }
}

impl From<String> for LocalizedLocale {
    fn from(code: String) -> Self {
        Self::new(code.clone(), code)
    }
}

impl<C: Into<String>, L: Into<String>> From<(C, L)> for LocalizedLocale {
    fn from((code, label): (C, L)) -> Self {
        Self::new(code, label)
    }
}

impl LocalizedTabs {
    /// 返回 `<field>.<locale>` 嵌套字段路径；对含 `.` 等保留字符的 locale 做单段转义，避免路径拆裂。
    pub fn field_path(field: &str, locale: &str) -> String {
        format!("{field}.{}", escape_segment(locale))
    }

    /// 从记录中提取多语言 JSON 对象（兼容 JSON 字符串），补齐声明语种的缺省空串（含 `Value::Null` 归一）用于表单回显。
    pub fn unpack_object(record: &Value, field: &str, locales: &[&str]) -> Map<String, Value> {
        let parsed = parse_localized_map(record.get(field).unwrap_or(&Value::Null));
        locales
            .iter()
            .map(|locale| ((*locale).to_owned(), normalized_value(&parsed, locale)))
            .collect()
    }

    /// 就地将多语言 JSON 值（对象或 JSON 字符串）拆装写入表单初始状态对象 `target[field]`。
    pub fn unpack_into(
        target: &mut Map<String, Value>,
        field: &str,
        source: &Value,
        locales: &[&str],
    ) {
        let parsed = parse_localized_map(source);
        let nested = locales
            .iter()
            .map(|locale| (escape_segment(locale), normalized_value(&parsed, locale)))
            .collect();
        target.insert(field.to_owned(), Value::Object(nested));
    }

    /// 从表单提交数据聚合多语言 JSON 对象（兼容嵌套、转义段与扁平键），忽略空值与纯空白文本。
    pub fn pack_object(data: &Value, field: &str, locales: &[&str]) -> Map<String, Value> {
        let mut out = Map::new();
        for locale in locales {
            let escaped = escape_segment(locale);
            let value = data
                .get(field)
                .and_then(|obj| {
                    obj.get(*locale)
                        .or_else(|| obj.get(&escaped))
                        .or_else(|| lookup_nested(obj, locale))
                })
                .or_else(|| data.get(Self::field_path(field, locale)))
                .or_else(|| data.get(format!("{field}.{locale}")));
            match value {
                Some(Value::Null) | None => {}
                Some(Value::String(text)) if text.trim().is_empty() => {}
                Some(other) => {
                    out.insert((*locale).to_owned(), other.clone());
                }
            }
        }
        out
    }
}

fn normalized_value(parsed: &Map<String, Value>, locale: &str) -> Value {
    match parsed.get(locale) {
        Some(Value::Null) | None => Value::String(String::new()),
        Some(other) => other.clone(),
    }
}

fn lookup_nested<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;
    for segment in path.split('.') {
        current = current.get(segment)?;
    }
    Some(current)
}

fn parse_localized_map(source: &Value) -> Map<String, Value> {
    match source {
        Value::Object(map) => map.clone(),
        Value::String(text) => serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|val| val.as_object().cloned())
            .unwrap_or_default(),
        _ => Map::new(),
    }
}
