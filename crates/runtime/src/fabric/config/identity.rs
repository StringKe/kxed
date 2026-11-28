use super::FabricConfigError;
use crate::fabric::types::NodeId;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn identity(
    node_id: Option<&str>,
    generation: Option<&str>,
) -> Result<(NodeId, u64), FabricConfigError> {
    match (node_id, generation) {
        (None, None) => Ok((NodeId(fresh_id()), current_generation())),
        (Some(node_id), Some(generation)) => {
            let node_id = NodeId::from_hex(node_id)
                .or_else(|| node_id.parse::<u128>().ok().map(NodeId))
                .ok_or_else(|| {
                    FabricConfigError::Invalid(
                        "fabric.node_id must be 32 hexadecimal digits or a decimal u128".into(),
                    )
                })?;
            let generation = generation
                .parse::<u64>()
                .ok()
                .filter(|value| *value != 0)
                .ok_or_else(|| {
                    FabricConfigError::Invalid("fabric.generation must be an integer >= 1".into())
                })?;
            Ok((node_id, generation))
        }
        _ => Err(FabricConfigError::Invalid(
            "fabric.node_id and fabric.generation must be configured together".into(),
        )),
    }
}

fn fresh_id() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    nanos
        ^ ((std::process::id() as u128) << 96)
        ^ ((SEQ.fetch_add(1, Ordering::Relaxed) as u128) << 64)
}

fn current_generation() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
