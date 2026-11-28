use crate::task::storage::{
    GraphDefinition, GraphPhase, StoredGraph, StoredTaskType, TaskStoreError,
};
use crate::task::TaskMode;
use sea_orm::QueryResult;

pub(super) const COLUMNS: [&str; 19] = [
    "namespace",
    "root_id",
    "root_incarnation",
    "format_version",
    "mode",
    "child_kind",
    "child_name",
    "child_version",
    "child_result_bytes",
    "max_children",
    "max_bytes",
    "max_in_flight",
    "reorder_window",
    "cancelled_child_result",
    "phase",
    "sealed",
    "emitted",
    "reserved_bytes",
    "mapper_state",
];

pub(super) fn decode(row: QueryResult) -> Result<StoredGraph, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    if row.try_get::<i64>("", "format_version").map_err(corrupt)? != super::super::FORMAT {
        return Err(TaskStoreError::CorruptRecord);
    }
    let number = |name: &str| -> Result<u32, TaskStoreError> {
        u32::try_from(row.try_get::<i64>("", name).map_err(corrupt)?)
            .map_err(|_| TaskStoreError::CorruptRecord)
    };
    let wide = |name: &str| -> Result<u64, TaskStoreError> {
        u64::try_from(row.try_get::<i64>("", name).map_err(corrupt)?)
            .map_err(|_| TaskStoreError::CorruptRecord)
    };
    let mode = match number("mode")? {
        1 => TaskMode::Map,
        2 => TaskMode::MapReduce,
        _ => return Err(TaskStoreError::CorruptRecord),
    };
    let definition = GraphDefinition {
        mode,
        child_type: StoredTaskType {
            kind: crate::task::storage::sql::condition::key_from_column(
                row.try_get::<i64>("", "child_kind").map_err(corrupt)?,
            ),
            name: row.try_get("", "child_name").map_err(corrupt)?,
            version: number("child_version")?,
        },
        child_result_bytes: number("child_result_bytes")? as usize,
        max_children: number("max_children")?,
        max_bytes: wide("max_bytes")?,
        max_in_flight: number("max_in_flight")?,
        reorder_window: number("reorder_window")?,
        cancelled_child_result: row
            .try_get::<Vec<u8>>("", "cancelled_child_result")
            .map_err(corrupt)?
            .into(),
    };
    definition
        .validate()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    let phase = match number("phase")? {
        0 => GraphPhase::Mapping,
        1 => GraphPhase::Waiting,
        2 if mode == TaskMode::MapReduce => GraphPhase::Reducing,
        _ => return Err(TaskStoreError::CorruptRecord),
    };
    let sealed = match number("sealed")? {
        0 => false,
        1 => true,
        _ => return Err(TaskStoreError::CorruptRecord),
    };
    let emitted = number("emitted")?;
    let reserved_bytes = wide("reserved_bytes")?;
    let mapper_state = row
        .try_get::<Option<Vec<u8>>>("", "mapper_state")
        .map_err(corrupt)?
        .map(Into::into);
    let graph = StoredGraph {
        definition,
        phase,
        sealed,
        emitted,
        reserved_bytes,
        mapper_state,
    };
    if graph.emitted > graph.definition.max_children
        || graph.reserved_bytes > graph.definition.max_bytes
        || (graph.phase != GraphPhase::Mapping && !graph.sealed)
        || graph.mapper_state.is_some()
            != (graph.phase != GraphPhase::Mapping && mode == TaskMode::MapReduce)
        || graph
            .mapper_state
            .as_ref()
            .is_some_and(|state| state.len() > crate::task::storage::MAX_STORED_TASK_BYTES)
    {
        return Err(TaskStoreError::CorruptRecord);
    }
    Ok(graph)
}
