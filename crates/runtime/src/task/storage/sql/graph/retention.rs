use super::SqlTaskStore;
use sea_orm::sea_query::{Alias, Cond, Expr, ExprTrait, Query, SelectStatement};

impl SqlTaskStore {
    pub(in crate::task::storage::sql) fn graph_child_link(&self) -> SelectStatement {
        let table = self.records_table();
        let children = self.graph_children_table();
        Query::select()
            .expr(Expr::val(1_i64))
            .from(children.clone())
            .and_where(
                Expr::col((children.clone(), "namespace")).equals((table.clone(), "namespace")),
            )
            .and_where(Expr::col((children.clone(), "task_id")).equals((table.clone(), "id")))
            .and_where(Expr::col((children, "task_incarnation")).equals((table, "incarnation")))
            .to_owned()
    }

    /// 按已读到的行取值，不与外层表关联：TiDB 会把投影里的关联 EXISTS 改写成扫全表的半连接。
    pub(in crate::task::storage::sql) fn retained_graph_child_for(
        &self,
        id: &str,
        incarnation: &str,
    ) -> SelectStatement {
        let children = self.graph_children_table();
        Query::select()
            .expr(Expr::val(1_i64))
            .from(children.clone())
            .and_where(Expr::col((children.clone(), "namespace")).eq(self.namespace.clone()))
            .and_where(Expr::col((children.clone(), "task_id")).eq(id))
            .and_where(Expr::col((children.clone(), "task_incarnation")).eq(incarnation))
            .and_where(Expr::exists(self.retained_graph_root(children)))
            .to_owned()
    }

    pub(super) fn retained_graph_root(&self, outer: Alias) -> SelectStatement {
        Query::select()
            .expr(Expr::val(1_i64))
            .from_as(self.records_table(), "graph_root")
            .and_where(Expr::col(("graph_root", "namespace")).equals((outer.clone(), "namespace")))
            .and_where(Expr::col(("graph_root", "id")).equals((outer.clone(), "root_id")))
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
