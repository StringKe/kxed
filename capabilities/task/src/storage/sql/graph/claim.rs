use super::{SqlTaskStore, TaskStoreError, CHILDREN};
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
