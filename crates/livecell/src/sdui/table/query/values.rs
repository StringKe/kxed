//! `TableQuery` 的标量、多选与批量筛选值读取与校验帮助。

use crate::sdui::i18n::{builtin, MessageArg, PageLanguage};
use crate::sdui::value::cell_text;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt;

/// 筛选值格式或边界校验失败。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterValueError {
    pub key: String,
    pub kind: FilterValueErrorKind,
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterValueErrorKind {
    InvalidNumber,
    InvalidDate,
    InvalidRange,
    TooManyItems { actual: usize, max: usize },
}

impl FilterValueError {
    pub(crate) fn new(key: impl Into<String>, kind: FilterValueErrorKind) -> Self {
        Self {
            key: key.into(),
            kind,
        }
    }

    /// 按页面语言渲染筛选校验失败提示；优先使用筛选控件的显示名，缺省回退到筛选键名。
    pub fn localized_message(&self, page: &impl PageLanguage, field_label: Option<&str>) -> String {
        let field = field_label
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(self.key.as_str());
        match self.kind {
            FilterValueErrorKind::InvalidNumber => builtin().text_with(
                page,
                "sdui-filter-error-invalid-number",
                &[("field", MessageArg::from(field))],
            ),
            FilterValueErrorKind::InvalidDate => builtin().text_with(
                page,
                "sdui-filter-error-invalid-date",
                &[("field", MessageArg::from(field))],
            ),
            FilterValueErrorKind::InvalidRange => builtin().text_with(
                page,
                "sdui-filter-error-invalid-range",
                &[("field", MessageArg::from(field))],
            ),
            FilterValueErrorKind::TooManyItems { actual, max } => builtin().text_with(
                page,
                "sdui-filter-error-too-many-items",
                &[
                    ("field", MessageArg::from(field)),
                    ("max", MessageArg::from(max.to_string())),
                    ("actual", MessageArg::from(actual.to_string())),
                ],
            ),
        }
    }
}

impl fmt::Display for FilterValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            FilterValueErrorKind::InvalidNumber => {
                write!(f, "invalid numeric filter value for `{}`", self.key)
            }
            FilterValueErrorKind::InvalidDate => {
                write!(f, "invalid date filter value for `{}`", self.key)
            }
            FilterValueErrorKind::InvalidRange => {
                write!(f, "filter range start exceeds end for `{}`", self.key)
            }
            FilterValueErrorKind::TooManyItems { actual, max } => {
                write!(
                    f,
                    "filter `{}` has {actual} items, exceeding limit {max}",
                    self.key
                )
            }
        }
    }
}

impl std::error::Error for FilterValueError {}

impl From<FilterValueError> for crate::sdui::table::RecordError {
    fn from(error: FilterValueError) -> Self {
        Self::permanent(error.to_string()).with_filter_error(error)
    }
}

#[cfg(feature = "fly")]
impl From<FilterValueError> for crate::fly::ResourceError {
    fn from(error: FilterValueError) -> Self {
        Self::new(crate::fly::ResourceErrorKind::Invalid, error.to_string())
            .with_filter_error(error)
    }
}

/// 按英文逗号、中文逗号与换行拆分批量文本，去除空白项并保序去重。
pub fn parse_batch_items(raw: &str, max_items: usize) -> Result<Vec<String>, usize> {
    let mut seen = BTreeSet::new();
    let mut items = Vec::new();
    for piece in raw.split([',', '，', '\n', '\r']) {
        let trimmed = piece.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            items.push(trimmed.to_owned());
            if items.len() > max_items {
                return Err(items.len());
            }
        }
    }
    Ok(items)
}

