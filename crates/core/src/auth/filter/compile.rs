use super::{FilterExpr, FilterOp, FilterPlan};
use crate::auth::AttrValue;
use std::collections::HashSet;

/// 预编译后的内存过滤求值器，将 `In` 及连续同列 `Or(Eq)` 归并为 `HashSet` 以实现 $O(N)$ 批量过滤。
#[derive(Debug)]
pub struct CompiledFilter<'a> {
    pub(super) kind: CompiledKind<'a>,
}

#[derive(Debug)]
pub(super) enum CompiledKind<'a> {
    AllowAll,
    DenyAll,
    Expr(CompiledNode<'a>),
}

#[derive(Debug)]
pub(super) enum CompiledNode<'a> {
    Compare {
        column: &'a str,
        op: FilterOp,
        value: &'a AttrValue,
    },
    In {
        column: &'a str,
        values: HashSet<&'a AttrValue>,
    },
    IsNotNull {
        column: &'a str,
    },
    And(Vec<CompiledNode<'a>>),
    Or(Vec<CompiledNode<'a>>),
    Not(Box<CompiledNode<'a>>),
    Const(bool),
}

impl<'a> CompiledFilter<'a> {
    /// 预编译 [`FilterPlan`]，供后续对整批内存资源反复求值。
    pub fn compile(plan: &'a FilterPlan) -> Self {
        let kind = match plan {
            FilterPlan::AllowAll => CompiledKind::AllowAll,
            FilterPlan::DenyAll => CompiledKind::DenyAll,
            FilterPlan::Filter(expr) => CompiledKind::Expr(compile_node(expr)),
        };
        Self { kind }
    }

    pub fn is_allow_all(&self) -> bool {
        matches!(self.kind, CompiledKind::AllowAll)
    }

    pub fn is_deny_all(&self) -> bool {
        matches!(self.kind, CompiledKind::DenyAll)
    }
}

fn compile_node(expr: &FilterExpr) -> CompiledNode<'_> {
    match expr {
        FilterExpr::Compare { column, op, value } => CompiledNode::Compare {
            column: column.as_str(),
            op: *op,
            value,
        },
        FilterExpr::In { column, values } => CompiledNode::In {
            column: column.as_str(),
            values: values.iter().collect(),
        },
        FilterExpr::IsNotNull { column } => CompiledNode::IsNotNull {
            column: column.as_str(),
        },
        FilterExpr::And(items) => CompiledNode::And(items.iter().map(compile_node).collect()),
        FilterExpr::Or(items) => compile_or(items),
        FilterExpr::Not(inner) => CompiledNode::Not(Box::new(compile_node(inner))),
        FilterExpr::Const(b) => CompiledNode::Const(*b),
    }
}

/// 将 `Or` 中连续针对同一列的 `Eq`/`In` 合并为单个 `HashSet`，把多站点 `permit` 残差从 $O(K)$ 降为 $O(1)$。
fn compile_or(items: &[FilterExpr]) -> CompiledNode<'_> {
    let mut compiled: Vec<CompiledNode<'_>> = Vec::with_capacity(items.len());
    for item in items {
        let next = compile_node(item);
        if let Some(last) = compiled.last_mut() {
            if let Some(merged) = try_merge_or_eq(last, &next) {
                *last = merged;
                continue;
            }
        }
        compiled.push(next);
    }
    match compiled.len() {
        0 => CompiledNode::Const(false),
        1 => compiled.pop().unwrap(),
        _ => CompiledNode::Or(compiled),
    }
}

fn try_merge_or_eq<'a>(
    prev: &mut CompiledNode<'a>,
    next: &CompiledNode<'a>,
) -> Option<CompiledNode<'a>> {
    match (prev, next) {
        (
            CompiledNode::In {
                column: prev_col,
                values,
            },
            CompiledNode::Compare {
                column,
                op: FilterOp::Eq,
                value,
            },
        ) if *prev_col == *column => {
            values.insert(*value);
            let taken = std::mem::take(values);
            Some(CompiledNode::In {
                column: prev_col,
                values: taken,
            })
        }
        (
            CompiledNode::In {
                column: prev_col,
                values,
            },
            CompiledNode::In {
                column,
                values: more,
            },
        ) if *prev_col == *column => {
            values.extend(more.iter().copied());
            let taken = std::mem::take(values);
            Some(CompiledNode::In {
                column: prev_col,
                values: taken,
            })
        }
        (
            CompiledNode::Compare {
                column: prev_col,
                op: FilterOp::Eq,
                value: prev_val,
            },
            CompiledNode::Compare {
                column,
                op: FilterOp::Eq,
                value,
            },
        ) if *prev_col == *column => {
            let mut set = HashSet::with_capacity(4);
            set.insert(*prev_val);
            set.insert(*value);
            Some(CompiledNode::In {
                column: prev_col,
                values: set,
            })
        }
        (
            CompiledNode::Compare {
                column: prev_col,
                op: FilterOp::Eq,
                value: prev_val,
            },
            CompiledNode::In { column, values },
        ) if *prev_col == *column => {
            let mut set = values.clone();
            set.insert(*prev_val);
            Some(CompiledNode::In {
                column: prev_col,
                values: set,
            })
        }
        _ => None,
    }
}
