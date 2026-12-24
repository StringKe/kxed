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
    use crate::seaorm::audit::history::AuditLogStore;
    use kxed_core::audit::current_request_id;

    let Some(store) = app.state::<std::sync::Arc<dyn AuditLogStore>>() else {
        return;
    };
    write_to_store(
        &**store,
        actor,
        viewer.tenant().unwrap_or(""),
        subject,
        action,
        mutation,
        current_request_id(),
    )
    .await;
}

#[cfg(feature = "livecell-fly-seaorm")]
async fn write_to_store(
    store: &dyn crate::seaorm::audit::history::AuditLogStore,
    actor: &Actor,
    tenant_id: &str,
    subject: &str,
    action: &str,
    mutation: &ResourceMutation,
    request_id: Option<String>,
) {
    use crate::seaorm::audit::history::{LogLine, KIND_RECORD};

    let changes = build_changes(mutation, request_id);
    let outcome = if mutation.subject_ids.len() > 1 {
        let lines: Vec<LogLine<'_>> = mutation
            .subject_ids
            .iter()
            .map(|subject_id| LogLine {
                kind: KIND_RECORD,
                subject,
                subject_id: subject_id.as_str(),
                tenant_id,
                action,
                changes: changes.clone(),
                actor,
            })
            .collect();
        store.write_batch(&lines).await
    } else {
        let line = LogLine {
            kind: KIND_RECORD,
            subject,
            subject_id: mutation.subject_ids.first().map_or("", String::as_str),
            tenant_id,
            action,
            changes,
            actor,
        };
        store.write(line).await
    };
    if let Err(error) = outcome {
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

    #[derive(Default)]
    struct RecordingStore {
        write_calls: std::sync::Mutex<usize>,
        batch_calls: std::sync::Mutex<usize>,
        rows: std::sync::Mutex<Vec<(String, String, String, Value)>>,
    }

    impl crate::seaorm::audit::history::AuditLogStore for RecordingStore {
        fn write(
            &self,
            line: crate::seaorm::audit::history::LogLine<'_>,
        ) -> crate::seaorm::audit::history::AuditStoreFuture<'_, Result<(), sea_orm::DbErr>>
        {
            *self.write_calls.lock().unwrap() += 1;
            self.rows.lock().unwrap().push((
                line.subject.to_owned(),
                line.subject_id.to_owned(),
                line.action.to_owned(),
                line.changes,
            ));
            Box::pin(async { Ok(()) })
        }

        fn write_batch<'a>(
            &'a self,
            lines: &'a [crate::seaorm::audit::history::LogLine<'a>],
        ) -> crate::seaorm::audit::history::AuditStoreFuture<'a, Result<(), sea_orm::DbErr>>
        {
            *self.batch_calls.lock().unwrap() += 1;
            let mut rows = self.rows.lock().unwrap();
            for line in lines {
                rows.push((
                    line.subject.to_owned(),
                    line.subject_id.to_owned(),
                    line.action.to_owned(),
                    line.changes.clone(),
                ));
            }
            Box::pin(async { Ok(()) })
        }

        fn query(
            &self,
            _query: crate::seaorm::audit::history::AuditLogQuery,
        ) -> crate::seaorm::audit::history::AuditStoreFuture<
            '_,
            Result<Vec<crate::seaorm::audit::history::AuditLogEntry>, sea_orm::DbErr>,
        > {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn find_by_id(
            &self,
            _id: i64,
        ) -> crate::seaorm::audit::history::AuditStoreFuture<
            '_,
            Result<Option<crate::seaorm::audit::history::AuditLogEntry>, sea_orm::DbErr>,
        > {
            Box::pin(async { Ok(None) })
        }
    }

    #[tokio::test]
    async fn bulk_mutation_writes_one_batch_covering_every_subject_id() {
        let store = RecordingStore::default();
        let actor = Actor::new("admin", "u1").unwrap();
        let bulk = ResourceMutation::new(
            "sites",
            "publish",
            ["10".to_owned(), "20".to_owned(), "30".to_owned()],
            json!({ "env": "prod" }),
        );
        write_to_store(
            &store,
            &actor,
            "t1",
            "sites",
            "publish",
            &bulk,
            Some("req-bulk".to_owned()),
        )
        .await;

        assert_eq!(*store.write_calls.lock().unwrap(), 0);
        assert_eq!(*store.batch_calls.lock().unwrap(), 1);
        let rows = store.rows.lock().unwrap();
        let ids: Vec<&str> = rows.iter().map(|(_, id, _, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["10", "20", "30"]);
        for (subject, _, action, changes) in rows.iter() {
            assert_eq!(subject, "sites");
            assert_eq!(action, "publish");
            assert_eq!(changes["env"], json!("prod"));
            assert_eq!(changes["request_id"], json!("req-bulk"));
            assert_eq!(changes["subject_ids"], json!(["10", "20", "30"]));
        }
    }

    #[tokio::test]
    async fn single_mutation_uses_single_write() {
        let store = RecordingStore::default();
        let actor = Actor::new("admin", "u1").unwrap();
        let single = ResourceMutation::new("sites", "update", ["10".to_owned()], json!({}));
        write_to_store(&store, &actor, "", "sites", "update", &single, None).await;

        assert_eq!(*store.write_calls.lock().unwrap(), 1);
        assert_eq!(*store.batch_calls.lock().unwrap(), 0);
        let rows = store.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "10");
    }
}