impl super::TableQuery {
    /// 读取非空且已去首尾空白的字符串筛选值。
    pub fn filter_str(&self, key: &str) -> Option<&str> {
        self.filter(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    /// 将标量筛选值转为去空白后的非空字符串（兼容数字、布尔与字符串）。
    pub fn filter_text(&self, key: &str) -> Option<String> {
        let value = self.filter(key)?;
        let text = cell_text(Some(value));
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    /// 读取布尔筛选值，兼容 JSON 布尔与 `"true"` / `"false"` / `"1"` / `"0"`。
    pub fn filter_bool(&self, key: &str) -> Option<bool> {
        let value = self.filter(key)?;
        match value {
            Value::Bool(flag) => Some(*flag),
            Value::Number(num) => match num.as_i64() {
                Some(1) => Some(true),
                Some(0) => Some(false),
                _ => None,
            },
            Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
                "true" | "1" => Some(true),
                "false" | "0" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    /// 读取 `i64` 筛选值；未填返回 `Ok(None)`，格式非法返回 `Err(InvalidNumber)`。
    pub fn filter_i64(&self, key: &str) -> Result<Option<i64>, FilterValueError> {
        let Some(value) = self.filter(key) else {
            return Ok(None);
        };
        if let Some(num) = value.as_i64() {
            return Ok(Some(num));
        }
        let text = cell_text(Some(value));
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        trimmed
            .parse::<i64>()
            .map(Some)
            .map_err(|_| FilterValueError::new(key, FilterValueErrorKind::InvalidNumber))
    }

    /// 读取 `u64` 筛选值；未填返回 `Ok(None)`，格式非法返回 `Err(InvalidNumber)`。
    pub fn filter_u64(&self, key: &str) -> Result<Option<u64>, FilterValueError> {
        let Some(value) = self.filter(key) else {
            return Ok(None);
        };
        if let Some(num) = value.as_u64() {
            return Ok(Some(num));
        }
        let text = cell_text(Some(value));
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        trimmed
            .parse::<u64>()
            .map(Some)
            .map_err(|_| FilterValueError::new(key, FilterValueErrorKind::InvalidNumber))
    }

    /// 读取有限 `f64` 筛选值；未填返回 `Ok(None)`，非法或非有限值返回 `Err(InvalidNumber)`。
    pub fn filter_f64(&self, key: &str) -> Result<Option<f64>, FilterValueError> {
        let Some(value) = self.filter(key) else {
            return Ok(None);
        };
        if let Some(num) = value.as_f64().filter(|n| n.is_finite()) {
            return Ok(Some(num));
        }
        let text = cell_text(Some(value));
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        trimmed
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| FilterValueError::new(key, FilterValueErrorKind::InvalidNumber))
    }

    /// 读取多选或单值筛选为去重后的非空字符串列表。
    pub fn filter_strings(&self, key: &str) -> Vec<String> {
        let Some(value) = self.filter(key) else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let mut push_one = |item: &Value| {
            let text = cell_text(Some(item));
            let trimmed = text.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
                out.push(trimmed.to_owned());
            }
        };
        match value {
            Value::Array(items) => {
                for item in items {
                    push_one(item);
                }
            }
            other => push_one(other),
        }
        out
    }

    /// 读取批量文本筛选（`BatchTextFilter` 或数组），按逗号/换行拆分并保序去重，超 `max_items` 返回错误。
    pub fn filter_batch(
        &self,
        key: &str,
        max_items: usize,
    ) -> Result<Vec<String>, FilterValueError> {
        let Some(value) = self.filter(key) else {
            return Ok(Vec::new());
        };
        match value {
            Value::String(raw) => parse_batch_items(raw, max_items).map_err(|actual| {
                FilterValueError::new(
                    key,
                    FilterValueErrorKind::TooManyItems {
                        actual,
                        max: max_items,
                    },
                )
            }),
            Value::Array(items) => {
                let mut seen = BTreeSet::new();
                let mut out = Vec::new();
                for item in items {
                    let raw = cell_text(Some(item));
                    for piece in raw.split([',', '，', '\n', '\r']) {
                        let trimmed = piece.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if seen.insert(trimmed.to_owned()) {
                            out.push(trimmed.to_owned());
                            if out.len() > max_items {
                                return Err(FilterValueError::new(
                                    key,
                                    FilterValueErrorKind::TooManyItems {
                                        actual: out.len(),
                                        max: max_items,
                                    },
                                ));
                            }
                        }
                    }
                }
                Ok(out)
            }
            other => {
                let raw = cell_text(Some(other));
                parse_batch_items(&raw, max_items).map_err(|actual| {
                    FilterValueError::new(
                        key,
                        FilterValueErrorKind::TooManyItems {
                            actual,
                            max: max_items,
                        },
                    )
                })
            }
        }
    }
}
