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
#[cfg(all(
    feature = "task-sql",
    any(
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    )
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

#[test]
fn redis_backend_reuses_redis_url_prefers_explicit_url_and_errors_when_both_missing() {
    for backend in ["redis", "valkey"] {
        // 1. 仅配 redis.url + tasks.storage.backend = "redis"/"valkey"，自动复用 redis.url（即使编入了 task-sqlite 默认文件）
        let reused_repo = ConfigLoader::testing()
            .with_override("tasks.storage.backend", backend)
            .unwrap()
            .with_override("redis.url", "redis://127.0.0.1:6379/2")
            .unwrap()
            .load()
            .unwrap();
        let reused = RuntimeConfig::from_repository(reused_repo);
        #[cfg(feature = "task-redis")]
        {
            use kxed_core::ExposeSecret as _;
            let parts = reused.unwrap().into_parts();
            match parts.task_storage {
                crate::runtime::TaskStorageBackend::Redis(config) => {
                    assert_eq!(config.url.expose_secret(), "redis://127.0.0.1:6379/2");
                }
                _ => panic!("expected Redis task storage when tasks.storage.backend = {backend}"),
            }
        }
        #[cfg(not(feature = "task-redis"))]
        {
            let error = reused.err().unwrap().to_string();
            assert!(error.contains("task-redis"), "{error}");
        }

        // 2. tasks.storage.url 为空串时同样回退复用 redis.url
        let empty_url_repo = ConfigLoader::testing()
            .with_override("tasks.storage.backend", backend)
            .unwrap()
            .with_override("tasks.storage.url", "")
            .unwrap()
            .with_override("redis.url", "valkey://127.0.0.1:6379/3")
            .unwrap()
            .load()
            .unwrap();
        let empty_url_result = RuntimeConfig::from_repository(empty_url_repo);
        #[cfg(feature = "task-redis")]
        {
            use kxed_core::ExposeSecret as _;
            let parts = empty_url_result.unwrap().into_parts();
            match parts.task_storage {
                crate::runtime::TaskStorageBackend::Redis(config) => {
                    assert_eq!(config.url.expose_secret(), "valkey://127.0.0.1:6379/3");
                }
                _ => panic!("expected Redis task storage when tasks.storage.url is empty"),
            }
        }
        #[cfg(not(feature = "task-redis"))]
        {
            assert!(empty_url_result
                .err()
                .unwrap()
                .to_string()
                .contains("task-redis"));
        }

        // 3. 显式 tasks.storage.url 优先于 redis.url（支持独立 Redis 实例）
        let explicit_repo = ConfigLoader::testing()
            .with_override("tasks.storage.backend", backend)
            .unwrap()
            .with_override("redis.url", "redis://127.0.0.1:6379/0")
            .unwrap()
            .with_override("tasks.storage.url", "redis://127.0.0.1:6380/9")
            .unwrap()
            .load()
            .unwrap();
        let explicit_result = RuntimeConfig::from_repository(explicit_repo);
        #[cfg(feature = "task-redis")]
        {
            use kxed_core::ExposeSecret as _;
            let parts = explicit_result.unwrap().into_parts();
            match parts.task_storage {
                crate::runtime::TaskStorageBackend::Redis(config) => {
                    assert_eq!(config.url.expose_secret(), "redis://127.0.0.1:6380/9");
                }
                _ => panic!("expected explicit tasks.storage.url to take priority"),
            }
        }
        #[cfg(not(feature = "task-redis"))]
        {
            assert!(explicit_result
                .err()
                .unwrap()
                .to_string()
                .contains("task-redis"));
        }

        // 4. 两者均未配置（或为空）时报清晰校验错误
        let missing_repo = ConfigLoader::testing()
            .with_override("tasks.storage.backend", backend)
            .unwrap()
            .load()
            .unwrap();
        let missing_error = RuntimeConfig::from_repository(missing_repo)
            .err()
            .expect("missing both tasks.storage.url and redis.url must fail")
            .to_string();
        #[cfg(feature = "task-redis")]
        {
            assert!(
                missing_error.contains("tasks.storage.url"),
                "{missing_error}"
            );
            assert!(missing_error.contains("redis.url"), "{missing_error}");
        }
        #[cfg(not(feature = "task-redis"))]
        {
            assert!(missing_error.contains("task-redis"), "{missing_error}");
        }
    }

    // 5. backend = "redis" 但显式 URL 是非 Redis 协议时拒绝
    let mismatch_repo = ConfigLoader::testing()
        .with_override("tasks.storage.backend", "redis")
        .unwrap()
        .with_override("tasks.storage.url", "sqlite://tasks.sqlite?mode=rwc")
        .unwrap()
        .load()
        .unwrap();
    let mismatch_error = RuntimeConfig::from_repository(mismatch_repo)
        .err()
        .expect("non-redis storage.url with backend = redis must fail")
        .to_string();
    assert!(
        mismatch_error.contains("storage.backend"),
        "{mismatch_error}"
    );
}

