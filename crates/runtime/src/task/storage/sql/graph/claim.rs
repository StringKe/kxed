use super::super::claim::ClaimCandidate;
use super::links::GraphKey;
use super::{SqlTaskStore, StoredGraph, TaskStoreError};
use crate::task::TaskId;
use sea_orm::{DatabaseTransaction, QueryResult};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(in crate::task::storage::sql) struct ChildPlacement {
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
    /// 在获取图行锁后重新统计在途配额并放行子任务；返回未取得锁的 root 列表，以及是否存在仍可推进但因锁竞争跳过的图供调用方快速重领。
    pub(in crate::task::storage::sql) async fn admit_graph_children(
        &self,
        transaction: &DatabaseTransaction,
        graphs: BTreeMap<GraphKey, Vec<(u32, ClaimCandidate)>>,
    ) -> Result<(Vec<ClaimCandidate>, Vec<GraphKey>, bool), TaskStoreError> {
        let roots = graphs.keys().copied().collect::<Vec<_>>();
        let mut held = self.lock_claim_graphs(transaction, &roots).await?;
        let live = self.live_claim_roots(transaction, &roots).await?;
        held.retain(|root, _| live.contains(root));
        let mut skipped = roots
            .iter()
            .filter(|root| !held.contains_key(root))
            .copied()
            .collect::<Vec<_>>();
        let unlocked = skipped
            .iter()
            .filter(|root| live.contains(root))
            .copied()
            .collect::<Vec<_>>();
        let mut contended = false;
        if !unlocked.is_empty() {
            let present = self.present_graphs(transaction, &unlocked).await?;
            for root in unlocked.iter().filter(|root| !present.contains(root)) {
                self.table_state.quarantine.hold_root(*root);
            }
            contended = !present.is_empty();
        }
        if held.is_empty() {
            return Ok((Vec::new(), skipped, contended));
        }
        let locked = held.keys().copied().collect::<HashSet<_>>();
        let mut states = self.claim_graph_states(transaction, held).await?;
        let mut admitted = Vec::new();
        for (key, mut children) in graphs {
            if !locked.contains(&key) {
                continue;
            }
            // 损坏的图只隔离自身，按未拿到锁的 root 交还调用方，其余图与独立任务照常领取。
            let state = states.get_mut(&key).filter(|state| {
                children
                    .iter()
                    .all(|(ordinal, _)| *ordinal < state.graph.emitted)
            });
            let Some(state) = state else {
                self.table_state.quarantine.hold_root(key);
                skipped.push(key);
                continue;
            };
            children.sort_by_key(|(_, candidate)| {
                let admission = &candidate.record.admission;
                (admission.due_unix_ms, admission.id)
            });
            for (ordinal, candidate) in children {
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

    /// 损坏的图不放进结果，由调用方按缺失的图隔离。
    async fn claim_graph_states(
        &self,
        transaction: &DatabaseTransaction,
        held: HashMap<GraphKey, Option<StoredGraph>>,
    ) -> Result<HashMap<GraphKey, ClaimGraph>, TaskStoreError> {
        let decoded = held
            .into_iter()
            .filter_map(|(key, graph)| Some((key, graph?)))
            .collect::<Vec<_>>();
        let windows = decoded
            .iter()
            .map(|(key, graph)| (*key, graph.definition.reorder_window))
            .collect::<Vec<_>>();
        let mut summaries = self.child_frontiers(transaction, &windows, true).await?;
        let mut graphs = HashMap::with_capacity(decoded.len());
        for (key, graph) in decoded {
            let summary = summaries
                .remove(&key)
                .filter(|summary| summary.verify(graph.emitted).is_ok());
            let Some(summary) = summary else {
                continue;
            };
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
