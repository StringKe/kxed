use crate::task::storage::StoredTaskType;
use sea_orm::sea_query::{BinOper, Cond, Expr, ExprTrait};

/// 行构造器 `NOT IN` 在 TiDB 上按集合比较；逐对 `id <> ? OR incarnation <> ?` 的合取树在 1024 对时规划要十秒以上。
pub(in crate::task::storage::sql) fn excluded_rows(keys: Vec<(String, String)>) -> Expr {
    let rows = keys
        .into_iter()
        .map(|(id, incarnation)| Expr::tuple([Expr::val(id), Expr::val(incarnation)]));
    Expr::tuple([Expr::col("id"), Expr::col("incarnation")])
        .binary(BinOper::NotIn, Expr::tuple(rows))
}

/// 成对合并成平衡树，表达式深度随项数对数增长；逐项追加的左结合长链在约 1000 项时超过 SQLite 的 SQLITE_MAX_EXPR_DEPTH。
pub(in crate::task::storage::sql) fn balanced(mut terms: Vec<Cond>, join: fn() -> Cond) -> Cond {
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

/// 64 位 Task 键按位存进 BIGINT：数据库没有无符号 64 位整数，按位转换往返无损，比较与索引照常工作。
pub(in crate::task::storage::sql) const fn key_column(key: u64) -> i64 {
    i64::from_ne_bytes(key.to_ne_bytes())
}

pub(in crate::task::storage::sql) const fn key_from_column(value: i64) -> u64 {
    u64::from_ne_bytes(value.to_ne_bytes())
}

pub(in crate::task::storage::sql) fn declared(declarations: Vec<StoredTaskType>) -> Cond {
    let terms = declarations
        .into_iter()
        .map(|declaration| {
            Cond::all()
                .add(Expr::col("kind").eq(key_column(declaration.kind)))
                .add(Expr::col("name").eq(declaration.name))
                .add(Expr::col("version").eq(i64::from(declaration.version)))
        })
        .collect();
    balanced(terms, Cond::any)
}
