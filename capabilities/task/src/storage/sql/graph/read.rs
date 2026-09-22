use super::{
    transaction, GraphChildrenQuery, GraphProgress, SqlTaskStore, StoredGraphChild, TaskLease,
    TaskStoreError, CHILDREN,
};
use crate::{ChildKey, TaskId};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query, SelectStatement};
use sea_orm::ConnectionTrait;

impl SqlTaskStore {
    pub(super) fn graph_children_select(
        &self,
        id: TaskId,
        incarnation: [u8; 16],
    ) -> SelectStatement {
        let table = super::super::TABLE;
        Query::select()
            .from(CHILDREN)
            .left_join(
                table,
                Cond::all()
                    .add(Expr::col((CHILDREN, "namespace")).equals((table, "namespace")))
                    .add(Expr::col((CHILDREN, "task_id")).equals((table, "id")))
                    .add(Expr::col((CHILDREN, "task_incarnation")).equals((table, "incarnation"))),
            )
            .and_where(Expr::col((CHILDREN, "namespace")).eq(self.namespace.clone()))
            .and_where(Expr::col((CHILDREN, "root_id")).eq(id.to_string()))
            .and_where(Expr::col((CHILDREN, "root_incarnation")).eq(const_hex::encode(incarnation)))
            .to_owned()
    }

    pub(super) async fn read_graph_progress(
        &self,
        root: TaskLease,
    ) -> Result<Option<GraphProgress>, TaskStoreError> {
        let Some(transaction) = self.graph_transaction(root).await? else {
            return Ok(None);
        };
        let result = async {
            let Some(graph) = self
                .read_graph_record(&transaction, root.id, root.incarnation)
                .await?
            else {
                return Ok(None);
            };
            let stats = self
                .graph_child_stats(&transaction, root.id, root.incarnation, graph.emitted)
                .await?;
            Ok(Some(GraphProgress {
                graph,
                terminal_children: stats.terminal,
            }))
        }
        .await;
        transaction::complete(transaction, root, result).await
    }

    pub(super) async fn read_graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> Result<Option<Vec<StoredGraphChild>>, TaskStoreError> {
        query.validate()?;
        let Some(transaction) = self.graph_transaction(query.root).await? else {
            return Ok(None);
        };
        let result = async {
            let graph = self
                .read_graph_record(&transaction, query.root.id, query.root.incarnation)
                .await?
                .ok_or(TaskStoreError::CorruptRecord)?;
            let mut statement = self.graph_children_select(query.root.id, query.root.incarnation);
            statement
                .columns(super::super::record::COLUMNS.map(|column| (super::super::TABLE, column)))
                .columns([(CHILDREN, "ordinal"), (CHILDREN, "child_key")])
                .expr_as(Expr::col((CHILDREN, "format_version")), "link_format")
                .order_by((CHILDREN, "ordinal"), Order::Asc)
                .limit(query.limit as u64);
            if let Some(after) = query.after {
                statement.and_where(Expr::col((CHILDREN, "ordinal")).gt(i64::from(after)));
            }
            let rows = transaction
                .query_all(&statement)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?;
            let start = query.after.map_or(0, |ordinal| u64::from(ordinal) + 1);
            let expected = std::cmp::min(
                u64::from(graph.emitted).saturating_sub(start),
                query.limit as u64,
            );
            if rows.len() as u64 != expected {
                return Err(TaskStoreError::CorruptRecord);
            }
            let mut children = Vec::with_capacity(rows.len());
            for row in rows {
                let corrupt = |_| TaskStoreError::CorruptRecord;
                if row.try_get::<i64>("", "link_format").map_err(corrupt)? != super::super::FORMAT {
                    return Err(TaskStoreError::CorruptRecord);
                }
                let ordinal = u32::try_from(row.try_get::<i64>("", "ordinal").map_err(corrupt)?)
                    .map_err(|_| TaskStoreError::CorruptRecord)?;
                if u64::from(ordinal) != start + children.len() as u64 {
                    return Err(TaskStoreError::CorruptRecord);
                }
                let key = String::from_utf8(row.try_get("", "child_key").map_err(corrupt)?)
                    .map_err(|_| TaskStoreError::CorruptRecord)?;
                let key = ChildKey::new(key).map_err(|_| TaskStoreError::CorruptRecord)?;
                let task = super::super::record::decode(row)?;
                if task.admission.task_type != graph.definition.child_type
                    || task
                        .result
                        .as_ref()
                        .is_some_and(|result| result.len() > graph.definition.child_result_bytes)
                {
                    return Err(TaskStoreError::CorruptRecord);
                }
                children.push(StoredGraphChild { ordinal, key, task });
            }
            Ok(Some(children))
        }
        .await;
        transaction::complete(transaction, query.root, result).await
    }
}
