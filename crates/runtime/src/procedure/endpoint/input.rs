use crate::procedure::{description, schema, ProcedureDescriptor};
use serde_json::Value;

pub(super) fn expects_object(descriptor: &ProcedureDescriptor) -> bool {
    let Ok(set) = schema::normalize(&(descriptor.input)()) else {
        return false;
    };
    if let Some(merged) = description::merge_all_of(&set.root, &set.types) {
        return merged.get("type").and_then(Value::as_str) == Some("object")
            || merged.get("properties").is_some();
    }
    let (stripped, nullable) = description::split_nullable(&set.root);
    if nullable {
        return false;
    }
    let target = match description::ref_name(&stripped) {
        Some(name) => set.types.get(name),
        None => Some(&stripped),
    };
    target.is_some_and(|object| {
        object.get("type").and_then(Value::as_str) == Some("object")
            || object.get("properties").is_some()
    })
}