#[cfg(all(feature = "redis", feature = "task-redis"))]
#[test]
fn check_config_accepts_redis_task_backend_reusing_redis_plugin_and_rejects_missing_url() {
    let valid_loader = ConfigLoader::testing()
        .with_override("tasks.storage.backend", "redis")
        .unwrap()
        .with_override("redis.url", "redis://127.0.0.1:6379/0")
        .unwrap();
    let valid_report = crate::App::new()
        .plugin(crate::plugins::redis::RedisPlugin::new())
        .config(valid_loader)
        .check_config();
    assert!(
        valid_report.errors.is_empty(),
        "expected clean config check: {:?}",
        valid_report.errors
    );

    let missing_loader = ConfigLoader::testing()
        .with_override("tasks.storage.backend", "redis")
        .unwrap();
    let missing_report = crate::App::new()
        .plugin(crate::plugins::redis::RedisPlugin::new())
        .config(missing_loader)
        .check_config();
    assert!(
        missing_report
            .errors
            .iter()
            .any(|error| error.contains("tasks.storage.url") && error.contains("redis.url")),
        "expected missing url error in config check: {:?}",
        missing_report.errors
    );
}

#[test]
fn sql_backend_validates_task_sql_feature_gate() {
    let mut value = super::defaults();
    value["backend"] = serde_json::json!("sql");
    let section = serde_json::from_value::<super::StorageSection>(value).unwrap();
    let result = section.validate();
    #[cfg(feature = "task-sql")]
    assert!(result.is_ok(), "{result:?}");
    #[cfg(not(feature = "task-sql"))]
    assert!(
        result.unwrap_err().to_string().contains("task-sql"),
        "expected task-sql feature error"
    );
}

#[test]
fn proptest_scheme_routing_keeps_redis_percent_passwords_out_of_sql_and_rejects_malformed() {
    let mut state: u64 = 0x517c_c1b7_2722_0a95;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let redis_schemes = ["redis", "rediss", "valkey", "valkeys", "REDIS", "Valkey"];
    let sql_schemes = ["sqlite", "postgres", "postgresql", "mysql", "SQLITE"];
    let bad_prefixes = ["1redis", "_redis", "!redis", "", "re_dis", "re dis"];

    for _ in 0..200 {
        let scheme = redis_schemes[(next() as usize) % redis_schemes.len()];
        let raw = format!(
            "{scheme}://u{:x}:p{:x}%{:x}@127.0.0.1:6379/{}",
            next() & 0xffff,
            next() & 0xff,
            next() & 0xff,
            next() % 16
        );
        let extracted = super::extract_scheme(&raw);
        assert_eq!(
            extracted.as_deref(),
            Some(scheme.to_ascii_lowercase().as_str())
        );
        assert!(super::is_redis_scheme(extracted.as_deref()));

        let mut value = super::defaults();
        value["url"] = serde_json::json!(raw);
        let section = serde_json::from_value::<super::StorageSection>(value).unwrap();
        let backend = section.backend();
        #[cfg(feature = "task-redis")]
        assert!(matches!(backend, Ok(super::TaskStorageBackend::Redis(_))));
        #[cfg(not(feature = "task-redis"))]
        {
            let err = backend
                .err()
                .expect("redis url without task-redis must fail")
                .to_string();
            assert!(err.contains("task-redis"), "{err}");
        }

        let sql_scheme = sql_schemes[(next() as usize) % sql_schemes.len()];
        let sql_raw = format!("{sql_scheme}://user:p%ss@db/app");
        let sql_extracted = super::extract_scheme(&sql_raw);
        assert_eq!(
            sql_extracted.as_deref(),
            Some(sql_scheme.to_ascii_lowercase().as_str())
        );
        assert!(!super::is_redis_scheme(sql_extracted.as_deref()));

        let bad = bad_prefixes[(next() as usize) % bad_prefixes.len()];
        assert_eq!(super::extract_scheme(&format!("{bad}://host")), None);
    }
}
