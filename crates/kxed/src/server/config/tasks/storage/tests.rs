use crate::server::RuntimeConfig;
use kxed_core::ConfigLoader;

#[test]
fn redis_storage_requires_its_feature_and_never_falls_back_to_sqlite() {
    for url in [
        "redis://127.0.0.1:6379/0",
        "valkey://127.0.0.1:6379/0",
        "redis-cluster://127.0.0.1:7001?node=127.0.0.1:7002",
        "valkey-cluster://127.0.0.1:7001?node=127.0.0.1:7002",
        "redis-sentinel://127.0.0.1:26379?sentinelServiceName=kxed",
        "valkey-sentinel://127.0.0.1:26379?sentinelServiceName=kxed",
    ] {
        let error = storage_error("tasks.storage.url", url);
        assert_eq!(error.is_none(), cfg!(feature = "task-redis"), "{url}");
        if let Some(error) = error {
            assert!(error.contains("task-redis"), "{url}: {error}");
        }
    }

    for url in [
        "rediss://127.0.0.1:6380/0",
        "valkeys://127.0.0.1:6380/0",
        "rediss-cluster://127.0.0.1:7001?node=127.0.0.1:7002",
        "valkeys-cluster://127.0.0.1:7001?node=127.0.0.1:7002",
        "rediss-sentinel://127.0.0.1:26379?sentinelServiceName=kxed",
        "valkeys-sentinel://127.0.0.1:26379?sentinelServiceName=kxed",
    ] {
        let error = storage_error("tasks.storage.url", url);
        assert_eq!(error.is_none(), cfg!(feature = "task-redis-tls"), "{url}");
        if let Some(error) = error {
            let expected = if cfg!(feature = "task-redis") {
                "task-redis-tls"
            } else {
                "task-redis"
            };
            assert!(error.contains(expected), "{url}: {error}");
        }
    }

    for url in [
        "redis+unix:///tmp/redis.sock",
        "valkey+unix:///tmp/valkey.sock",
    ] {
        let error = storage_error("tasks.storage.url", url);
        if cfg!(not(feature = "task-redis")) {
            let error = error.expect("missing task-redis must fail");
            assert!(error.contains("task-redis"), "{url}: {error}");
        } else if cfg!(feature = "redis-unix-sockets") {
            assert!(error.is_none(), "{url}: {error:?}");
        } else if let Some(error) = error {
            assert!(error.contains("redis-unix-sockets"), "{url}: {error}");
        }
    }
}

#[test]
fn invalid_storage_connection_does_not_echo_credentials() {
    let error = storage_error("tasks.storage.url", "valkey://user:sentinel-password@/0").unwrap();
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
            crate::server::TaskStorageBackend::Sql(config) => config.url.expose_secret().to_owned(),
            crate::server::TaskStorageBackend::Business(config) => {
                format!("business:{}", config.url.expose_secret())
            }
            crate::server::TaskStorageBackend::Memory => "memory".to_owned(),
            #[cfg(feature = "task-redis")]
            crate::server::TaskStorageBackend::Redis(_) => panic!("expected SQL storage"),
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
    let error = storage_error("tasks.storage.max_connections", 0).unwrap();
    assert!(
        error.contains("storage.max_connections must be in 1..=256"),
        "{error}"
    );
}

#[test]
fn storage_namespace_follows_app_slug_unless_explicitly_configured() {
    for (name, namespace, expected) in [
        (None, None, "kxed"),
        (Some("Acme Shop!"), None, "acme_shop"),
        (Some("Acme Shop!"), Some("custom_ns"), "custom_ns"),
    ] {
        let mut loader = ConfigLoader::testing();
        if let Some(name) = name {
            loader = loader.with_override("app.name", name).unwrap();
        }
        if let Some(namespace) = namespace {
            loader = loader
                .with_override("tasks.storage.namespace", namespace)
                .unwrap();
        }
        let repo = loader.load().unwrap();
        let tasks = repo.config::<super::super::TasksConfig>().unwrap();
        assert_eq!(tasks.storage.effective_namespace(&repo).unwrap(), expected);
    }
}

fn redis_config(backend: &str, shared: Option<&str>, explicit: Option<&str>) -> ConfigLoader {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.backend", backend)
        .unwrap();
    for (path, value) in [("redis.url", shared), ("tasks.storage.url", explicit)] {
        if let Some(url) = value {
            loader = loader.with_override(path, url).unwrap();
        }
    }
    loader
}

