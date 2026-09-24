use super::{SqlTaskStore, CHILDREN, GRAPHS};
use sea_orm::sea_query::{
    Asterisk, CommonTableExpression, Cond, Expr, ExprTrait, Query, SelectStatement, WithClause,
};

impl SqlTaskStore {
    pub(in crate::storage::sql) fn with_graph_parent(
        &self,
        mut query: SelectStatement,
    ) -> SelectStatement {
        for (column, alias) in [
            ("root_id", "graph_root"),
            ("root_incarnation", "graph_incarnation"),
            ("ordinal", "graph_ordinal"),
            ("format_version", "graph_format"),
        ] {
            query.expr_as(Expr::cust(child_column(column)), alias);
        }
        let candidates = CommonTableExpression::new()
            .table_name("candidate_tasks")
            .query(query)
            .materialized(true)
            .to_owned();
        let capacity = CommonTableExpression::new()
            .table_name("candidate_stats")
            .query(self.pending_graph_capacity())
            .materialized(true)
            .to_owned();
        let roots = CommonTableExpression::new()
            .table_name("candidate_roots")
            .query(
                Query::select()
                    .distinct()
                    .column("namespace")
                    .expr_as(Expr::col("graph_root"), "root_id")
                    .expr_as(Expr::col("graph_incarnation"), "root_incarnation")
                    .from("candidate_tasks")
                    .and_where(Expr::col("graph_root").is_not_null())
                    .to_owned(),
            )
            .materialized(true)
            .to_owned();
        let active = parent_column("candidate_stats", "active");
        let first_pending = parent_column("candidate_stats", "first_pending");
        let max_in_flight = parent_column(GRAPHS, "max_in_flight");
        let reorder_window = parent_column(GRAPHS, "reorder_window");
        // LIMIT 前过滤整图配额与顺序窗口；真正领取仍在锁住 parent 后重新核验。
        Query::select()
            .with_cte(WithClause::new().cte(candidates).cte(roots).cte(capacity).to_owned())
            .column(Asterisk)
            .from("candidate_tasks")
            .cond_where(
                Cond::any()
                    .add(Expr::col("graph_root").is_null())
                    .add(Expr::cust(format!("{max_in_flight} IS NULL")))
                    .add(Expr::cust(format!("COALESCE({active}, 0) < {max_in_flight} AND ({first_pending} IS NULL OR graph_ordinal < {first_pending} + {reorder_window})"))),
            )
            .to_owned()
    }

    fn pending_graph_capacity(&self) -> SelectStatement {
        let state = super::stats::child_task_column("state");
        let lease_until = super::stats::child_task_column("lease_until");
        // 只统计本轮候选所属的图，已结束且仍在保留期内的图不能增加每次领取的成本。
        Query::select()
            .columns(["namespace", "root_id", "root_incarnation"])
            .expr_as(
                graph_stat(&format!(
                    "SUM(CASE WHEN {state} BETWEEN 0 AND 5 AND {lease_until} > {} THEN 1 ELSE 0 END)",
                    self.clock
                )),
                "active",
            )
            .expr_as(
                graph_stat(&format!("MIN(CASE WHEN {state} BETWEEN 0 AND 5 THEN ordinal END)")),
                "first_pending",
            )
            .from("candidate_roots")
            .to_owned()
    }
}

fn graph_stat(expression: &str) -> sea_orm::sea_query::SimpleExpr {
    Expr::cust(format!("(SELECT {expression} FROM {CHILDREN} WHERE {CHILDREN}.namespace = candidate_roots.namespace AND {CHILDREN}.root_id = candidate_roots.root_id AND {CHILDREN}.root_incarnation = candidate_roots.root_incarnation)"))
}

fn child_column(column: &str) -> String {
    let table = super::super::TABLE;
    // 新 namespace 的行数估计可能为 1；相关子查询保留完整主键，避免连接退化成乘积扫描。
    format!("(SELECT child.{column} FROM {CHILDREN} AS child WHERE child.namespace = {table}.namespace AND child.task_id = {table}.id AND child.task_incarnation = {table}.incarnation)")
}

fn parent_column(table: &str, column: &str) -> String {
    format!("(SELECT parent.{column} FROM {table} AS parent WHERE parent.namespace = candidate_tasks.namespace AND parent.root_id = candidate_tasks.graph_root AND parent.root_incarnation = candidate_tasks.graph_incarnation)")
}
