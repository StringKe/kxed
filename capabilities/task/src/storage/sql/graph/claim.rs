use super::super::claim::ClaimCandidate;
use super::links::GraphKey;
use super::{record, SqlTaskStore, StoredGraph, TaskStoreError, GRAPHS};
use crate::TaskId;
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(in crate::storage::sql) struct ChildPlacement {
    pub root: TaskId,
    pub incarnation: [u8; 16],
    pub ordinal: u32,
}

struct ClaimGraph {
    graph: StoredGraph,
    active: u32,
    first_pending: u32,
}

impl SqlTaskStore {
    /// 配额在 root 行锁之后的新语句中统计，因此能看到先前持有该 root 的领取者已提交的租约。
    /// 返回没拿到锁的 root，以及其中是否有仍可推进的 root 因被其他事务锁住而跳过，后者需要调用方很快重领。
    pub(in crate::storage::sql) async fn admit_graph_children(
        &self,
        transaction: &DatabaseTransaction,
        graphs: BTreeMap<GraphKey, Vec<(u32, ClaimCandidate)>>,
    ) -> Result<(Vec<ClaimCandidate>, Vec<GraphKey>, bool), TaskStoreError> {
        let roots = graphs.keys().copied().collect::<Vec<_>>();
        let locked = self.lock_claim_roots(transaction, &roots).await?;
        let skipped = roots
            .iter()
            .filter(|root| !locked.contains(root))
            .copied()
            .collect::<Vec<_>>();
        let contended =
            !skipped.is_empty() && self.live_claim_roots(transaction, &roots).await? > locked.len();
        if locked.is_empty() {
            return Ok((Vec::new(), skipped, contended));
        }
        let mut states = self.read_claim_graphs(transaction, &locked).await?;
        let mut admitted = Vec::new();
        for (key, mut children) in graphs {
            if !locked.contains(&key) {
                continue;
            }
            let state = states.get_mut(&key).ok_or(TaskStoreError::CorruptRecord)?;
            children.sort_by_key(|(_, candidate)| {
                let admission = &candidate.record.admission;
                (admission.due_unix_millis, admission.id)
            });
            for (ordinal, candidate) in children {
                if ordinal >= state.graph.emitted {
                    return Err(TaskStoreError::CorruptRecord);
                }
                if state.active >= state.graph.definition.max_in_flight
                    || u64::from(ordinal)
                        >= u64::from(state.first_pending)
                            + u64::from(state.graph.definition.reorder_window)
                {
                    continue;
                }
                state.active += 1;
                admitted.push(candidate);
            }
        }
        Ok((admitted, skipped, contended))
    }

    async fn read_claim_graphs(
        &self,
        transaction: &DatabaseTransaction,
        roots: &HashSet<GraphKey>,
    ) -> Result<HashMap<GraphKey, ClaimGraph>, TaskStoreError> {
        let roots = roots.iter().copied().collect::<Vec<_>>();
        let query = Query::select()
            .columns(record::COLUMNS.map(|column| (GRAPHS, column)))
            .from(GRAPHS)
            .cond_where(self.graph_keys(GRAPHS, &roots))
            .to_owned();
        let rows = transaction
            .query_all(&query)
            .await
            .map_err(crate::storage::backend::unavailable)?;
        let decoded = rows
            .into_iter()
            .map(|row| Ok((graph_key(&row)?, record::decode(row)?)))
            .collect::<Result<Vec<_>, TaskStoreError>>()?;
        let windows = decoded
            .iter()
            .map(|(key, graph)| (*key, graph.definition.reorder_window))
            .collect::<Vec<_>>();
        let mut summaries = self.child_frontiers(transaction, &windows).await?;
        let mut graphs = HashMap::with_capacity(decoded.len());
        for (key, graph) in decoded {
            let summary = summaries
                .remove(&key)
                .ok_or(TaskStoreError::CorruptRecord)?;
            summary.verify(graph.emitted)?;
            graphs.insert(
                key,
                ClaimGraph {
                    first_pending: summary.first_pending.unwrap_or(graph.emitted),
                    active: summary.active,
                    graph,
                },
            );
        }
        Ok(graphs)
    }
}

pub(super) fn graph_key(row: &QueryResult) -> Result<GraphKey, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    let root = row
        .try_get::<String>("", "root_id")
        .map_err(corrupt)?
        .parse()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    let incarnation = const_hex::decode_to_array(
        row.try_get::<String>("", "root_incarnation")
            .map_err(corrupt)?,
    )
    .map_err(|_| TaskStoreError::CorruptRecord)?;
    Ok((root, incarnation))
}
