//! `AuditLogQuery::search` 的 SQL 条件：`subject` 含该文本，或 `subject_id` 与它完全相等。

use super::row;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, LikeExpr};

/// 转义字符选 `!` 而非 `\`：反斜杠在 MySQL 字符串字面量里还要再转义一层，各后端行为不一。
fn escape_like(text: &str) -> String {
    text.replace('!', "!!")
        .replace('%', "!%")
        .replace('_', "!_")
}

pub(super) fn condition(search: &str) -> Cond {
    let like = LikeExpr::new(format!("%{}%", escape_like(search))).escape('!');
    Cond::any()
        .add(Expr::col(row::Col::Subject).like(like))
        .add(Expr::col(row::Col::SubjectId).eq(search))
}
