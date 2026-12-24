//! Fly Resource 写操作自动审计的宿主落库：复用 `denied::actor_of` 与 `AuditLogStore`，以 `kind = record` 写入；写失败仅记 warn 不影响已成功业务。

use super::denied::{actor_of, clip, MAX_ACTION_BYTES, MAX_SUBJECT_BYTES};
use kxed_core::audit::Actor;
use kxed_core::AppCtx;
use kxed_livecell::{ResourceMutation, Viewer};

pub(super) async fn record(app: &AppCtx, viewer: &Viewer, mutation: ResourceMutation) {
    let actor = match actor_of(app, viewer) {
        Ok(actor) => actor,
        Err(reason) => {
            tracing::warn!(target: "kxed::livecell", %reason, "resource mutation has no recordable actor");
            return;
        }
    };
    let subject = clip(&mutation.entity, MAX_SUBJECT_BYTES);
    let action = clip(&mutation.operation, MAX_ACTION_BYTES);
    write(app, &actor, viewer, subject, action, &mutation).await;
}

#[cfg(feature = "livecell-fly-seaorm")]
async fn write(
    app: &AppCtx,
    actor: &Actor,
    viewer: &Viewer,
    subject: &str,
    action: &str,
    mutation: &ResourceMutation,
) {
    use crate::seaorm::audit::history::{AuditLogStore, LogLine, KIND_RECORD};
    use kxed_core::audit::current_request_id;

    let Some(store) = app.state::<std::sync::Arc<dyn AuditLogStore>>() else {
        return;
    };
    let changes = build_changes(mutation, current_request_id());
    let line = LogLine {
        kind: KIND_RECORD,
        subject,
        subject_id: mutation.subject_ids.first().map_or("", String::as_str),
        tenant_id: viewer.tenant().unwrap_or(""),
        action,
        changes,
        actor,
    };
    if let Err(error) = store.write(line).await {
        tracing::warn!(
            target: "kxed::livecell",
            %error,
            subject,
            action,
            "could not write the resource mutation to the audit log"
        );
    }
}

#[cfg(not(feature = "livecell-fly-seaorm"))]
async fn write(
    _app: &AppCtx,
    _actor: &Actor,
    _viewer: &Viewer,
    _subject: &str,
    _action: &str,
    _mutation: &ResourceMutation,
) {
}

#[cfg(feature = "livecell-fly-seaorm")]
fn build_changes(mutation: &ResourceMutation, request_id: Option<String>) -> serde_json::Value {
    use serde_json::{Map, Value};

    let mut map = match &mutation.payload {
        Value::Object(obj) => obj.clone(),
        Value::Null => Map::new(),
        other => {
            let mut m = Map::new();
            m.insert("payload".to_owned(), other.clone());
            m
        }
    };
    if mutation.subject_ids.len() > 1 && !map.contains_key("subject_ids") {
        map.insert(
            "subject_ids".to_owned(),
            Value::Array(
                mutation
                    .subject_ids
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
    }
    if let Some(req_id) = request_id {
        map.entry("request_id".to_owned())
            .or_insert_with(|| Value::String(req_id));
    }
    Value::Object(map)
}

#[cfg(all(test, feature = "livecell-fly-seaorm"))]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn build_changes_preserves_object_fields_and_attaches_request_id_and_bulk_ids() {
        let single = ResourceMutation::new(
            "sites",
            "update",
            ["10".to_owned()],
            json!({ "name": "demo", "secret": "[REDACTED]" }),
        );
        let changes = build_changes(&single, Some("req-1".to_owned()));
        assert_eq!(changes["name"], json!("demo"));
        assert_eq!(changes["secret"], json!("[REDACTED]"));
        assert_eq!(changes["request_id"], json!("req-1"));
        assert!(changes.get("subject_ids").is_none());

        let bulk = ResourceMutation::new(
            "sites",
            "reorder",
            ["1".to_owned(), "2".to_owned()],
            Value::Null,
        );
        let changes = build_changes(&bulk, None);
        assert_eq!(changes["subject_ids"], json!(["1", "2"]));
    }
}
