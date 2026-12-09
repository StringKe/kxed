use super::AttrValue;
use serde::{Deserialize, Serialize};

/// 列表/查询过滤计划，由 `Authorizer::plan_filter` 产出并交由 ORM 层翻译为 SQL `WHERE`。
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
}

/// 可下推到 SQL `WHERE` 的比较运算符白名单。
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
