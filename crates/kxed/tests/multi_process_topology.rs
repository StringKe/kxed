//! 覆盖非 Fabric 多进程（`server.multi_process = true`）与拆分角色（`server.role = web/worker`）的拓扑锁存与防呆拦截。

use kxed::App;
use kxed::config::ConfigLoader;
use kxed::plugin::{Plugin, PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::sync::{Arc, Mutex};

struct SurfaceProbePlugin {
    surface: Option<ProcessLocalSurface>,
    reason: &'static str,
    observed: Arc<Mutex<Option<(bool, bool)>>>,
}

impl SurfaceProbePlugin {
    fn new(
        surface: Option<ProcessLocalSurface>,
        reason: &'static str,
        observed: Arc<Mutex<Option<(bool, bool)>>>,
    ) -> Self {
        Self {
            surface,
            reason,
            observed,
        }
    }
}

impl Plugin for SurfaceProbePlugin {
    fn process_local_surfaces(
        &self,
        _probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        Ok(self
            .surface
            .map(|surface| vec![ProcessLocalUse::new(surface, self.reason)])
            .unwrap_or_default())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let topology = ctx.require_state::<ProcessTopology>()?;
        *self.observed.lock().unwrap() =
            Some((topology.is_clustered(), topology.is_multi_process()));
        Ok(())
    }
}

fn shared_sqlite_url(dir: &tempfile::TempDir) -> String {
    format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("tasks.db").display()
    )
}

fn base_loader(dir: &tempfile::TempDir) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("tasks.storage.url", shared_sqlite_url(dir))
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
}

