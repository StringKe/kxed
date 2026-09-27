use crate::storage::StoredTaskType;
use sea_orm::sea_query::{Cond, Expr, ExprTrait};

/// 成对合并成平衡树，表达式深度随项数对数增长；逐项追加的左结合长链在约 1000 项时超过 SQLite 的 SQLITE_MAX_EXPR_DEPTH。
pub(in crate::storage::sql) fn balanced(mut terms: Vec<Cond>, join: fn() -> Cond) -> Cond {
    while terms.len() > 1 {
        let mut merged = Vec::with_capacity(terms.len().div_ceil(2));
        let mut pairs = terms.into_iter();
        while let Some(left) = pairs.next() {
            merged.push(match pairs.next() {
                Some(right) => join().add(left).add(right),
                None => left,
            });
        }
        terms = merged;
    }
    terms.pop().unwrap_or_else(join)
}

pub(in crate::storage::sql) fn declared(declarations: Vec<StoredTaskType>) -> Cond {
    let terms = declarations
        .into_iter()
        .map(|declaration| {
            Cond::all()
                .add(Expr::col("kind").eq(i64::from(declaration.kind)))
                .add(Expr::col("identity").eq(declaration.identity))
                .add(Expr::col("version").eq(i64::from(declaration.version)))
        })
        .collect();
    balanced(terms, Cond::any)
}
