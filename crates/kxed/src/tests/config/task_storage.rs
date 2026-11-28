use super::*;
use kxed_core::ExposeSecret as _;

#[test]
fn task_storage_defaults_and_source_precedence_reach_typed_settings() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/tasks.toml"),
        "[storage]\nlease_duration = '15s'\npoll_interval = '250ms'\nstartup_timeout = '20s'\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__TASKS__STORAGE__LEASE_DURATION=12s\nKXED__TASKS__STORAGE__POLL_INTERVAL=200ms\nKXED__TASKS__STORAGE__STARTUP_TIMEOUT=15s\n",
    )
    .unwrap();
    for (files, dotenv, expected_lease, expected_poll, expected_startup) in [
        (false, false, 30, 100, 10),
        (true, false, 15, 250, 20),
        (true, true, 12, 200, 15),
    ] {
        let repository = ConfigLoader::testing()
            .root(root.path())
            .read_files(files)
            .read_dotenv(dotenv)
            .load()
            .unwrap();
        let settings = RuntimeConfig::from_repository(repository)
            .unwrap()
            .into_parts()
            .task;
        assert_eq!(
            settings.storage_lease_duration,
            std::time::Duration::from_secs(expected_lease)
        );
        assert_eq!(
            settings.storage_poll_interval(),
            std::time::Duration::from_millis(expected_poll)
        );
        assert_eq!(
            settings.storage_startup_timeout,
            std::time::Duration::from_secs(expected_startup)
        );
    }
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .with_override("tasks.storage.lease_duration", "9s")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        RuntimeConfig::from_repository(repository)
            .unwrap()
            .into_parts()
            .task
            .storage_lease_duration,
        std::time::Duration::from_secs(9)
    );
}

#[test]
fn task_storage_invalid_durations_fail_closed_without_echoing_values() {
    for (key, value) in [
        ("tasks.storage.lease_duration", "25h"),
        ("tasks.storage.lease_duration", "0s"),
        ("tasks.storage.poll_interval", "0s"),
        ("tasks.storage.poll_interval", "11s"),
        (
            "tasks.storage.poll_interval",
            "postgres://sentinel-secret@invalid.example/tasks",
        ),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(repository)
            .err()
            .expect("invalid storage duration accepted");
        assert!(
            !error.to_string().contains(value),
            "configured value leaked: {error}"
        );
    }
}

#[test]
fn task_storage_connection_settings_follow_sources_and_ephemeral_only_replaces_the_default_file() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(root.path().join("config/tasks.toml"), "[storage]\nurl = 'sqlite://file.sqlite?mode=rwc'\nnamespace = 'file'\nmax_connections = 2\n").unwrap();
    std::fs::write(root.path().join(".env"), "KXED__TASKS__STORAGE__URL=sqlite://dotenv.sqlite?mode=rwc\nKXED__TASKS__STORAGE__NAMESPACE=dotenv\nKXED__TASKS__STORAGE__MAX_CONNECTIONS=3\n").unwrap();
    for (files, dotenv, url, namespace, pool) in [
        (
            false,
            false,
            "sqlite://kxed-tasks.sqlite?mode=rwc",
            "kxed",
            4,
        ),
        (true, false, "sqlite://file.sqlite?mode=rwc", "file", 2),
        (true, true, "sqlite://dotenv.sqlite?mode=rwc", "dotenv", 3),
    ] {
        let repository = ConfigLoader::testing()
            .root(root.path())
            .read_files(files)
            .read_dotenv(dotenv)
            .load()
            .unwrap();
        let storage = sql_storage(
            RuntimeConfig::from_repository(repository)
                .unwrap()
                .into_parts()
                .task_storage,
        );
        assert_eq!(storage.url.expose_secret(), url);
        assert_eq!(storage.namespace, namespace);
        assert_eq!(storage.max_connections, pool);
    }
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .with_override("tasks.storage.url", "sqlite://override.sqlite?mode=rwc")
        .unwrap()
        .load()
        .unwrap();
    assert_eq!(
        sql_storage(
            RuntimeConfig::from_repository(repository)
                .unwrap()
                .into_parts()
                .task_storage
        )
        .url
        .expose_secret(),
        "sqlite://override.sqlite?mode=rwc"
    );
    let ephemeral_url = |overrides: &[(&str, &str)]| {
        let mut loader = RuntimeConfig::ephemeral().unwrap();
        for (key, value) in overrides {
            loader = loader.with_override(key, value).unwrap();
        }
        let parts = RuntimeConfig::from_repository(loader.load().unwrap())
            .unwrap()
            .into_parts();
        sql_storage(parts.task_storage)
            .url
            .expose_secret()
            .to_owned()
    };
    assert_eq!(ephemeral_url(&[]), "sqlite::memory:");
    let explicit = "sqlite://explicit.sqlite?mode=rwc";
    assert_eq!(ephemeral_url(&[("tasks.storage.url", explicit)]), explicit);
    let business = "sqlite://business.sqlite?mode=rwc";
    let seaorm = cfg!(any(
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    ));
    let followed = seaorm.then_some(business);
    assert_eq!(
        ephemeral_url(&[("database.url", business)]),
        followed.unwrap_or("sqlite::memory:")
    );
}

fn sql_storage(
    storage: crate::runtime::TaskStorageBackend,
) -> kxed_runtime::task::storage::SqlTaskStoreConfig {
    match storage {
        crate::runtime::TaskStorageBackend::Sql(config)
        | crate::runtime::TaskStorageBackend::Business(config) => config,
        crate::runtime::TaskStorageBackend::Memory => panic!("expected SQLite storage"),
        #[cfg(feature = "task-redis")]
        crate::runtime::TaskStorageBackend::Redis(_) => panic!("expected SQLite storage"),
    }
}

#[test]
fn task_storage_invalid_connection_settings_fail_closed_without_values() {
    for (key, value) in [
        (
            "tasks.storage.url",
            "unsupported://sentinel-password@invalid.example/tasks",
        ),
        ("tasks.storage.namespace", "sentinel-password/invalid"),
        ("tasks.storage.max_connections", "0"),
        ("tasks.storage.max_connections", "257"),
        ("tasks.storage.startup_timeout", "0s"),
        ("tasks.storage.connect_timeout", "301s"),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(repository)
            .err()
            .expect("invalid connection configuration accepted");
        assert!(
            !error.to_string().contains("sentinel-password"),
            "configured value leaked: {error}"
        );
    }
}
