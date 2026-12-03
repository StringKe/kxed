use crate::runtime::RuntimeConfig;
use kxed_core::ConfigLoader;

#[test]
fn redis_storage_requires_its_feature_and_never_falls_back_to_sqlite() {
    for scheme in ["redis", "valkey"] {
        let repository = ConfigLoader::testing()
            .with_override("tasks.storage.url", format!("{scheme}://127.0.0.1:6379/0"))
            .unwrap()
            .load()
            .unwrap();
        let result = RuntimeConfig::from_repository(repository);
        if cfg!(feature = "task-redis") {
            assert!(result.is_ok());
        } else {
            let error = result.err().unwrap().to_string();
            assert!(error.contains("task-redis"));
        }
    }
}

#[test]
fn invalid_storage_connection_does_not_echo_credentials() {
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "valkey://user:sentinel-password@/0")
        .unwrap()
        .load()
        .unwrap();
    let error = RuntimeConfig::from_repository(repository)
        .err()
        .unwrap()
        .to_string();
    assert!(!error.contains("sentinel-password"));
    assert!(!error.contains("user:"));
}

fn storage_error(key: &str, value: impl serde::Serialize) -> Option<String> {
    let repository = ConfigLoader::testing()
        .with_override(key, value)
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository)
        .err()
        .map(|error| error.to_string())
}

#[test]
fn sql_storage_urls_without_their_feature_name_the_facade_feature() {
    for (url, enabled, feature) in [
        (
            "sqlite://kxed:sentinel-password@db/kxed",
            cfg!(feature = "task-sqlite"),
            "task-sqlite",
        ),
        (
            "postgres://kxed:sentinel-password@db/kxed",
            cfg!(feature = "task-postgres"),
            "task-postgres",
        ),
        (
            "mysql://kxed:sentinel-password@db/kxed",
            cfg!(feature = "task-mysql"),
            "task-mysql",
        ),
    ] {
        match storage_error("tasks.storage.url", url) {
            None => assert!(enabled, "{url}"),
            Some(error) => {
                assert!(!enabled, "{error}");
                assert!(error.contains(feature), "{error}");
                assert!(!error.contains("sentinel-password"), "{error}");
            }
        }
    }
}

#[test]
fn process_local_acknowledgement_lives_only_under_fabric() {
    let error = storage_error("tasks.storage.allow_process_local_in_cluster", true)
        .expect("the storage section has no acknowledgement key");
    assert!(error.contains("allow_process_local_in_cluster"), "{error}");
    assert!(!error.contains("kxed-tasks.sqlite"), "{error}");

    let error = storage_error("fabric.allow_process_local", ["tasks"])
        .expect("an unknown surface fails closed");
    assert!(error.contains("\"tasks\""), "{error}");
    assert!(error.contains("task_storage"), "{error}");
    assert!(storage_error("fabric.allow_process_local", ["task_storage"]).is_none());
}

/// 显式 `tasks.storage.url` 优先，其次是 SQL 业务库，都没有时才是缺省文件；内存库不算业务库。
#[cfg(any(
    feature = "seaorm-sqlite",
    feature = "seaorm-postgres",
    feature = "seaorm-mysql"
))]
#[test]
fn task_storage_follows_the_business_database_unless_it_is_set() {
    use kxed_core::ExposeSecret as _;
    let url_of = |overrides: &[(&str, &str)]| {
        let mut loader = ConfigLoader::testing();
        for (key, value) in overrides {
            loader = loader.with_override(key, *value).unwrap();
        }
        let parts = RuntimeConfig::from_repository(loader.load().unwrap())
            .unwrap()
            .into_parts();
        match parts.task_storage {
            crate::runtime::TaskStorageBackend::Sql(config) => {
                config.url.expose_secret().to_owned()
            }
            crate::runtime::TaskStorageBackend::Business(config) => {
                format!("business:{}", config.url.expose_secret())
            }
            crate::runtime::TaskStorageBackend::Memory => "memory".to_owned(),
            #[cfg(feature = "task-redis")]
            crate::runtime::TaskStorageBackend::Redis(_) => panic!("expected SQL storage"),
        }
    };
    let business = ("database.url", "sqlite://shop.sqlite?mode=rwc");
    let explicit = ("tasks.storage.url", "sqlite://tasks.sqlite?mode=rwc");
    assert_eq!(url_of(&[business, explicit]), explicit.1);
    assert_eq!(url_of(&[business]), format!("business:{}", business.1));
    let default_file = if cfg!(feature = "task-sqlite") {
        "sqlite://kxed-tasks.sqlite?mode=rwc"
    } else {
        "memory"
    };
    assert_eq!(url_of(&[]), default_file);
    let memory = ("database.url", "sqlite::memory:");
    assert_eq!(url_of(&[memory]), default_file);
}

/// 没有编入 `task-sqlite` 的构建缺省就没有 URL：Task 在内存里运行，连接字段仍按同一组边界校验。
#[test]
fn a_storage_section_without_a_url_runs_in_memory_and_still_validates_its_fields() {
    let section = |max_connections: u32| {
        let mut value = super::defaults();
        value["url"] = serde_json::Value::Null;
        value["max_connections"] = max_connections.into();
        serde_json::from_value::<super::StorageSection>(value).unwrap()
    };
    let valid = section(4);
    assert!(matches!(
        valid.backend().unwrap(),
        super::TaskStorageBackend::Memory
    ));
    valid.validate().unwrap();
    let error = section(0).validate().unwrap_err().to_string();
    assert!(
        error.contains("storage.max_connections must be in 1..=256"),
        "{error}"
    );
}

#[test]
fn invalid_storage_fields_are_named_by_public_key() {
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.max_connections", 0)
        .unwrap()
        .load()
        .unwrap();
    let error = RuntimeConfig::from_repository(repository)
        .err()
        .unwrap()
        .to_string();
    assert!(
        error.contains("storage.max_connections must be in 1..=256"),
        "{error}"
    );
}

#[test]
fn storage_namespace_follows_app_slug_unless_explicitly_configured() {
    let default_repo = ConfigLoader::testing().load().unwrap();
    let default_tasks = default_repo.config::<super::super::TasksConfig>().unwrap();
    assert_eq!(
        default_tasks
            .storage
            .effective_namespace(&default_repo)
            .unwrap(),
        "kxed"
    );

    let named_repo = ConfigLoader::testing()
        .with_override("app.name", "Acme Shop!")
        .unwrap()
        .load()
        .unwrap();
    let named_tasks = named_repo.config::<super::super::TasksConfig>().unwrap();
    assert_eq!(
        named_tasks
            .storage
            .effective_namespace(&named_repo)
            .unwrap(),
        "acme_shop"
    );

    let explicit_repo = ConfigLoader::testing()
        .with_override("app.name", "Acme Shop!")
        .unwrap()
        .with_override("tasks.storage.namespace", "custom_ns")
        .unwrap()
        .load()
        .unwrap();
    let explicit_tasks = explicit_repo.config::<super::super::TasksConfig>().unwrap();
    assert_eq!(
        explicit_tasks
            .storage
            .effective_namespace(&explicit_repo)
            .unwrap(),
        "custom_ns"
    );
}
