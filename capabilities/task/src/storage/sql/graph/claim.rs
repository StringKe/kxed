use super::{SqlTaskStore, TaskStoreError, CHILDREN, GRAPHS};
use crate::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement, UpdateStatement};
use sea_orm::{ConnectionTrait, QueryResult, TransactionTrait};

pub(in crate::storage::sql) struct ChildPlacement {
    root: TaskId,
    incarnation: [u8; 16],
    ordinal: u32,
}

pub(in crate::storage::sql) fn placement(
    row: &QueryResult,
) -> Result<Option<ChildPlacement>, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    let Some(id) = row
        .try_get::<Option<String>>("", "graph_root")
        .map_err(corrupt)?
    else {
        return Ok(None);
    };
    if row.try_get::<i64>("", "graph_format").map_err(corrupt)? != super::super::FORMAT {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(Some(ChildPlacement {
        root: id.parse().map_err(|_| TaskStoreError::CorruptRecord)?,
        incarnation: const_hex::decode_to_array(
            row.try_get::<String>("", "graph_incarnation")
                .map_err(corrupt)?,
        )
        .map_err(|_| TaskStoreError::CorruptRecord)?,
        ordinal: u32::try_from(row.try_get::<i64>("", "graph_ordinal").map_err(corrupt)?)
            .map_err(|_| TaskStoreError::CorruptRecord)?,
    }))
}

impl SqlTaskStore {
    pub(in crate::storage::sql) fn with_graph_parent(
        &self,
        mut query: SelectStatement,
    ) -> SelectStatement {
        let table = super::super::TABLE;
        query
            .left_join(
                CHILDREN,
                Cond::all()
                    .add(Expr::col((CHILDREN, "namespace")).equals((table, "namespace")))
                    .add(Expr::col((CHILDREN, "task_id")).equals((table, "id")))
                    .add(Expr::col((CHILDREN, "task_incarnation")).equals((table, "incarnation"))),
            )
            .expr_as(Expr::col((CHILDREN, "root_id")), "graph_root")
            .expr_as(
                Expr::col((CHILDREN, "root_incarnation")),
                "graph_incarnation",
            )
            .expr_as(Expr::col((CHILDREN, "ordinal")), "graph_ordinal")
            .expr_as(Expr::col((CHILDREN, "format_version")), "graph_format");
        let siblings = format!("FROM {CHILDREN} AS sibling JOIN {table} AS child_task ON child_task.namespace = sibling.namespace AND child_task.id = sibling.task_id AND child_task.incarnation = sibling.task_incarnation WHERE sibling.namespace = {CHILDREN}.namespace AND sibling.root_id = {CHILDREN}.root_id AND sibling.root_incarnation = {CHILDREN}.root_incarnation");
        let capacity = format!("(SELECT COUNT(*) {siblings} AND child_task.state BETWEEN 0 AND 5 AND child_task.lease_until > {}) < candidate_graph.max_in_flight", self.clock);
        let window = format!("NOT EXISTS (SELECT 1 {siblings} AND child_task.state BETWEEN 0 AND 5 AND sibling.ordinal + candidate_graph.reorder_window <= {CHILDREN}.ordinal)");
        let graph = Query::select()
            .expr(Expr::cust("1"))
            .from_as(GRAPHS, "candidate_graph")
            .and_where(Expr::col(("candidate_graph", "namespace")).equals((CHILDREN, "namespace")))
            .and_where(Expr::col(("candidate_graph", "root_id")).equals((CHILDREN, "root_id")))
            .and_where(
                Expr::col(("candidate_graph", "root_incarnation"))
                    .equals((CHILDREN, "root_incarnation")),
            )
            .to_owned();
        // LIMIT 前排除被整图容量或顺序窗口阻塞的 child，防止单条候选永久挡住后续任务。
        query.cond_where(
            Cond::any()
                .add(Expr::col((CHILDREN, "root_id")).is_null())
                .add(Expr::exists(graph.clone()).not())
                .add(Expr::exists(
                    graph
                        .to_owned()
                        .and_where(Expr::cust(capacity))
                        .and_where(Expr::cust(window))
                        .to_owned(),
                )),
        );
        query
    }

    pub(in crate::storage::sql) async fn claim_graph_child(
        &self,
        id: TaskId,
        placement: ChildPlacement,
        statement: UpdateStatement,
    ) -> Result<bool, TaskStoreError> {
        let transaction = self
            .database
            .begin()
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let result = async {
            let parent = self
                .by_id(placement.root)
                .add(Expr::col("incarnation").eq(const_hex::encode(placement.incarnation)))
                .add(Expr::col("format_version").eq(super::super::FORMAT))
                .add(Expr::col("state").is_in(0_i64..6));
            // 所有节点按 parent -> child 取得锁，并发配额因此是整张图的配额。
            let lock = Query::update()
                .table(super::super::TABLE)
                .value("lease_until", Expr::col("lease_until"))
                .cond_where(parent.clone())
                .to_owned();
            transaction
                .execute(&lock)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?;
            let parent = Query::select()
                .column("id")
                .from(super::super::TABLE)
                .cond_where(parent)
                .to_owned();
            if transaction
                .query_one(&parent)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?
                .is_none()
            {
                return Ok(false);
            }
            let graph = self
                .read_graph_record(&transaction, placement.root, placement.incarnation)
                .await?
                .ok_or(TaskStoreError::CorruptRecord)?;
            let stats = self
                .graph_child_stats(
                    &transaction,
                    placement.root,
                    placement.incarnation,
                    graph.emitted,
                )
                .await?;
            if placement.ordinal >= graph.emitted {
                return Err(TaskStoreError::CorruptRecord);
            }
            if stats.active >= graph.definition.max_in_flight
                || u64::from(placement.ordinal)
                    >= u64::from(stats.first_pending) + u64::from(graph.definition.reorder_window)
            {
                return Ok(false);
            }
            Ok(transaction
                .execute(&statement)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?
                .rows_affected()
                == 1)
        }
        .await;
        match result {
            Ok(claimed) => {
                transaction
                    .commit()
                    .await
                    .map_err(|_| TaskStoreError::CommitUnknown(id))?;
                Ok(claimed)
            }
            Err(error) => {
                let _ = transaction.rollback().await;
                Err(error)
            }
        }
    }
}
