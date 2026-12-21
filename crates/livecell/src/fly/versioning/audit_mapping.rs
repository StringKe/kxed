//! 审计日志载荷到版本摘要/快照字段的映射与脱敏净化，确保 `redacted` 清单中的敏感字段绝不输出明文。

use super::contract::{
    VersionActor, VersionFieldValue, VersionId, VersionSnapshotField, VersionSummary,
};
use crate::fly::ops::AuditLogRecord;
use crate::sdui::versioning::VersionStatus;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn summary_from_record(
    record: &AuditLogRecord,
    version_number: u64,
    is_latest: bool,
) -> VersionSummary {
    let status = if is_latest {
        VersionStatus::Current
    } else {
        status_from_action(&record.action)
    };
    let author = record.actor_id.as_ref().map(|actor_id| {
        let display = if record.actor_type.is_empty() {
            actor_id.clone()
        } else {
            format!("{}:{actor_id}", record.actor_type)
        };
        VersionActor::new(actor_id.clone(), display)
    });
    let summary = record
        .changes
        .get("reason")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| record.action.clone());
    let mut tags = Vec::new();
    if !record.action.is_empty() {
        tags.push(record.action.clone());
    }
    if !record.kind.is_empty() {
        tags.push(record.kind.clone());
    }
    VersionSummary {
        id: VersionId::new(record.id.to_string()),
        version_number,
        version_label: format!("v{version_number}"),
        status,
        summary,
        author,
        created_at: record.created_at.clone(),
        relative_hint: None,
        tags,
    }
}

pub(super) fn extract_snapshot_state(changes: &Value) -> (Map<String, Value>, Vec<String>) {
    let redacted = extract_redacted(changes);
    let map = changes
        .get("after")
        .and_then(Value::as_object)
        .or_else(|| changes.get("before").and_then(Value::as_object))
        .cloned()
        .unwrap_or_default();
    (map, redacted)
}

pub(super) fn extract_before_state(changes: &Value) -> (Map<String, Value>, Vec<String>) {
    let redacted = extract_redacted(changes);
    let map = changes
        .get("before")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    (map, redacted)
}

pub(super) fn snapshot_fields(
    state: &Map<String, Value>,
    redacted: &[String],
    labels: &BTreeMap<String, String>,
) -> Vec<VersionSnapshotField> {
    let redacted_set: BTreeSet<&str> = redacted.iter().map(String::as_str).collect();
    let mut keys: BTreeSet<&str> = state.keys().map(String::as_str).collect();
    keys.extend(redacted_set.iter().copied());
    keys.into_iter()
        .map(|key| {
            let label = labels.get(key).cloned().unwrap_or_else(|| key.to_owned());
            if redacted_set.contains(key) {
                return VersionSnapshotField::redacted(key, label);
            }
            match state.get(key) {
                Some(Value::String(text)) => VersionSnapshotField::text(key, label, text.clone()),
                Some(other) => VersionSnapshotField::json(key, label, other.clone()),
                None => VersionSnapshotField {
                    key: key.to_owned(),
                    label,
                    value: VersionFieldValue::Text(String::new()),
                },
            }
        })
        .collect()
}

pub(super) fn sanitized_pretty_json(state: &Map<String, Value>, redacted: &[String]) -> String {
    let redacted_set: BTreeSet<&str> = redacted.iter().map(String::as_str).collect();
    let mut sanitized = Map::new();
    for (key, value) in state {
        if redacted_set.contains(key.as_str()) {
            sanitized.insert(key.clone(), Value::String("[REDACTED]".to_owned()));
        } else {
            sanitized.insert(key.clone(), value.clone());
        }
    }
    for key in redacted {
        sanitized
            .entry(key.clone())
            .or_insert_with(|| Value::String("[REDACTED]".to_owned()));
    }
    serde_json::to_string_pretty(&Value::Object(sanitized)).unwrap_or_else(|_| "{}".to_owned())
}

fn status_from_action(action: &str) -> VersionStatus {
    match action.to_ascii_lowercase().as_str() {
        "rollback" | "rolled_back" | "revert" => VersionStatus::RolledBack,
        "draft" => VersionStatus::Draft,
        "schedule" | "scheduled" => VersionStatus::Scheduled,
        "delete" | "archive" | "archived" => VersionStatus::Archived,
        _ => VersionStatus::Published,
    }
}

fn extract_redacted(changes: &Value) -> Vec<String> {
    changes
        .get("redacted")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}
