use super::super::audit::Audit;
use super::super::condition::declared;
use super::super::{record, SqlTaskStore, TaskStoreError};
use super::ClaimCandidate;
use crate::storage::StoredTaskType;
use sea_orm::sea_query::{Cond, SelectStatement};
use sea_orm::{ConnectionTrait, DbErr, QueryResult};
use std::time::Duration;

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
    pub(in crate::storage::sql) async fn has_claimable(
        &self,
        declarations: Vec<StoredTaskType>,
        lease_for: Duration,
    ) -> Result<bool, TaskStoreError> {
        let declarations =
            self.unexcluded(self.without_quarantined(declared(declarations), lease_for));
        self.has_candidate(&declarations).await
    }
}

pub(in crate::storage::sql) async fn decode_all<C: ConnectionTrait>(
    connection: &C,
    query: &SelectStatement,
    store: &SqlTaskStore,
) -> Result<Vec<ClaimCandidate>, TaskStoreError> {
    decode_rows(connection.query_all(query).await, store)
}

/// 单行无法解释时只隔离这一行，不让整次领取失败停掉 dispatcher；读不出主键的行无法排除，仍让领取失败。
pub(in crate::storage::sql) fn decode_rows(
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
                store.quarantine.hold_task(key);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(candidates)
}
