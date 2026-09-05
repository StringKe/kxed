//! 表格数据的搬运类型：一行记录、一页结果与取数错误。行用 `serde_json::Value` 表示，
//! 列闭包以整条记录为求值根，这里因此不认识任何字段类型。

use serde_json::Value;
use std::fmt;

/// 一行记录。key 是行的稳定身份，morph 复用 DOM 与行选择都按它对齐。
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    key: String,
    value: Value,
}

impl Record {
    pub fn new(key: impl Into<String>, value: Value) -> Self {
        Self {
            key: key.into(),
            value,
        }
    }

    /// 按 key_field 从记录里取身份。字段缺席或不是标量时回落到行序号，
    /// 因为没有身份的行在 morph 之后会和邻行对错位置。
    pub fn keyed(value: Value, key_field: &str, index: usize) -> Self {
        let key = match value.get(key_field) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Number(number)) => number.to_string(),
            Some(Value::Bool(flag)) => flag.to_string(),
            _ => index.to_string(),
        };
        Self { key, value }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub const fn value(&self) -> &Value {
        &self.value
    }

    pub fn into_value(self) -> Value {
        self.value
    }
}

/// 一次取数的结果。总数已知时分页控件渲染页码，未知时只渲染上一页与下一页。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordPage {
    records: Vec<Record>,
    total: Option<u64>,
    has_more: bool,
}

impl RecordPage {
    pub fn new(records: impl IntoIterator<Item = Record>) -> Self {
        Self {
            records: records.into_iter().collect(),
            total: None,
            has_more: false,
        }
    }

    pub fn with_total(mut self, total: u64) -> Self {
        self.total = Some(total);
        self
    }

    /// 游标式数据源不知道总数，用这一位表达「后面还有」。
    pub fn with_more(mut self, has_more: bool) -> Self {
        self.has_more = has_more;
        self
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub const fn total(&self) -> Option<u64> {
        self.total
    }

    pub const fn has_more(&self) -> bool {
        self.has_more
    }

    /// 总页数。空表也算一页，分页控件因此不必处理 0 页这种边界。
    pub fn page_count(&self, per_page: u32) -> Option<u32> {
        let per_page = u64::from(per_page.max(1));
        let pages = self.total?.div_ceil(per_page).max(1);
        Some(pages.min(u64::from(u32::MAX)) as u32)
    }
}

/// 取数失败。表格保留上一页记录并显示错误，不清空，因为清空会让用户以为数据没了。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordError {
    message: String,
    retryable: bool,
}

impl RecordError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }

    /// 重试不会变好的失败，例如筛选条件非法或当前 viewer 无权读这张表。
    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub const fn is_retryable(&self) -> bool {
        self.retryable
    }
}

impl fmt::Display for RecordError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RecordError {}

impl From<String> for RecordError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for RecordError {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}