#[tokio::test]
async fn single_process_default_allows_process_local_surfaces() {
    let observed = Arc::new(Mutex::new(None));
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap();

    let report = App::new()
        .config(loader.clone())
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .check_config();
    assert!(report.is_ok(), "{report}");

    let running = App::new()
        .without_logging()
        .config(loader)
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .start()
        .await
        .expect("single-process start should succeed");
    assert_eq!(*observed.lock().unwrap(), Some((false, false)));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn server_multi_process_fails_closed_until_acknowledged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let observed = Arc::new(Mutex::new(None));
    let blocked_loader = ConfigLoader::testing()
        .with_override("server.multi_process", true)
        .unwrap()
        .with_override(
            "tasks.storage.url",
            "sqlite://relative-tasks.sqlite?mode=rwc",
        )
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap();

    let report = App::new()
        .config(blocked_loader.clone())
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .check_config();
    assert!(!report.is_ok(), "config check must fail closed");
    let joined = report.errors.join("\n");
    assert!(
        joined.contains("task_storage: this process runs in multi-process or split-role mode"),
        "{joined}"
    );
    assert!(
        joined.contains("domain_events: this process runs in multi-process or split-role mode")
            && joined.contains("fabric.allow_process_local = [\"domain_events\"]"),
        "{joined}"
    );
    assert!(
        !joined.contains("this process starts as part of a cluster"),
        "{joined}"
    );

    let start_err = App::new()
        .without_logging()
        .config(blocked_loader.clone())
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .start()
        .await
        .err()
        .expect("start must fail closed in multi_process mode")
        .to_string();
    assert!(
        start_err.contains("this process runs in multi-process or split-role mode")
            && start_err.contains("fabric.allow_process_local"),
        "{start_err}"
    );

    let ack_both_report = App::new()
        .config(
            blocked_loader
                .with_override(
                    "fabric.allow_process_local",
                    ["task_storage", "domain_events"],
                )
                .unwrap(),
        )
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .check_config();
    assert!(ack_both_report.is_ok(), "{ack_both_report}");

    let allowed_loader = base_loader(&dir)
        .with_override("server.multi_process", true)
        .unwrap()
        .with_override("fabric.allow_process_local", ["domain_events"])
        .unwrap();
    let running = App::new()
        .without_logging()
        .config(allowed_loader)
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .start()
        .await
        .expect("acknowledged multi_process start should succeed");
    assert_eq!(*observed.lock().unwrap(), Some((false, true)));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn env_kxed_server_multi_process_activates_guard() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sqlite_url = shared_sqlite_url(&dir);
    std::fs::write(
        dir.path().join(".env"),
        format!(
            "KXED__SERVER__MULTI_PROCESS=true\n\
             KXED__SERVER__HTTP__BIND=127.0.0.1:0\n\
             KXED__FABRIC__CLUSTER__BIND=127.0.0.1:0\n\
             KXED__FABRIC__GOSSIP__BIND=127.0.0.1:0\n\
             KXED__TASKS__STORAGE__URL={sqlite_url}\n"
        ),
    )
    .unwrap();

    let observed = Arc::new(Mutex::new(None));
    let loader = ConfigLoader::new().root(dir.path());
    let report = App::new()
        .config(loader.clone())
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .check_config();
    assert!(
        !report.is_ok(),
        "KXED__SERVER__MULTI_PROCESS=true must fail closed"
    );
    assert!(
        report.errors.iter().any(|err| err
            .contains("domain_events: this process runs in multi-process or split-role mode")),
        "{report}"
    );

    let allowed = loader
        .with_override("fabric.allow_process_local", "domain_events")
        .unwrap();
    assert!(
        App::new()
            .config(allowed.clone())
            .plugin(SurfaceProbePlugin::new(
                Some(ProcessLocalSurface::DomainEvents),
                "outbox stays in memory",
                Arc::clone(&observed),
            ))
            .check_config()
            .is_ok()
    );
    let running = App::new()
        .without_logging()
        .config(allowed)
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .start()
        .await
        .expect("start after acknowledging domain_events");
    assert_eq!(*observed.lock().unwrap(), Some((false, true)));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn split_web_and_worker_roles_enable_multi_process_consistently() {
    for role in ["web", "worker"] {
        let dir = tempfile::tempdir().expect("tempdir");
        let observed = Arc::new(Mutex::new(None));
        let loader = base_loader(&dir)
            .with_override("server.role", role)
            .unwrap();

        let report = App::new()
            .config(loader.clone())
            .plugin(SurfaceProbePlugin::new(
                Some(ProcessLocalSurface::Cache),
                "cache is per process",
                Arc::clone(&observed),
            ))
            .check_config();
        assert!(
            !report.is_ok(),
            "role={role} must fail closed in config check"
        );
        assert!(
            report.errors.iter().any(|err| {
                err.contains("cache: this process runs in multi-process or split-role mode")
                    && err.contains("fabric.allow_process_local = [\"cache\"]")
            }),
            "role={role}: {report}"
        );

        let start_err = App::new()
            .without_logging()
            .config(loader.clone())
            .plugin(SurfaceProbePlugin::new(
                Some(ProcessLocalSurface::Cache),
                "cache is per process",
                Arc::clone(&observed),
            ))
            .start()
            .await
            .err()
            .expect("split role must fail closed on start")
            .to_string();
        assert!(
            start_err.contains("cache: this process runs in multi-process or split-role mode"),
            "role={role}: {start_err}"
        );

        let allowed = loader
            .with_override("fabric.allow_process_local", ["cache"])
            .unwrap();
        let ok_report = App::new()
            .config(allowed.clone())
            .plugin(SurfaceProbePlugin::new(
                Some(ProcessLocalSurface::Cache),
                "cache is per process",
                Arc::clone(&observed),
            ))
            .check_config();
        assert!(ok_report.is_ok(), "role={role}: {ok_report}");

        let running = App::new()
            .without_logging()
            .config(allowed)
            .plugin(SurfaceProbePlugin::new(
                Some(ProcessLocalSurface::Cache),
                "cache is per process",
                Arc::clone(&observed),
            ))
            .start()
            .await
            .expect("split role with acknowledged surface must start");
        assert_eq!(
            *observed.lock().unwrap(),
            Some((false, true)),
            "role={role} must set multi_process without clustered"
        );
        running.shutdown().await.expect("shutdown");
    }
}

#[tokio::test]
async fn clustered_mode_uses_cluster_message_and_keeps_distinct_from_multi_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let observed = Arc::new(Mutex::new(None));
    let loader = base_loader(&dir)
        .with_override("fabric.seeds", ["127.0.0.1:9"])
        .unwrap()
        .with_override("fabric.placement.expected_nodes", 2)
        .unwrap();

    let report = App::new()
        .config(loader.clone())
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .check_config();
    assert!(!report.is_ok());
    assert!(
        report
            .errors
            .iter()
            .any(|err| err.contains("domain_events: this process starts as part of a cluster")),
        "{report}"
    );

    let allowed = loader
        .with_override("fabric.allow_process_local", ["domain_events"])
        .unwrap();
    let ok_report = App::new()
        .config(allowed)
        .plugin(SurfaceProbePlugin::new(
            Some(ProcessLocalSurface::DomainEvents),
            "outbox stays in memory",
            Arc::clone(&observed),
        ))
        .check_config();
    assert!(ok_report.is_ok(), "{ok_report}");
}

