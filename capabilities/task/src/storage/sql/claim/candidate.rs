use super::super::audit::Audit;
use super::super::{record, SqlTaskStore, TaskStoreError};
use super::ClaimCandidate;
use sea_orm::sea_query::{Cond, SelectStatement};
use sea_orm::{ConnectionTrait, DbErr, QueryResult};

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
    pub(super) async fn has_candidate(&self, declarations: &Cond) -> Result<bool, TaskStoreError> {
        self.candidate_window(&self.database, declarations, None, None, 1)
            .await
            .map(|window| !window.is_empty())
    }
}

pub(in crate::storage::sql) async fn decode_all<C: ConnectionTrait>(
    connection: &C,
    query: &SelectStatement,
    audit: Audit,
) -> Result<Vec<ClaimCandidate>, TaskStoreError> {
    decode_rows(connection.query_all(query).await, audit)
}

pub(in crate::storage::sql) fn decode_rows(
    rows: Result<Vec<QueryResult>, DbErr>,
    audit: Audit,
) -> Result<Vec<ClaimCandidate>, TaskStoreError> {
    rows.map_err(crate::storage::backend::unavailable)?
        .into_iter()
        .map(|row| candidate(row, audit))
        .collect()
}
