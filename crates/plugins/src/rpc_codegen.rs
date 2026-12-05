//! RPC 客户端代码生成器（TS / Java / PHP）共享的 procedure 元数据解析辅助。

use serde_json::Value;
use std::collections::BTreeMap;

/// 从一份或多份 `./app rpc describe` 文档提取各 procedure 的幂等标记。
/// 多份文档对同一 procedure 给出冲突值时返回错误。
pub(crate) fn idempotent_by_name(documents: &[&Value]) -> Result<BTreeMap<String, bool>, String> {
    let mut map = BTreeMap::new();
    for document in documents {
        let Some(listed) = document.get("procedures").and_then(Value::as_array) else {
            continue;
        };
        for entry in listed {
            let Some(name) = entry.get("name").and_then(Value::as_str) else {
                continue;
            };
            let default_idempotent = entry.get("kind").and_then(Value::as_str) != Some("mutation");
            let idempotent = entry
                .get("idempotent")
                .and_then(Value::as_bool)
                .unwrap_or(default_idempotent);
            if let Some(&existing) = map.get(name) {
                if existing != idempotent {
                    return Err(format!(
                        "procedure `{name}` is described differently in the two files"
                    ));
                }
            } else {
                map.insert(name.to_owned(), idempotent);
            }
        }
    }
    Ok(map)
}