#[cfg(feature = "auth")]
struct AcceptingValidator;

#[cfg(feature = "auth")]
impl kxed::plugins::auth::AuthSessionValidator for AcceptingValidator {
    async fn is_valid(
        &self,
        _: &kxed::plugins::auth::StoredAuthSession,
    ) -> Result<bool, kxed::plugins::auth::AuthError> {
        Ok(true)
    }
}

#[cfg(feature = "auth")]
fn memory_auth_plugin() -> kxed::plugins::auth::AuthPlugin {
    use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore, SharedAuthStore};
    AuthPlugin::new().with_store(
        SharedAuthStore::new(MemoryAuthStore::new(16).expect("memory auth store")),
        AcceptingValidator,
    )
}

#[cfg(feature = "auth")]
#[tokio::test]
async fn built_in_auth_memory_store_is_blocked_by_multi_process_and_web_role() {
    for (key, value) in [
        ("server.multi_process", serde_json::json!(true)),
        ("server.role", serde_json::json!("web")),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let loader = base_loader(&dir)
            .with_override("audit.actor_id_type", "varchar")
            .unwrap()
            .with_override("auth.default_policy", "anonymous")
            .unwrap()
            .with_override(key, value)
            .unwrap();

        let report = App::new()
            .config(loader.clone())
            .plugin(memory_auth_plugin())
            .check_config();
        assert!(
            !report.is_ok(),
            "{key}: config check must reject memory auth"
        );
        assert!(
            report.errors.iter().any(|err| {
                err.contains("auth: this process runs in multi-process or split-role mode")
                    && err.contains("fabric.allow_process_local = [\"auth\"]")
            }),
            "{key}: {report}"
        );

        let start_err = App::new()
            .without_logging()
            .config(loader.clone())
            .plugin(memory_auth_plugin())
            .start()
            .await
            .err()
            .expect("start must reject memory auth")
            .to_string();
        assert!(
            start_err.contains("auth: this process runs in multi-process or split-role mode"),
            "{key}: {start_err}"
        );

        let allowed = loader
            .with_override("fabric.allow_process_local", ["auth", "rate_limit"])
            .unwrap();
        let ok_report = App::new()
            .config(allowed.clone())
            .plugin(memory_auth_plugin())
            .check_config();
        assert!(ok_report.is_ok(), "{key}: {ok_report}");

        let running = App::new()
            .without_logging()
            .config(allowed)
            .plugin(memory_auth_plugin())
            .start()
            .await
            .expect("acknowledged auth plugin should start");
        running.shutdown().await.expect("shutdown");
    }
}
