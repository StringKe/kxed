//! JSON 深度合并助手。

use serde_json::Value;

/// 递归深度合并 JSON 对象：双侧均为对象时逐键递归合并，其余情况直接以 `patch` 覆盖 `target`。
pub fn json_deep_merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target_map), Value::Object(patch_map)) => {
            for (key, value) in patch_map {
                match target_map.get_mut(key) {
                    Some(existing) => json_deep_merge(existing, value),
                    None => {
                        target_map.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (target, patch) => *target = patch.clone(),
    }
}
