//! 记录分组的边界描述。`RecordSource` 返回的记录已经按组排好序，这里只说明「第几条到第几条
//! 属于同一组」，渲染层据此插入组标题行与组汇总行，不自己重排。

use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 当前页里的一组连续记录。`start` 是组内首条记录在本页记录数组中的下标。
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RecordGroup {
    key: String,
    label: String,
    start: usize,
    len: usize,
    summaries: BTreeMap<String, Value>,
}

impl RecordGroup {
    /// 组身份同时是 morph 的稳定 key，缺省用它做组标题文字。
    pub fn new(key: impl Into<String>, start: usize, len: usize) -> Self {
        let key = key.into();
        Self {
            label: key.clone(),
            key,
            start,
            len,
            summaries: BTreeMap::new(),
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// 本组的汇总值，键是列名。怎么算由数据源决定，列只声明怎么渲染。
    pub fn with_summaries<K: Into<String>>(
        mut self,
        summaries: impl IntoIterator<Item = (K, Value)>,
    ) -> Self {
        self.summaries = summaries
            .into_iter()
            .map(|(name, value)| (name.into(), value))
            .collect();
        self
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub const fn start(&self) -> usize {
        self.start
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 组内最后一条记录之后的下标，切片直接用它做右端。
    pub const fn end(&self) -> usize {
        self.start.saturating_add(self.len)
    }

    pub const fn summaries(&self) -> &BTreeMap<String, Value> {
        &self.summaries
    }

    pub fn summary(&self, name: &str) -> Option<&Value> {
        self.summaries.get(name)
    }

    pub fn has_summaries(&self) -> bool {
        !self.summaries.is_empty()
    }

    /// 汇总闭包的求值根。列的 summary 闭包按列名取值，与单元格闭包是同一套路径规则。
    pub fn summaries_value(&self) -> Value {
        summaries_value(&self.summaries)
    }
}

pub(crate) fn summaries_value(summaries: &BTreeMap<String, Value>) -> Value {
    let mut object = Map::new();
    for (name, value) in summaries {
        object.insert(name.clone(), value.clone());
    }
    Value::Object(object)
}
