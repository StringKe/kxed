use super::record::{corrupt, declaration};
use crate::storage::{
    GraphDefinition, GraphPhase, StoredGraph, StoredTaskType, TaskLease, TaskStoreError,
};
use crate::TaskMode;
use bytes::Bytes;
use fred::types::Value;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(super) struct GraphRecord {
    format: u8,
    root_id: String,
    root_incarnation: String,
    definition_hash: String,
    mode: u8,
    #[serde(with = "super::record::key_text")]
    child_kind: u64,
    child_identity: String,
    child_version: u32,
    child_type_hash: String,
    child_result_bytes: usize,
    max_children: u32,
    max_bytes: String,
    max_in_flight: u32,
    reorder_window: u32,
    phase: u8,
    sealed: bool,
    emitted: u32,
    reserved_bytes: String,
    closed: bool,
    expires: String,
}

impl GraphRecord {
    pub fn new(root: TaskLease, definition: &GraphDefinition) -> Result<Self, TaskStoreError> {
        let mut record = Self {
            format: 1,
            root_id: root.id.to_string(),
            root_incarnation: const_hex::encode(root.incarnation),
            definition_hash: String::new(),
            mode: match definition.mode {
                TaskMode::Map => 1,
                TaskMode::MapReduce => 2,
                TaskMode::Normal => return Err(TaskStoreError::InvalidRecord),
            },
            child_kind: definition.child_type.kind,
            child_identity: definition.child_type.identity.clone(),
            child_version: definition.child_type.version,
            child_type_hash: declaration(&definition.child_type),
            child_result_bytes: definition.child_result_bytes,
            max_children: definition.max_children,
            max_bytes: definition.max_bytes.to_string(),
            max_in_flight: definition.max_in_flight,
            reorder_window: definition.reorder_window,
            phase: 0,
            sealed: false,
            emitted: 0,
            reserved_bytes: "0".into(),
            closed: false,
            expires: "0".into(),
        };
        let mut digest = blake3::Hasher::new_derive_key("kxed.task.redis.graph-definition.v1");
        digest.update(&serde_json::to_vec(&record).map_err(corrupt)?);
        digest.update(&definition.cancelled_child_result);
        record.definition_hash = digest.finalize().to_hex().to_string();
        Ok(record)
    }
}

pub(super) fn decode(root: TaskLease, value: Value) -> Result<StoredGraph, TaskStoreError> {
    let (json, cancelled_child_result, mapper_state): (String, Bytes, Option<Bytes>) =
        value.convert().map_err(corrupt)?;
    let record: GraphRecord = serde_json::from_str(&json).map_err(corrupt)?;
    let definition = GraphDefinition {
        mode: match record.mode {
            1 => TaskMode::Map,
            2 => TaskMode::MapReduce,
            _ => return Err(TaskStoreError::CorruptRecord),
        },
        child_type: StoredTaskType {
            kind: record.child_kind,
            identity: record.child_identity.clone(),
            version: record.child_version,
        },
        child_result_bytes: record.child_result_bytes,
        max_children: record.max_children,
        max_bytes: super::record::decimal(&record.max_bytes)?,
        max_in_flight: record.max_in_flight,
        reorder_window: record.reorder_window,
        cancelled_child_result,
    };
    definition.validate().map_err(corrupt)?;
    let expected = GraphRecord::new(root, &definition)?;
    let phase = match record.phase {
        0 => GraphPhase::Mapping,
        1 => GraphPhase::Waiting,
        2 => GraphPhase::Reducing,
        _ => return Err(TaskStoreError::CorruptRecord),
    };
    let reserved_bytes = super::record::decimal(&record.reserved_bytes)?;
    if record.format != 1
        || record.closed
        || record.root_id != expected.root_id
        || record.root_incarnation != expected.root_incarnation
        || record.definition_hash != expected.definition_hash
        || record.child_type_hash != expected.child_type_hash
        || record.emitted > definition.max_children
        || reserved_bytes > definition.max_bytes
        || (phase != GraphPhase::Mapping && !record.sealed)
        || (phase == GraphPhase::Mapping && mapper_state.is_some())
        || (phase != GraphPhase::Mapping
            && (definition.mode == TaskMode::MapReduce) != mapper_state.is_some())
        || mapper_state
            .as_ref()
            .is_some_and(|bytes| bytes.len() > crate::storage::MAX_STORED_TASK_BYTES)
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(StoredGraph {
        definition,
        phase,
        sealed: record.sealed,
        emitted: record.emitted,
        reserved_bytes,
        mapper_state,
    })
}
