//! 内存数据源：整份数据常驻进程，筛选、搜索、排序与分页都在本地完成。
//! 适合示例、测试与小数据集，大数据集由产品自己的 `RecordSource` 承担。

use super::page::{Record, RecordPage};
use super::{RecordFuture, RecordSource};
use crate::table::query::{SortDirection, TableQuery};
use serde_json::Value;
use std::cmp::Ordering;

pub struct MemoryRecords {
    rows: Vec<Value>,
    key_field: String,
    searchable: Vec<String>,
}

impl MemoryRecords {
    pub fn new(rows: impl IntoIterator<Item = Value>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
            key_field: "id".to_string(),
            searchable: Vec::new(),
        }
    }

    /// 行身份取自哪个字段，默认 `id`。
    pub fn key_field(mut self, field: impl Into<String>) -> Self {
        self.key_field = field.into();
        self
    }

    /// 搜索命中哪些路径。不指定时比对记录里全部顶层标量，示例表因此开箱可搜。
    pub fn searchable(mut self, fields: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.searchable = fields.into_iter().map(Into::into).collect();
        self
    }

    fn select(&self, query: &TableQuery) -> RecordPage {
        let mut rows: Vec<&Value> = self
            .rows
            .iter()
            .filter(|row| self.matches(row, query))
            .collect();
        if let Some(sort) = query.sort() {
            let column = sort.column();
            let direction = sort.direction();
            rows.sort_by(|left, right| {
                order(value_at(left, column), value_at(right, column), direction)
            });
        }
        let total = rows.len() as u64;
        let offset = query.offset().min(total) as usize;
        let records: Vec<Record> = rows
            .into_iter()
            .skip(offset)
            .take(query.per_page() as usize)
            .enumerate()
            .map(|(index, row)| Record::keyed(row.clone(), &self.key_field, offset + index))
            .collect();
        let has_more = (offset + records.len()) < total as usize;
        RecordPage::new(records)
            .with_total(total)
            .with_more(has_more)
    }

    fn matches(&self, row: &Value, query: &TableQuery) -> bool {
        query
            .filters()
            .iter()
            .all(|(name, expected)| filter_matches(value_at(row, name), expected))
            && self.search_matches(row, query.search())
    }

    fn search_matches(&self, row: &Value, search: &str) -> bool {
        if search.is_empty() {
            return true;
        }
        let needle = search.to_lowercase();
        if self.searchable.is_empty() {
            return scalars(row).any(|text| text.to_lowercase().contains(&needle));
        }
        self.searchable.iter().any(|field| {
            value_at(row, field)
                .is_some_and(|value| scalar_text(value).to_lowercase().contains(&needle))
        })
    }
}

impl RecordSource for MemoryRecords {
    fn load<'a>(&'a self, query: &'a TableQuery) -> RecordFuture<'a> {
        let page = self.select(query);
        Box::pin(async move { Ok(page) })
    }
}

/// 数组筛选值表示「取值属于这个集合」，其余按 JSON 值相等判断；
/// URL 解码已经按 defaults 的形状对齐过类型，这里不再做二次转换。
fn filter_matches(actual: Option<&Value>, expected: &Value) -> bool {
    match expected {
        Value::Array(options) => {
            options.is_empty() || actual.is_some_and(|value| options.contains(value))
        }
        _ => actual == Some(expected),
    }
}

fn order(left: Option<&Value>, right: Option<&Value>, direction: SortDirection) -> Ordering {
    let ordering = compare(left, right);
    match direction {
        SortDirection::Ascending => ordering,
        SortDirection::Descending => ordering.reverse(),
    }
}

/// 缺席的取值排在最前，同类按自然序，跨类按 Null < Bool < Number < String < Array < Object。
fn compare(left: Option<&Value>, right: Option<&Value>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => compare_values(left, right),
    }
}

fn compare_values(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        (Value::Number(left), Value::Number(right)) => left
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&right.as_f64().unwrap_or_default()),
        (Value::String(left), Value::String(right)) => left
            .to_lowercase()
            .cmp(&right.to_lowercase())
            .then_with(|| left.cmp(right)),
        _ => rank(left).cmp(&rank(right)),
    }
}

fn rank(value: &Value) -> u8 {
    match value {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

fn scalars(row: &Value) -> impl Iterator<Item = String> + '_ {
    row.as_object()
        .into_iter()
        .flat_map(|fields| fields.values())
        .filter(|value| !value.is_object() && !value.is_array())
        .map(scalar_text)
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// 记录内路径求值：先整键命中，再按点路径逐段下钻，数组段用序号。
/// 列闭包看到的是同一套路径规则，筛选路径与列路径因此可以写同一个字符串。
fn value_at<'a>(record: &'a Value, path: &str) -> Option<&'a Value> {
    if let Value::Object(fields) = record {
        if let Some(value) = fields.get(path) {
            return Some(value);
        }
    }
    path.split('.')
        .try_fold(record, |value, segment| match value {
            Value::Object(fields) => fields.get(segment),
            Value::Array(items) => segment
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index)),
            _ => None,
        })
}
