mod compile;
mod eval;
#[cfg(test)]
mod tests;

pub use compile::CompiledFilter;
pub(crate) use eval::eval_batch_with_plan;

use super::{AccessResource, AttrValue, AuthzError, BatchResource, ColumnMapping, EntityUid};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// 列表/查询过滤计划，由 `Authorizer::plan_filter` 产出，可下推为 SQL `WHERE` 或直接内存求值。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterPlan {
    AllowAll,
    DenyAll,
    Filter(FilterExpr),
}

impl FilterPlan {
    /// 将过滤表达式经布尔常量折叠后收敛为三态 [`FilterPlan`]。
    pub fn from_expr(expr: FilterExpr) -> Self {
        match expr.simplify() {
            FilterExpr::Const(true) => Self::AllowAll,
            FilterExpr::Const(false) => Self::DenyAll,
            other => Self::Filter(other),
        }
    }

    pub fn is_allow_all(&self) -> bool {
        matches!(self, Self::AllowAll)
    }

    pub fn is_deny_all(&self) -> bool {
        matches!(self, Self::DenyAll)
    }

    /// 预编译本过滤计划以供内存批量求值（`In` 与连续同列 `Or(Eq)` 自动转为哈希查找）。
    pub fn compile(&self) -> CompiledFilter<'_> {
        CompiledFilter::compile(self)
    }

    /// 使用自定义列值查找回调对单条内存记录求值（fail-closed）。
    pub fn matches_with<'r, F>(&self, lookup: F) -> bool
    where
        F: FnMut(&str) -> Option<Cow<'r, AttrValue>>,
    {
        self.compile().matches_with(lookup)
    }

    /// 按显式 `(EntityUid, attrs)` 与可选 `ColumnMapping` 判定单条内存资源是否允许。
    pub fn matches_attrs(
        &self,
        uid: &EntityUid,
        attrs: &BTreeMap<String, AttrValue>,
        mappings: &[ColumnMapping],
    ) -> bool {
        self.compile().matches_attrs(uid, attrs, mappings)
    }

    /// 判定单条 [`AccessResource`] 是否满足本过滤计划。
    pub fn matches_resource<R: AccessResource>(&self, resource: &R) -> Result<bool, AuthzError> {
        self.compile().matches_resource(resource)
    }

    /// 在内存中批量过滤一组 [`AccessResource`]，返回允许的子集并保持原始顺序。
    pub fn filter_resources<R: AccessResource>(
        &self,
        resources: impl IntoIterator<Item = R>,
    ) -> Result<Vec<R>, AuthzError> {
        self.compile().filter_resources(resources)
    }

    /// 在内存中批量过滤 [`AccessResource`] 切片，返回允许的引用子集并保持原始顺序。
    pub fn filter_resource_refs<'r, R: AccessResource>(
        &self,
        resources: &'r [R],
    ) -> Result<Vec<&'r R>, AuthzError> {
        self.compile().filter_resource_refs(resources)
    }

    /// 针对原始 [`BatchResource`] 列表执行一次预编译内存求值，返回等长允许标记向量。
    pub fn eval_batch(&self, resources: &[BatchResource], mappings: &[ColumnMapping]) -> Vec<bool> {
        eval_batch_with_plan(self, resources, mappings)
    }
}

/// 可下推到 SQL `WHERE` 与内存过滤的比较运算符白名单。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FilterOp {
    Eq,
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
}

/// 框架级轻量过滤 AST（不绑定 `cedar-policy` 或 `sea-query`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterExpr {
    Compare {
        column: String,
        op: FilterOp,
        value: AttrValue,
    },
    In {
        column: String,
        values: Vec<AttrValue>,
    },
    IsNotNull {
        column: String,
    },
    And(Vec<FilterExpr>),
    Or(Vec<FilterExpr>),
    Not(Box<FilterExpr>),
    Const(bool),
}

impl FilterExpr {
    pub fn eq(column: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        Self::Compare {
            column: column.into(),
            op: FilterOp::Eq,
            value: value.into(),
        }
    }

    pub fn ne(column: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        Self::Compare {
            column: column.into(),
            op: FilterOp::Ne,
            value: value.into(),
        }
    }

    pub fn compare(column: impl Into<String>, op: FilterOp, value: impl Into<AttrValue>) -> Self {
        Self::Compare {
            column: column.into(),
            op,
            value: value.into(),
        }
    }

    pub fn in_values<I, V>(column: impl Into<String>, values: I) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<AttrValue>,
    {
        let values: Vec<AttrValue> = values.into_iter().map(Into::into).collect();
        if values.is_empty() {
            Self::Const(false)
        } else {
            Self::In {
                column: column.into(),
                values,
            }
        }
    }

    pub fn is_not_null(column: impl Into<String>) -> Self {
        Self::IsNotNull {
            column: column.into(),
        }
    }

    pub fn and(exprs: impl IntoIterator<Item = FilterExpr>) -> Self {
        Self::And(exprs.into_iter().collect()).simplify()
    }

    pub fn or(exprs: impl IntoIterator<Item = FilterExpr>) -> Self {
        Self::Or(exprs.into_iter().collect()).simplify()
    }

    pub fn negate(expr: FilterExpr) -> Self {
        Self::Not(Box::new(expr)).simplify()
    }

    /// 执行布尔常量折叠与冗余包装化简（空集合折叠为 `false`、`AND FALSE` 折叠为 `false`、`OR TRUE` 折叠为 `true`、双重否定消除）。
    pub fn simplify(self) -> Self {
        match self {
            Self::In { values, .. } if values.is_empty() => Self::Const(false),
            Self::Not(inner) => match inner.simplify() {
                Self::Const(value) => Self::Const(!value),
                Self::Not(double) => *double,
                other => Self::Not(Box::new(other)),
            },
            Self::And(items) => {
                let mut flat = Vec::with_capacity(items.len());
                for item in items {
                    match item.simplify() {
                        Self::Const(false) => return Self::Const(false),
                        Self::Const(true) => {}
                        Self::And(nested) => flat.extend(nested),
                        other => flat.push(other),
                    }
                }
                match flat.len() {
                    0 => Self::Const(true),
                    1 => flat.pop().unwrap(),
                    _ => Self::And(flat),
                }
            }
            Self::Or(items) => {
                let mut flat = Vec::with_capacity(items.len());
                for item in items {
                    match item.simplify() {
                        Self::Const(true) => return Self::Const(true),
                        Self::Const(false) => {}
                        Self::Or(nested) => flat.extend(nested),
                        other => flat.push(other),
                    }
                }
                match flat.len() {
                    0 => Self::Const(false),
                    1 => flat.pop().unwrap(),
                    _ => Self::Or(flat),
                }
            }
            other => other,
        }
    }
}
