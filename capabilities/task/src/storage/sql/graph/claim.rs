use super::{SqlTaskStore, TaskLease, TaskStoreError};
use crate::storage::StoredTask;
use crate::TaskId;
use sea_orm::sea_query::{Expr, ExprTrait, UpdateStatement};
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
            if !self.lock_graph_root(&transaction, parent).await? {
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
