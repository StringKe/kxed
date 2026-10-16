use super::{SqlTaskStore, CHILDREN};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement};

impl SqlTaskStore {
    pub(in crate::storage::sql) fn graph_child_link(&self) -> SelectStatement {
        let table = super::super::TABLE;
        Query::select()
            .expr(Expr::val(1_i64))
            .from(CHILDREN)
            .and_where(Expr::col((CHILDREN, "namespace")).equals((table, "namespace")))
            .and_where(Expr::col((CHILDREN, "task_id")).equals((table, "id")))
            .and_where(Expr::col((CHILDREN, "task_incarnation")).equals((table, "incarnation")))
            .to_owned()
    }

    pub(in crate::storage::sql) fn retained_graph_child(&self) -> SelectStatement {
        self.graph_child_link()
            .and_where(Expr::exists(self.retained_graph_root(CHILDREN)))
            .to_owned()
    }

    /// 按已读到的行取值，不与外层表关联：TiDB 会把投影里的关联 EXISTS 改写成扫全表的半连接。
    pub(in crate::storage::sql) fn retained_graph_child_for(
        &self,
        id: &str,
        incarnation: &str,
    ) -> SelectStatement {
        Query::select()
            .expr(Expr::val(1_i64))
            .from(CHILDREN)
            .and_where(Expr::col((CHILDREN, "namespace")).eq(self.namespace.clone()))
            .and_where(Expr::col((CHILDREN, "task_id")).eq(id))
            .and_where(Expr::col((CHILDREN, "task_incarnation")).eq(incarnation))
            .and_where(Expr::exists(self.retained_graph_root(CHILDREN)))
            .to_owned()
    }

    pub(super) fn retained_graph_root(&self, outer: &'static str) -> SelectStatement {
        Query::select()
            .expr(Expr::val(1_i64))
            .from_as(super::super::TABLE, "graph_root")
            .and_where(Expr::col(("graph_root", "namespace")).equals((outer, "namespace")))
            .and_where(Expr::col(("graph_root", "id")).equals((outer, "root_id")))
            .and_where(Expr::col(("graph_root", "incarnation")).equals((outer, "root_incarnation")))
            .cond_where(
                Cond::any()
                    .add(Expr::col(("graph_root", "format_version")).ne(super::super::FORMAT))
                    .add(
                        Expr::col(("graph_root", "state"))
                            .is_not_in(super::super::record::TERMINAL_STATES),
                    )
                    .add(Expr::col(("graph_root", "expires")).gt(self.now())),
            )
            .to_owned()
    }
}
