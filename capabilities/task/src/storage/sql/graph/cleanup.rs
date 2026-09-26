use super::{SqlTaskStore, TaskStoreError, CHILDREN, GRAPHS};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    pub(in crate::storage::sql) async fn prune_graphs(
        &self,
        limit: usize,
    ) -> Result<u64, TaskStoreError> {
        let mut removed = 0;
        for table in [CHILDREN, GRAPHS] {
            if removed == limit as u64 {
                break;
            }
            let mut expired = self
                .scope()
                .add(Expr::col("format_version").eq(super::super::FORMAT))
                .add(Expr::exists(self.retained_graph_root(table)).not());
            if table == GRAPHS {
                let children = Query::select()
                    .expr(Expr::val(1_i64))
                    .from(CHILDREN)
                    .and_where(Expr::col((CHILDREN, "namespace")).equals((GRAPHS, "namespace")))
                    .and_where(Expr::col((CHILDREN, "root_id")).equals((GRAPHS, "root_id")))
                    .and_where(
                        Expr::col((CHILDREN, "root_incarnation"))
                            .equals((GRAPHS, "root_incarnation")),
                    )
                    .to_owned();
                expired = expired.add(Expr::exists(children).not());
            }
            let mut query = Query::select()
                .columns(["root_id", "root_incarnation"])
                .from(table)
                .cond_where(expired.clone())
                .order_by("root_id", Order::Asc)
                .order_by("root_incarnation", Order::Asc)
                .to_owned();
            if table == CHILDREN {
                query.column("ordinal").order_by("ordinal", Order::Asc);
            }
            let rows = self
                .database
                .query_all_raw(self.limited(&query, limit as u64 - removed))
                .await
                .map_err(crate::storage::backend::unavailable)?;
            if rows.is_empty() {
                continue;
            }
            let mut selected = Cond::any();
            for row in rows {
                let corrupt = |_| TaskStoreError::CorruptRecord;
                let mut key = Cond::all()
                    .add(
                        Expr::col("root_id")
                            .eq(row.try_get::<String>("", "root_id").map_err(corrupt)?),
                    )
                    .add(
                        Expr::col("root_incarnation").eq(row
                            .try_get::<String>("", "root_incarnation")
                            .map_err(corrupt)?),
                    );
                if table == CHILDREN {
                    key = key.add(
                        Expr::col("ordinal")
                            .eq(row.try_get::<i64>("", "ordinal").map_err(corrupt)?),
                    );
                }
                selected = selected.add(key);
            }
            let delete = Query::delete()
                .from_table(table)
                .cond_where(expired)
                .cond_where(selected)
                .to_owned();
            let _writer = self.writer().await;
            removed += self
                .database
                .execute(&delete)
                .await
                .map_err(crate::storage::backend::unavailable)?
                .rows_affected();
        }
        Ok(removed)
    }
}
