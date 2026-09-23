use super::{SqlTaskStore, TaskLease, TaskStoreError, CHILDREN, GRAPHS};
use crate::storage::StoredTask;
use crate::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, SelectStatement, UpdateStatement};
use sea_orm::{ConnectionTrait, QueryResult};
use std::collections::HashMap;

pub(in crate::storage::sql) struct ChildPlacement {
    pub root: TaskId,
    pub incarnation: [u8; 16],
    pub ordinal: u32,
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
        let siblings = format!("FROM {CHILDREN} AS sibling WHERE sibling.namespace = {CHILDREN}.namespace AND sibling.root_id = {CHILDREN}.root_id AND sibling.root_incarnation = {CHILDREN}.root_incarnation");
        // 标量查询固定按任务主键查找，避免低估 namespace 行数时反复扫描整个待执行集合。
        let task = format!("FROM {table} AS child_task WHERE child_task.namespace = sibling.namespace AND child_task.id = sibling.task_id AND child_task.incarnation = sibling.task_incarnation");
        let capacity = format!("(SELECT COUNT(*) {siblings} AND (SELECT CASE WHEN child_task.state BETWEEN 0 AND 5 THEN child_task.lease_until ELSE 0 END {task}) > {}) < candidate_graph.max_in_flight", self.clock);
        // 初始窗口没有更早的阻塞项，短路也阻止查询优化器将逐行子查询展开为重复扫描。
        let window = format!("{CHILDREN}.ordinal < candidate_graph.reorder_window OR NOT EXISTS (SELECT 1 {siblings} AND sibling.ordinal <= {CHILDREN}.ordinal - candidate_graph.reorder_window AND (SELECT child_task.state {task}) BETWEEN 0 AND 5)");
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

    pub(in crate::storage::sql) async fn claim_graph_children(
        &self,
        root: TaskId,
        incarnation: [u8; 16],
        mut candidates: Vec<(u32, TaskLease, UpdateStatement)>,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        candidates.sort_by_key(|(_, lease, _)| lease.id);
        let transaction = self.begin_transaction().await?;
        let result = async {
            let parent = self
                .by_id(root)
                .add(Expr::col("incarnation").eq(const_hex::encode(incarnation)))
                .add(Expr::col("format_version").eq(super::super::FORMAT))
                .add(Expr::col("state").is_in(0_i64..6));
            // 同图候选共享 parent -> child 锁序和一次配额检查，避免逐项重复统计与提交。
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
                return Ok(Vec::new());
            }
            let graph = self
                .read_graph_record(&transaction, root, incarnation)
                .await?
                .ok_or(TaskStoreError::CorruptRecord)?;
            let mut stats = self
                .graph_child_stats(&transaction, root, incarnation, graph.emitted)
                .await?;
            let mut leases = HashMap::with_capacity(candidates.len());
            for (ordinal, lease, statement) in candidates {
                if ordinal >= graph.emitted {
                    return Err(TaskStoreError::CorruptRecord);
                }
                if stats.active >= graph.definition.max_in_flight
                    || u64::from(ordinal)
                        >= u64::from(stats.first_pending)
                            + u64::from(graph.definition.reorder_window)
                {
                    continue;
                }
                if transaction
                    .execute(&statement)
                    .await
                    .map_err(|_| TaskStoreError::Unavailable)?
                    .rows_affected()
                    == 1
                {
                    stats.active += 1;
                    leases.insert(lease.id, lease);
                }
            }
            self.read_claimed_batch(&transaction, &leases).await
        }
        .await;
        match result {
            Ok(claimed) => {
                transaction
                    .commit()
                    .await
                    .map_err(|_| TaskStoreError::Unavailable)?;
                Ok(claimed)
            }
            Err(error) => {
                let _ = transaction.rollback().await;
                Err(error)
            }
        }
    }
}
