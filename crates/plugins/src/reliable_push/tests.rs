use super::*;
use kxed_core::plugin::PluginId;
use kxed_core::ConfigLoader;

fn probe_with(overrides: &[(&str, &str)], registered: &[PluginId]) -> ProcessLocalProbe {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).unwrap();
    }
    let repo = loader.load().unwrap();
    ProcessLocalProbe::new(repo, registered.to_vec())
}

#[test]
fn database_backend_without_seaorm_plugin_fails_config_check() {
    let probe = probe_with(&[("reliable_push.backend", "sql")], &[]);
    let error = ReliablePushPlugin::check_type_config(&probe)
        .expect_err("database backend without SeaOrmPlugin must fail");
    assert!(
        error.to_string().contains("SeaOrmPlugin"),
        "error should guide SeaOrmPlugin registration: {error}"
    );
}

#[cfg(feature = "seaorm-sqlite")]
#[test]
fn database_backend_reports_process_local_for_sqlite_memory_and_shared_for_file_db() {
    let registered = [PluginId::of::<crate::seaorm::SeaOrmPlugin>()];
    let sqlite_probe = probe_with(
        &[
            ("reliable_push.backend", "database"),
            ("database.url", "sqlite::memory:"),
        ],
        &registered,
    );
    let surfaces = ReliablePushPlugin::new()
        .process_local_surfaces(&sqlite_probe)
        .unwrap();
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].surface, ProcessLocalSurface::ReliablePush);

    let file_probe = probe_with(
        &[
            ("reliable_push.backend", "sql"),
            ("database.url", "sqlite:///tmp/kxed-reliable-push-shared.db"),
        ],
        &registered,
    );
    let shared = ReliablePushPlugin::new()
        .process_local_surfaces(&file_probe)
        .unwrap();
    assert!(
        shared.is_empty(),
        "non-memory database is not process-local"
    );
}
