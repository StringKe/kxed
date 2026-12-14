//! 结构化高级筛选条件与 `TableQuery` 条件操作接口。

pub use kxed_core::{FilterMatch, FilterOp};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 单次表格查询可携带的高级筛选条件数量上限，与 `ListInput::filter_rules` 上限保持一致。
pub const MAX_FILTER_RULES: usize = 16;

/// 一条结构化筛选条件：列名、操作符与至多两个操作数。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterCondition {
    pub field: String,
    pub op: FilterOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_to: Option<Value>,
}

impl FilterCondition {
    pub fn new(field: impl Into<String>, op: FilterOp) -> Self {
        Self {
            field: field.into(),
            op,
            value: None,
            value_to: None,
        }
    }

    pub fn with_value(mut self, value: impl Into<Value>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn with_value_to(mut self, value_to: impl Into<Value>) -> Self {
        self.value_to = Some(value_to.into());
        self
    }

    pub fn eq(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::new(field, FilterOp::Eq).with_value(value)
    }

    pub fn ne(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::new(field, FilterOp::Ne).with_value(value)
    }

    pub fn in_values(
        field: impl Into<String>,
        values: impl IntoIterator<Item = impl Into<Value>>,
    ) -> Self {
        let items: Vec<Value> = values.into_iter().map(Into::into).collect();
        Self::new(field, FilterOp::In).with_value(Value::Array(items))
    }

    pub fn not_in_values(
        field: impl Into<String>,
        values: impl IntoIterator<Item = impl Into<Value>>,
    ) -> Self {
        let items: Vec<Value> = values.into_iter().map(Into::into).collect();
        Self::new(field, FilterOp::NotIn).with_value(Value::Array(items))
    }

    pub fn gt(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::new(field, FilterOp::Gt).with_value(value)
    }

    pub fn gte(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::new(field, FilterOp::Gte).with_value(value)
    }

    pub fn lt(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::new(field, FilterOp::Lt).with_value(value)
    }

    pub fn lte(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::new(field, FilterOp::Lte).with_value(value)
    }

    pub fn between(
        field: impl Into<String>,
        from: impl Into<Value>,
        to: impl Into<Value>,
    ) -> Self {
        Self::new(field, FilterOp::Between)
            .with_value(from)
            .with_value_to(to)
    }

    pub fn prefix(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::new(field, FilterOp::Prefix).with_value(value)
    }

    pub fn contains(field: impl Into<String>, value: impl Into<Value>) -> Self {
        Self::new(field, FilterOp::Contains).with_value(value)
    }

    pub fn is_null(field: impl Into<String>) -> Self {
        Self::new(field, FilterOp::IsNull)
    }

    pub fn is_not_null(field: impl Into<String>) -> Self {
        Self::new(field, FilterOp::IsNotNull)
    }

    /// 条件是否携带有效字段与所需操作数，用于过滤未填完整的草稿行。
    pub fn is_effective(&self) -> bool {
        if self.field.trim().is_empty() {
            return false;
        }
        match self.op {
            FilterOp::IsNull | FilterOp::IsNotNull => true,
            FilterOp::Between => {
                self.value.as_ref().is_some_and(|v| !super::is_blank(v))
                    || self.value_to.as_ref().is_some_and(|v| !super::is_blank(v))
            }
            _ => self.value.as_ref().is_some_and(|v| !super::is_blank(v)),
        }
    }
}

impl super::TableQuery {
    pub fn conditions(&self) -> &[FilterCondition] {
        &self.conditions
    }

    pub const fn filter_match(&self) -> FilterMatch {
        self.filter_match
    }

    pub fn set_conditions(&mut self, conditions: Vec<FilterCondition>) {
        self.conditions = conditions;
        self.reset_pagination();
    }

    pub fn add_condition(&mut self, condition: FilterCondition) {
        self.conditions.push(condition);
        self.reset_pagination();
    }

    pub fn remove_condition(&mut self, index: usize) {
        if index < self.conditions.len() {
            self.conditions.remove(index);
            self.reset_pagination();
        }
    }

    pub fn clear_conditions(&mut self) {
        self.conditions.clear();
        self.reset_pagination();
    }

    pub fn set_filter_match(&mut self, filter_match: FilterMatch) {
        self.filter_match = filter_match;
        self.reset_pagination();
    }

    pub fn with_condition(mut self, condition: FilterCondition) -> Self {
        self.add_condition(condition);
        self
    }

    pub fn with_filter_match(mut self, filter_match: FilterMatch) -> Self {
        self.set_filter_match(filter_match);
        self
    }
}
