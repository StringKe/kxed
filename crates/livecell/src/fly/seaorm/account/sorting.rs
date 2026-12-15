//! SeaORM 账户查询共用的排序方向、字节序用户名表达式与复合游标谓词。

use super::tables::UserCol;
use super::SeaOrmAccountService;
use crate::sdui::SortDirection;
use sea_orm::sea_query::{Expr, ExprTrait, Order};
use sea_orm::DbBackend;

pub(super) fn sql_order(direction: SortDirection) -> Order {
    match direction {
        SortDirection::Asc => Order::Asc,
        SortDirection::Desc => Order::Desc,
    }
}

pub(super) fn after_expr(direction: SortDirection, lhs: Expr, rhs: impl Into<Expr>) -> Expr {
    match direction {
        SortDirection::Asc => lhs.gt(rhs),
        SortDirection::Desc => lhs.lt(rhs),
    }
}

impl SeaOrmAccountService {
    /// PostgreSQL 上使用 `COLLATE "C"` 命中 `username_bytes` 表达式索引，与 SQLite/MySQL `utf8mb4_bin` 保持一致的字节序。
    pub(super) fn username_bytes_expr(&self) -> Expr {
        match self.db.get_database_backend() {
            DbBackend::Postgres => {
                Expr::cust(format!(r#""{}"."username" COLLATE "C""#, self.tables.users))
            }
            _ => Expr::col((self.tables.users_iden(), UserCol::Username)),
        }
    }
}
