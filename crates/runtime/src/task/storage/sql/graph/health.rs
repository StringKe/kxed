use super::{SqlTaskStore, TaskStoreError};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    pub(in crate::task::storage::sql) async fn check_graph_health(
        &self,
    ) -> Result<(), TaskStoreError> {
        let graphs = self.graphs_table();
        let children = self.graph_children_table();
        for (table, is_graphs) in [(graphs, true), (children, false)] {
            let mut invalid = Cond::any().add(Expr::col("format_version").ne(super::super::FORMAT));
            if is_graphs {
                invalid = invalid
                    .add(Expr::col("mode").is_not_in([1_i64, 2_i64]))
                    .add(Expr::col("phase").is_not_in(0_i64..3))
                    .add(Expr::col("sealed").is_not_in([0_i64, 1_i64]))
                    .add(Expr::col("emitted").lt(0_i64))
                    .add(Expr::col("emitted").gt(Expr::col("max_children")))
                    .add(Expr::col("reserved_bytes").lt(0_i64))
                    .add(Expr::col("reserved_bytes").gt(Expr::col("max_bytes")));
            } else {
                invalid = invalid.add(Expr::col("ordinal").lt(0_i64));
            }
            let query = Query::select()
                .column("format_version")
                .from(table)
                .cond_where(self.scope())
                .cond_where(invalid)
                .to_owned();
            if self
                .database
                .query_one_raw(self.limited(&query, 1))
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?
                .is_some()
            {
                return Err(TaskStoreError::CorruptRecord);
            }
        }
        Ok(())
    }
}
