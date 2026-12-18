use super::super::audit::Audit;
use super::super::condition::declared;
use super::super::graph::blocked::BlockedChildren;
use super::super::graph::candidates::Placements;
use super::super::graph::links::{GraphKey, TaskKey};
use super::super::{record, SqlTaskStore, TaskStoreError};
use super::{ClaimCandidate, WindowKey};
use crate::task::storage::StoredTaskType;
use sea_orm::sea_query::{Cond, SelectStatement};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr, QueryResult};
use std::collections::BTreeMap;
use std::time::Duration;

pub(super) struct Admitted {
    pub(super) candidates: Vec<ClaimCandidate>,
    pub(super) skipped: Vec<GraphKey>,
    pub(super) contended: bool,
    /// 本批有子任务经图行锁放行，图行锁持有至事务提交。
    pub(super) rooted: bool,
}

fn candidate(row: QueryResult, audit: Audit) -> Result<ClaimCandidate, TaskStoreError> {
    let incarnation = record::incarnation(&row)?;
    let generation = row
        .try_get::<i64>("", "generation")
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    generation
        .checked_add(1)
        .ok_or(TaskStoreError::CorruptRecord)?;
    let record = record::decode(row, audit)?;
    Ok(ClaimCandidate {
        record,
        incarnation,
        generation,
    })
}

impl SqlTaskStore {
    /// 后台份额占满时跳过预读，直接进领取事务，领取不排在后台读之后。
    pub(super) async fn has_candidate(&self, declarations: &Cond) -> Result<bool, TaskStoreError> {
        let permit = match self.control_gate.as_ref().filter(|_| self.gate_background) {
            Some(gate) => match gate.try_background() {
                Some(permit) => Some(permit),
                None => return Ok(true),
            },
            None => None,
        };
        let declarations = declarations.clone();
        self.with_permit(permit, move |store| async move {
            store
                .candidate_window(&store.database, &declarations, None, None, 1)
                .await
                .map(|window| !window.is_empty())
        })
        .await
    }

    /// 带限额的声明先确认有候选，空闲轮询不为每个限额读名额与限速行。
    pub(in crate::task::storage::sql) async fn has_claimable(
        &self,
        declarations: Vec<StoredTaskType>,
        lease_for: Duration,
    ) -> Result<bool, TaskStoreError> {
        let declarations =
            self.unexcluded(self.without_quarantined(declared(declarations), lease_for));
        self.has_candidate(&declarations).await
    }

    pub(super) async fn admit_candidates(
        &self,
        transaction: &DatabaseTransaction,
        candidates: Vec<ClaimCandidate>,
        placements: &Placements,
        blocked: &mut BlockedChildren,
    ) -> Result<Admitted, TaskStoreError> {
        let mut admitted = Vec::with_capacity(candidates.len());
        let mut graphs = BTreeMap::new();
        for candidate in candidates {
            match placements.get(&task_key(&candidate)) {
                Some(placement) => graphs
                    .entry((placement.root, placement.incarnation))
                    .or_insert_with(Vec::new)
                    .push((placement.ordinal, candidate)),
                None => admitted.push(candidate),
            }
        }
        if graphs.is_empty() {
            return Ok(Admitted {
                candidates: admitted,
                skipped: Vec::new(),
                contended: false,
                rooted: false,
            });
        }
        let (children, skipped, contended) = self.admit_graph_children(transaction, graphs).await?;
        // 未取得图行锁的 root 在本次领取后续页整图排除，避免逐页重复命中同一批子任务；下一事务重领时再尝试。
        for root in &skipped {
            blocked.update(*root, Some(0));
        }
        let rooted = !children.is_empty();
        admitted.extend(children);
        Ok(Admitted {
            candidates: admitted,
            skipped,
            contended,
            rooted,
        })
    }
}

pub(super) fn window_task(key: &WindowKey) -> TaskKey {
    (key.id.clone(), key.incarnation.clone())
}

pub(super) fn task_key(candidate: &ClaimCandidate) -> TaskKey {
    (
        candidate.record.admission.id.to_string(),
        const_hex::encode(candidate.incarnation),
    )
}

pub(in crate::task::storage::sql) async fn decode_all<C: ConnectionTrait>(
    connection: &C,
    query: &SelectStatement,
    store: &SqlTaskStore,
) -> Result<Vec<ClaimCandidate>, TaskStoreError> {
    decode_rows(connection.query_all(query).await, store)
}

/// 单行无法解释时只隔离这一行，不让整次领取失败停掉 dispatcher；读不出主键的行无法排除，仍让领取失败。
pub(in crate::task::storage::sql) fn decode_rows(
    rows: Result<Vec<QueryResult>, DbErr>,
    store: &SqlTaskStore,
) -> Result<Vec<ClaimCandidate>, TaskStoreError> {
    let rows = rows.map_err(|error| store.acquire_or_unavailable(error))?;
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let key = row
            .try_get::<String>("", "id")
            .and_then(|id| Ok((id, row.try_get::<String>("", "incarnation")?)));
        match candidate(row, store.audit) {
            Ok(candidate) => candidates.push(candidate),
            Err(TaskStoreError::CorruptRecord) => {
                let key = key.map_err(|_| TaskStoreError::CorruptRecord)?;
                store.table_state.quarantine.hold_task(key);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(candidates)
}
