use super::HostProcedures;
use crate::livecell::app_ctx::LivecellAppCtx;
use crate::seaorm::audit::history::{AuditLogQuery, AuditLogStore, SqlAuditLogStore};
use crate::seaorm::sea_orm::Database;
use crate::seaorm::sea_orm_migration::SchemaManager;
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_livecell::{DeniedSubmit, ProcedureRunner, Viewer};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn a_denied_submit_is_one_audit_row_and_repeats_in_the_window_merge_into_it() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let manager = SchemaManager::new(&db);
    for migration in crate::seaorm::audit::history_migrations() {
        migration.up(&manager).await.unwrap();
    }
    let store: Arc<dyn AuditLogStore> = Arc::new(SqlAuditLogStore::with_default_tables(db));
    let mut running = PluginHarness::new()
        .state(store.clone())
        .boot()
        .await
        .unwrap();
    let app = LivecellAppCtx::default();
    app.install(AppCtx::new(running.app_state()));
    let runner = HostProcedures::new(app);
    let viewer = Viewer::authenticated("victim")
        .with_guard("user")
        .with_impersonator("operator")
        .with_tenant("acme");
    let submit = || DeniedSubmit::new("Order", "delete", ["7".to_owned(), "8".to_owned()]);

    runner.denied(&viewer, submit()).await;
    runner.denied(&viewer, submit()).await;

    let rows = store
        .query(AuditLogQuery {
            kind: Some("denied".to_owned()),
            ..AuditLogQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(
        rows.len(),
        1,
        "the second denial merges into the open window"
    );
    let row = &rows[0];
    assert_eq!(
        (
            row.subject.as_str(),
            row.subject_id.as_str(),
            row.action.as_str()
        ),
        ("Order", "7", "delete")
    );
    assert_eq!(row.tenant_id.as_deref(), Some("acme"));
    assert_eq!(
        (row.actor_type.as_str(), row.actor_id.as_deref()),
        ("user", Some("operator")),
        "impersonation records the real operator"
    );
    assert_eq!(row.changes["ids"], json!(["7", "8"]));
    assert_eq!(row.changes["suppressed"], json!(0));
    running.shutdown().await.unwrap();
}

#[cfg(feature = "livecell-fly")]
#[tokio::test]
async fn denied_submit_uses_configured_fly_record_audit_actor_type() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let manager = SchemaManager::new(&db);
    for migration in crate::seaorm::audit::history_migrations() {
        migration.up(&manager).await.unwrap();
    }
    let store: Arc<dyn AuditLogStore> = Arc::new(SqlAuditLogStore::with_default_tables(db));
    let audit = crate::livecell::FlyRecordAudit::new(kxed_core::audit::ActorIdKind::BigInt)
        .with_actor_type("employee");
    let mut running = PluginHarness::new()
        .state(store.clone())
        .state(audit)
        .boot()
        .await
        .unwrap();
    let app = LivecellAppCtx::default();
    app.install(AppCtx::new(running.app_state()));
    let runner = HostProcedures::new(app);
    let viewer = Viewer::authenticated("101")
        .with_guard("user")
        .with_tenant("acme");

    runner
        .denied(
            &viewer,
            DeniedSubmit::new("Order", "delete", ["9".to_owned()]),
        )
        .await;

    let rows = store
        .query(AuditLogQuery {
            kind: Some("denied".to_owned()),
            ..AuditLogQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].actor_type.as_str(), rows[0].actor_id.as_deref()),
        ("employee", Some("101"))
    );
    running.shutdown().await.unwrap();
}
