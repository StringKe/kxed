use crate::state_machine::store::{MachineRecord, StoreError, TransitionRecord};
use sea_orm::{DbErr, QueryResult};

pub(super) fn decode_instance(row: &QueryResult) -> Result<MachineRecord, StoreError> {
    let version: i64 = row.try_get("", "version").map_err(unavailable)?;
    let data_raw: String = row.try_get("", "data").map_err(unavailable)?;
    Ok(MachineRecord {
        machine: row.try_get("", "machine").map_err(unavailable)?,
        entity_id: row.try_get("", "entity_id").map_err(unavailable)?,
        state: row.try_get("", "state").map_err(unavailable)?,
        version: u64::try_from(version)
            .map_err(|_| StoreError::Corrupted("negative instance version".to_owned()))?,
        data: parse_json(&data_raw)?,
        created_at_unix_ms: row.try_get("", "created_at").map_err(unavailable)?,
        updated_at_unix_ms: row.try_get("", "updated_at").map_err(unavailable)?,
    })
}

pub(super) fn decode_transition(row: &QueryResult) -> Result<TransitionRecord, StoreError> {
    let version: i64 = row.try_get("", "version").map_err(unavailable)?;
    let meta_raw: String = row.try_get("", "metadata").map_err(unavailable)?;
    let data_raw: String = row.try_get("", "data").map_err(unavailable)?;
    Ok(TransitionRecord {
        machine: row.try_get("", "machine").map_err(unavailable)?,
        entity_id: row.try_get("", "entity_id").map_err(unavailable)?,
        version: u64::try_from(version)
            .map_err(|_| StoreError::Corrupted("negative transition version".to_owned()))?,
        from_state: row.try_get("", "from_state").map_err(unavailable)?,
        to_state: row.try_get("", "to_state").map_err(unavailable)?,
        event: row.try_get("", "event").map_err(unavailable)?,
        actor: row.try_get("", "actor").map_err(unavailable)?,
        idempotency_key: row.try_get("", "idempotency_key").map_err(unavailable)?,
        metadata: parse_json(&meta_raw)?,
        data: parse_json(&data_raw)?,
        occurred_at_unix_ms: row.try_get("", "occurred_at").map_err(unavailable)?,
    })
}

pub(super) fn serialize_json(value: &serde_json::Value) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|error| StoreError::Corrupted(error.to_string()))
}

pub(super) fn parse_json(raw: &str) -> Result<serde_json::Value, StoreError> {
    serde_json::from_str(raw).map_err(|error| StoreError::Corrupted(error.to_string()))
}

pub(super) fn to_i64(value: u64) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| StoreError::Corrupted("version exceeds i64::MAX".to_owned()))
}

pub(super) fn unavailable(error: DbErr) -> StoreError {
    let kind = match error {
        DbErr::ConnectionAcquire(_) => "pool",
        DbErr::Conn(_) => "connection",
        DbErr::Exec(_) | DbErr::Query(_) => "statement",
        _ => "other",
    };
    tracing::debug!(kind, "state machine sql query failed");
    StoreError::Unavailable("sql backend query failed".to_owned())
}
