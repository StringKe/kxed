use super::*;

fn section_error(path: &str, value: impl serde::Serialize) -> String {
    ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap()
        .config::<CacheConfig>()
        .err()
        .unwrap_or_else(|| panic!("{path} must fail closed"))
        .to_string()
}

#[test]
fn invalid_capacity_and_entry_bounds_are_rejected() {
    for (path, value) in [
        ("cache.max_capacity_bytes", 0_u64),
        ("cache.max_capacity_bytes", 1_073_741_825),
        ("cache.max_entries", 0),
        ("cache.max_entries", 1_048_577),
    ] {
        assert!(section_error(path, value).contains(path.trim_start_matches("cache.")));
    }
}

#[test]
fn expiration_outside_one_second_and_the_moka_limit_is_rejected_before_build() {
    for key in ["cache.time_to_live", "cache.time_to_idle"] {
        for value in ["0s", "31536000001s"] {
            let message = section_error(key, value);
            assert!(
                message.contains(key.trim_start_matches("cache."))
                    && message.contains("must be between"),
                "{key}={value}: {message}"
            );
        }
    }
}

#[test]
fn unit_suffixed_and_misspelled_keys_are_rejected() {
    for key in [
        "cache.time_to_live_secs",
        "cache.time_to_idle_secs",
        "cache.allow_process_local_in_cluster",
        "cache.redis.prefixx",
    ] {
        let message = section_error(key, 300);
        assert!(
            message.contains(key.rsplit('.').next().unwrap()),
            "{message}"
        );
    }
}

#[test]
fn defaults_keep_a_bounded_redis_layout() {
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<CacheConfig>()
        .unwrap();
    assert_eq!(config.redis.prefix, "default");
    assert_eq!(config.redis.max_value_bytes, 1_048_576);
    assert_eq!(
        config.redis.generation_refresh_interval,
        std::time::Duration::from_secs(1)
    );
}

/// 非法 prefix 的报错只说规则，不回显配置值。
#[test]
fn an_invalid_redis_prefix_is_rejected_without_echoing_it() {
    for value in [
        "",
        "has space",
        "with:colon",
        "secret-tenant-name-that-is-far-too-long-to-be-a-redis-key-prefix-x",
    ] {
        let message = section_error("cache.redis.prefix", value);
        assert!(message.contains("redis.prefix"), "{message}");
        if !value.is_empty() {
            assert!(!message.contains(value), "{message}");
        }
    }
}

#[test]
fn redis_value_and_refresh_bounds_are_enforced() {
    for (path, value) in [
        ("cache.redis.max_value_bytes", serde_json::json!(0)),
        ("cache.redis.max_value_bytes", serde_json::json!(16_777_217)),
        (
            "cache.redis.generation_refresh_interval",
            serde_json::json!("99ms"),
        ),
        (
            "cache.redis.generation_refresh_interval",
            serde_json::json!("61s"),
        ),
    ] {
        let message = section_error(path, value);
        assert!(
            message.contains(path.trim_start_matches("cache.")),
            "{message}"
        );
    }
}

/// `KXED__CACHE__REDIS__PREFIX` 覆盖文件与默认值；双下划线分层，单下划线留在键名里。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/cache.toml"),
        "[redis]\nprefix = \"from-file\"\nmax_value_bytes = 2048\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__CACHE__REDIS__PREFIX=from-env\nKXED__CACHE__REDIS__GENERATION_REFRESH_INTERVAL=2s\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = loader().load().unwrap().config::<CacheConfig>().unwrap();
    assert_eq!(file.redis.prefix, "from-file");
    assert_eq!(
        file.redis.generation_refresh_interval,
        std::time::Duration::from_secs(1)
    );
    let env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<CacheConfig>()
        .unwrap();
    assert_eq!(env.redis.prefix, "from-env");
    assert_eq!(env.redis.max_value_bytes, 2048);
    assert_eq!(
        env.redis.generation_refresh_interval,
        std::time::Duration::from_secs(2)
    );
}