#[test]
fn redis_backend_reuses_redis_url_prefers_explicit_url_and_errors_when_both_missing() {
    for backend in ["redis", "valkey"] {
        for shared in [
            None,
            Some(""),
            Some("redis://127.0.0.1:6379/0"),
            Some("redis-cluster://127.0.0.1:7001?node=127.0.0.1:7002"),
            Some("valkey-sentinel://127.0.0.1:26379?sentinelServiceName=kxed"),
        ] {
            for explicit in [
                None,
                Some(""),
                Some("redis://127.0.0.1:6380/9"),
                Some("valkey-cluster://127.0.0.1:7001?node=127.0.0.1:7002"),
                Some("redis-sentinel://127.0.0.1:26379?sentinelServiceName=kxed"),
            ] {
                let loader = redis_config(backend, shared, explicit);
                let result = RuntimeConfig::from_repository(loader.load().unwrap());
                #[cfg(feature = "task-redis")]
                {
                    use kxed_core::ExposeSecret as _;
                    let expected = [explicit, shared]
                        .into_iter()
                        .flatten()
                        .find(|s| !s.is_empty());
                    if let Some(url) = expected {
                        let super::TaskStorageBackend::Redis(config) =
                            result.unwrap().into_parts().task_storage
                        else {
                            panic!(
                                "expected {backend} for shared={shared:?}, explicit={explicit:?}"
                            );
                        };
                        assert_eq!(config.url.expose_secret(), url);
                    } else {
                        let error = result.err().expect("missing url").to_string();
                        assert!(
                            error.contains("tasks.storage.url") && error.contains("redis.url"),
                            "{error}"
                        );
                    }
                }
                #[cfg(not(feature = "task-redis"))]
                {
                    let error = result.err().expect("missing feature").to_string();
                    assert!(error.contains("task-redis"), "{error}");
                }
            }
        }
        let loader = redis_config(backend, None, Some("sqlite://tasks.sqlite?mode=rwc"));
        let error = RuntimeConfig::from_repository(loader.load().unwrap())
            .err()
            .expect("non-redis url")
            .to_string();
        assert!(error.contains("storage.backend"), "{error}");
    }
}

#[cfg(all(feature = "redis", feature = "task-redis"))]
#[test]
fn check_config_accepts_redis_task_backend_reusing_redis_plugin_and_rejects_missing_url() {
    for backend in ["redis", "valkey"] {
        for shared in [Some("redis://127.0.0.1:6379/0"), None] {
            let report = crate::App::new()
                .plugin(crate::plugins::redis::RedisPlugin::new())
                .config(redis_config(backend, shared, None))
                .check_config();
            if shared.is_some() {
                assert!(report.errors.is_empty(), "{:?}", report.errors);
            } else {
                assert!(
                    report
                        .errors
                        .iter()
                        .any(|error| error.contains("tasks.storage.url")
                            && error.contains("redis.url")),
                    "{:?}",
                    report.errors
                );
            }
        }
    }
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
    let redis_schemes = [
        "redis",
        "rediss",
        "valkey",
        "valkeys",
        "redis-cluster",
        "rediss-cluster",
        "valkey-cluster",
        "valkeys-cluster",
        "redis-sentinel",
        "rediss-sentinel",
        "valkey-sentinel",
        "valkeys-sentinel",
        "redis+unix",
        "valkey+unix",
        "REDIS",
        "Valkey-Cluster",
    ];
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

#[test]
fn storage_table_prefix_validates_and_propagates_to_sql_backends() {
    for invalid in ["", "1bad", "bad-name", "a;DROP TABLE x"] {
        let error = storage_error("tasks.storage.table_prefix", invalid)
            .expect("invalid table_prefix must fail closed");
        assert!(error.contains("storage."), "{invalid:?}: {error}");
    }
    let too_long = "a".repeat(50);
    assert!(storage_error("tasks.storage.table_prefix", too_long).is_some());

    #[cfg(feature = "task-sql")]
    {
        let explicit_repo = ConfigLoader::testing()
            .with_override("tasks.storage.url", "sqlite://tasks.sqlite?mode=rwc")
            .unwrap()
            .with_override("tasks.storage.table_prefix", "acme")
            .unwrap()
            .load()
            .unwrap();
        let parts = RuntimeConfig::from_repository(explicit_repo)
            .unwrap()
            .into_parts();
        let super::TaskStorageBackend::Sql(config) = parts.task_storage else {
            panic!("expected Sql task storage");
        };
        assert_eq!(
            config.tables,
            kxed_runtime::task::storage::TaskTables::with_prefix("acme").unwrap()
        );
    }

    #[cfg(all(
        feature = "task-sql",
        any(
            feature = "seaorm-sqlite",
            feature = "seaorm-postgres",
            feature = "seaorm-mysql"
        )
    ))]
    {
        let business_repo = ConfigLoader::testing()
            .with_override("database.url", "sqlite://shop.sqlite?mode=rwc")
            .unwrap()
            .with_override("tasks.storage.table_prefix", "shop_")
            .unwrap()
            .load()
            .unwrap();
        let parts = RuntimeConfig::from_repository(business_repo)
            .unwrap()
            .into_parts();
        let super::TaskStorageBackend::Business(config) = parts.task_storage else {
            panic!("expected Business task storage");
        };
        assert_eq!(
            config.tables,
            kxed_runtime::task::storage::TaskTables::with_prefix("shop").unwrap()
        );
    }
}
