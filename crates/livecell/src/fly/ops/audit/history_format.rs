//! 单条记录「修改记录」子表的条目格式化与变更摘要：复用 `AuditLogPresenter` 解析操作者、动作文案与字段变更。

use crate::fly::ops::{AuditLogPresenter, AuditLogRecord, audit_change_view};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) async fn resolve_actor_names(
    presenter: Option<&AuditLogPresenter>,
    entries: &[AuditLogRecord],
) -> HashMap<(String, String), String> {
    let Some(presenter) = presenter else {
        return HashMap::new();
    };
    let mut seen = HashSet::new();
    let mut pairs = Vec::new();
    for entry in entries {
        if let Some(actor_id) = entry.actor_id.as_deref().filter(|id| !id.is_empty()) {
            let pair = (entry.actor_type.clone(), actor_id.to_owned());
            if seen.insert(pair.clone()) {
                pairs.push(pair);
            }
        }
    }
    presenter.resolve_actors(pairs).await
}

pub(super) fn format_record(
    entry: &AuditLogRecord,
    presenter: Option<&AuditLogPresenter>,
    actor_names: &HashMap<(String, String), String>,
) -> Value {
    let actor = match entry.actor_id.as_deref() {
        Some(id) if !id.is_empty() => format!("{}:{id}", entry.actor_type),
        _ => entry.actor_type.clone(),
    };
    let actor_label = if entry.actor_type == "system" {
        "system".to_owned()
    } else if let Some(resolved) = entry
        .actor_id
        .as_deref()
        .and_then(|id| actor_names.get(&(entry.actor_type.clone(), id.to_owned())))
        .filter(|name| !name.trim().is_empty())
    {
        resolved.clone()
    } else {
        actor.clone()
    };
    let entity_label = presenter
        .and_then(|p| p.entity_display(&entry.entity))
        .map(str::to_owned);
    let action_label = presenter.and_then(|p| p.action_display_for(&entry.entity, &entry.action));
    let mut extras = BTreeMap::new();
    if let Some(presenter) = presenter {
        for col in presenter.extra_columns() {
            if let Some(val) = col.extract_value(entry) {
                extras.insert(col.key().to_owned(), val);
            }
        }
    }
    let change = audit_change_view(presenter, &entry.entity, &entry.changes, &HashMap::new());
    let changes_summary = summarize_changes(&change.labelled);
    let redacted_summary = entry
        .changes
        .get("redacted")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        });
    json!({
        "id": entry.id.to_string(),
        "created_at": entry.created_at,
        "kind": entry.kind,
        "entity": entry.entity,
        "entity_label": entity_label,
        "subject_id": entry.subject_id,
        "subject_label": entry.subject_id,
        "tenant_id": entry.tenant_id,
        "action": entry.action,
        "action_label": action_label,
        "actor": actor,
        "actor_label": actor_label,
        "extras": extras,
        "changes": entry.changes,
        "changes_pretty": change.changes_pretty,
        "change_rows": change.rows,
        "change_compared": change.compared,
        "redacted_summary": redacted_summary,
        "changes_summary": changes_summary,
    })
}

fn summarize_changes(relabeled: &Value) -> String {
    if let (Some(before), Some(after)) = (
        relabeled.get("before").and_then(Value::as_object),
        relabeled.get("after").and_then(Value::as_object),
    ) {
        let pairs = diff_pairs(before, after);
        if !pairs.is_empty() {
            return pairs.join(" · ");
        }
    }
    let Some(map) = relabeled.as_object() else {
        return scalar_brief(relabeled);
    };
    let items: Vec<String> = map
        .iter()
        .filter(|(key, _)| key.as_str() != "request_id" && key.as_str() != "redacted")
        .map(|(key, value)| format!("{key}: {}", scalar_brief(value)))
        .collect();
    if items.is_empty() {
        "—".to_owned()
    } else {
        items.join(" · ")
    }
}

fn diff_pairs(before: &Map<String, Value>, after: &Map<String, Value>) -> Vec<String> {
    let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter_map(|key| {
            let (old, new) = (before.get(key), after.get(key));
            if old == new {
                return None;
            }
            let shown_old = old.map(scalar_brief).unwrap_or_else(|| "—".to_owned());
            let shown_new = new.map(scalar_brief).unwrap_or_else(|| "—".to_owned());
            Some(format!("{key}: {shown_old} -> {shown_new}"))
        })
        .collect()
}

fn scalar_brief(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(num) => num.to_string(),
        other => other.to_string(),
    }
}
