use kxed_livecell::fly::ops::{AuditLogPresenter, AuditLogRecord};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Serialize, Deserialize, kxed_core::utoipa::ToSchema)]
pub(crate) struct AuditLogView {
    pub(super) id: String,
    pub(super) created_at: String,
    pub(super) kind: String,
    pub(super) entity: String,
    pub(super) entity_label: Option<String>,
    pub(super) subject_id: String,
    pub(super) subject_label: String,
    pub(super) tenant_id: Option<String>,
    pub(super) action: String,
    pub(super) action_label: Option<String>,
    pub(super) actor_type: String,
    pub(super) actor_id: Option<String>,
    pub(super) actor: String,
    pub(super) actor_label: String,
    pub(super) changes: Value,
    pub(super) changes_pretty: String,
    pub(super) redacted_fields: Vec<String>,
    pub(super) redacted_summary: Option<String>,
}

#[cfg(all(test, feature = "livecell-fly-seaorm"))]
pub(crate) fn view(record: &AuditLogRecord) -> AuditLogView {
    view_with_names(record, &HashMap::new(), None, &HashMap::new())
}

pub(crate) fn view_with_names(
    record: &AuditLogRecord,
    actor_names: &HashMap<i64, String>,
    presenter: Option<&AuditLogPresenter>,
    subject_names: &HashMap<(String, String), String>,
) -> AuditLogView {
    let actor = match record.actor_id.as_deref() {
        Some(id) if !id.is_empty() => format!("{}:{id}", record.actor_type),
        _ => record.actor_type.clone(),
    };
    let actor_label = if record.actor_type == "system" {
        "system".to_owned()
    } else if let Some(resolved) = record
        .actor_id
        .as_deref()
        .and_then(|raw| raw.parse::<i64>().ok())
        .and_then(|id| actor_names.get(&id))
    {
        resolved.clone()
    } else {
        actor.clone()
    };
    let entity_label = presenter
        .and_then(|p| p.entity_display(&record.entity))
        .map(str::to_owned);
    let action_label = presenter
        .and_then(|p| p.action_display(&record.action))
        .map(str::to_owned);
    let subject_label = subject_names
        .get(&(record.entity.clone(), record.subject_id.clone()))
        .filter(|name| !name.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| record.subject_id.clone());
    let redacted_fields = redacted_fields(&record.changes);
    let redacted_summary = (!redacted_fields.is_empty()).then(|| redacted_fields.join(", "));
    let changes_pretty = serde_json::to_string_pretty(&record.changes)
        .unwrap_or_else(|_| record.changes.to_string());
    AuditLogView {
        id: record.id.to_string(),
        created_at: record.created_at.clone(),
        kind: record.kind.clone(),
        entity: record.entity.clone(),
        entity_label,
        subject_id: record.subject_id.clone(),
        subject_label,
        tenant_id: record.tenant_id.clone(),
        action: record.action.clone(),
        action_label,
        actor_type: record.actor_type.clone(),
        actor_id: record.actor_id.clone(),
        actor,
        actor_label,
        changes: record.changes.clone(),
        changes_pretty,
        redacted_fields,
        redacted_summary,
    }
}

fn redacted_fields(changes: &Value) -> Vec<String> {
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
