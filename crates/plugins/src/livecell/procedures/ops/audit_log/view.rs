use kxed_livecell::fly::ops::{AuditLogPresenter, AuditLogRecord, audit_change_view};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// 合并两路操作者展示名解析结果：自定义 `(actor_type, actor_id)` 解析器优先，本地账户 ID 回退。
#[derive(Default)]
pub(crate) struct ResolvedActors {
    pub(crate) by_pair: HashMap<(String, String), String>,
    pub(crate) by_id: HashMap<i64, String>,
}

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
    pub(super) request_id: Option<String>,
    pub(super) extras: BTreeMap<String, String>,
    pub(super) changes: Value,
    pub(super) changes_pretty: String,
    pub(super) change_rows: Value,
    pub(super) change_compared: bool,
    pub(super) redacted_fields: Vec<String>,
    pub(super) redacted_summary: Option<String>,
}

#[cfg(all(test, feature = "livecell-fly-seaorm"))]
pub(crate) fn view(record: &AuditLogRecord) -> AuditLogView {
    view_with_names(record, &ResolvedActors::default(), None, &HashMap::new())
}

pub(crate) fn view_with_names(
    record: &AuditLogRecord,
    actor_names: &ResolvedActors,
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
        .and_then(|id| {
            actor_names
                .by_pair
                .get(&(record.actor_type.clone(), id.to_owned()))
        })
        .filter(|name| !name.trim().is_empty())
    {
        resolved.clone()
    } else if let Some(resolved) = record
        .actor_id
        .as_deref()
        .and_then(|raw| raw.parse::<i64>().ok())
        .and_then(|id| actor_names.by_id.get(&id))
    {
        resolved.clone()
    } else {
        actor.clone()
    };
    let entity_label = presenter
        .and_then(|p| p.entity_display(&record.entity))
        .map(str::to_owned);
    let action_label = presenter.and_then(|p| p.action_display_for(&record.entity, &record.action));
    let subject_label = subject_names
        .get(&(record.entity.clone(), record.subject_id.clone()))
        .filter(|name| !name.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| record.subject_id.clone());
    let request_id = extract_request_id(&record.changes);
    let extras = extract_extras(presenter, record);
    let redacted_fields = redacted_fields(&record.changes);
    let redacted_summary = (!redacted_fields.is_empty()).then(|| redacted_fields.join(", "));
    let change = audit_change_view(presenter, &record.entity, &record.changes, subject_names);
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
        request_id,
        extras,
        changes: record.changes.clone(),
        changes_pretty: change.changes_pretty,
        change_rows: change.rows,
        change_compared: change.compared,
        redacted_fields,
        redacted_summary,
    }
}

fn extract_request_id(changes: &Value) -> Option<String> {
    match changes.get("request_id")? {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Number(num) => Some(num.to_string()),
        _ => None,
    }
}

fn extract_extras(
    presenter: Option<&AuditLogPresenter>,
    record: &AuditLogRecord,
) -> BTreeMap<String, String> {
    let mut extras = BTreeMap::new();
    let Some(presenter) = presenter else {
        return extras;
    };
    for col in presenter.extra_columns() {
        if let Some(value) = col.extract_value(record) {
            extras.insert(col.key().to_owned(), value);
        }
    }
    extras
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
