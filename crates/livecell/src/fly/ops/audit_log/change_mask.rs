//! 按 `changes.redacted` 把审计载荷里的敏感字段换成占位文本。

use crate::fly::REDACTED_PLACEHOLDER;
use serde_json::Value;

pub(super) fn mask(changes: &Value) -> Value {
    let redacted: Vec<&str> = changes
        .get("redacted")
        .and_then(Value::as_array)
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    mask_at(changes, &redacted, &mut Vec::new(), true)
}

fn mask_at<'a>(value: &'a Value, redacted: &[&str], path: &mut Vec<&'a str>, root: bool) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let wrapper =
                        root && matches!(key.as_str(), "before" | "after") && value.is_object();
                    if wrapper {
                        return (key.clone(), mask_at(value, redacted, path, false));
                    }
                    if root && key == "redacted" {
                        return (key.clone(), value.clone());
                    }
                    path.push(key);
                    let hit = !value.is_null()
                        && (0..path.len())
                            .any(|start| redacted.contains(&path[start..].join(".").as_str()));
                    let shown = if hit {
                        Value::String(REDACTED_PLACEHOLDER.to_owned())
                    } else {
                        mask_at(value, redacted, path, false)
                    };
                    path.pop();
                    (key.clone(), shown)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| mask_at(item, redacted, path, false))
                .collect(),
        ),
        other => other.clone(),
    }
}
