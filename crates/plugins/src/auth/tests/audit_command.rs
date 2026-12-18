use super::stateful::{accepting, harness};
use crate::auth::{
    AuthEvent, AuthObserver, AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions,
    MemoryAuthStore, SqlAuthzAuditSink,
};
use crate::proptest_support::Rng;
use crate::seaorm::SeaOrmPlugin;
use kxed_core::command::CommandProcess;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::AppErr;
use sea_orm::{ConnectionTrait, Database, DbBackend, Statement};
use tokio::sync::Notify;

struct Barrier(std::sync::Arc<Notify>);

impl AuthObserver for Barrier {
    async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr> {
        if event.subject() == Some("99999") {
            self.0.notify_one();
        }
        Ok(())
    }
}

#[tokio::test]
async fn command_process_skips_only_the_builtin_audit_probe_and_writes() {
    let mut rng = Rng::new(0x9224_734c);
    for (command, migrated) in [(true, false), (false, false), (true, true), (false, true)] {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        if migrated {
            SqlAuthzAuditSink::new(db.clone())
                .ensure_schema()
                .await
                .unwrap();
        }
        let marker = std::sync::Arc::new(Notify::new());
        let app = harness()
            .config_override("audit.actor_id_type", "bigint")
            .config_override("database.url", "sqlite::memory:")
            .plugin(SeaOrmPlugin::from_connection(db.clone()))
            .plugin(
                AuthPlugin::new()
                    .with_store(MemoryAuthStore::new(64).unwrap(), accepting())
                    .with_observer(Barrier(marker.clone()))
                    .with_audit_log(),
            );
        let boot = if command {
            app.state(CommandProcess)
        } else {
            app
        }
        .boot()
        .await;
        if !command && !migrated {
            let error = boot.err().expect("server needs the audit table");
            assert!(error.to_string().contains("kxed_audit_log"), "{error}");
            continue;
        }
        let mut running = boot.unwrap();
        let auth = running.state::<AuthSessions>().unwrap();
        let count = rng.range(2, 12);
        for i in 0..count {
            let user = (i + 1).to_string();
            auth.issue_token(AuthPrincipal::new(user), LoginOptions::default())
                .await
                .unwrap();
        }
        auth.issue_token(AuthPrincipal::new("99999"), LoginOptions::default())
            .await
            .unwrap();
        tokio::time::timeout(EVENT_LIMIT, marker.notified())
            .await
            .unwrap();
        if migrated {
            let rows = db.query_all_raw(Statement::from_string(DbBackend::Sqlite,
                "SELECT subject_id FROM kxed_audit_log WHERE kind = 'auth' AND subject_id <> '99999'")).await.unwrap();
            assert_eq!(rows.len(), if command { 0 } else { count });
        }
        running.shutdown().await.unwrap();
    }
}
