use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_plugins::inspect::{InspectConfig, InspectPlugin, InspectedRequests, MAX_ENTRIES};

fn section_error(path: &str, value: impl serde::Serialize) -> String {
    ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap()
        .config::<InspectConfig>()
        .err()
        .unwrap_or_else(|| panic!("{path} must fail closed"))
        .to_string()
}

/// 不设 `enabled` 时 debug 构建记录、release 构建不记录；测试是 debug 构建。
#[test]
fn defaults_keep_a_thousand_requests_and_record_only_in_debug_builds() {
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .config::<InspectConfig>()
        .unwrap();
    assert_eq!(config.max_entries, 1000);
    assert_eq!(config.enabled, None);
    assert_eq!(config.is_enabled(), cfg!(debug_assertions));
}

/// `.env` 的 `KXED__INSPECT__MAX_ENTRIES` 覆盖 `config/inspect.toml`，文件里的其他键保留。
#[test]
fn environment_values_override_the_file_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    let file = "enabled = false\nmax_entries = 200\n";
    std::fs::write(root.path().join("config/inspect.toml"), file).unwrap();
    std::fs::write(root.path().join(".env"), "KXED__INSPECT__MAX_ENTRIES=300\n").unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let from_file = loader().load().unwrap().config::<InspectConfig>().unwrap();
    assert_eq!(
        (from_file.enabled, from_file.max_entries),
        (Some(false), 200)
    );
    let from_env = loader()
        .read_dotenv(true)
        .load()
        .unwrap()
        .config::<InspectConfig>()
        .unwrap();
    assert_eq!((from_env.enabled, from_env.max_entries), (Some(false), 300));
}

/// 越界与拼错的键启动前失败，错误只写合法范围，不回显取值。
#[test]
fn out_of_range_sizes_and_misspelled_keys_are_rejected() {
    for size in [0, MAX_ENTRIES + 1, 987_654] {
        let message = section_error("inspect.max_entries", size);
        assert!(
            message.contains("max_entries must be between 1 and 10000"),
            "{message}"
        );
        assert!(!message.contains("987654"), "{message}");
    }
    let message = section_error("inspect.max_entry", 10);
    assert!(message.contains("max_entry"), "{message}");
    let message = section_error("inspect.enabled", "not-a-bool");
    assert!(message.contains("`inspect.enabled`"), "{message}");
    assert!(!message.contains("not-a-bool"), "{message}");
}

/// `config check` 预检与启动对同一份错误配置给出同一结论，启动按配置错误失败。
#[tokio::test]
async fn the_config_check_and_startup_reject_the_same_size() {
    let config = ConfigLoader::testing()
        .with_override("inspect.max_entries", 0)
        .and_then(|loader| loader.load());
    let checked = match config {
        Ok(config) => InspectPlugin::check_type_config(&ProcessLocalProbe::new(config, Vec::new()))
            .expect_err("the config check rejects it")
            .to_string(),
        Err(error) => error.to_string(),
    };
    assert!(checked.contains("max_entries must be between"), "{checked}");
    let error = PluginHarness::new()
        .config_override("inspect.max_entries", 0)
        .plugin(InspectPlugin::new())
        .boot()
        .await
        .err()
        .expect("startup fails closed");
    assert!(error.is_configuration(), "{error}");
    assert!(
        error.to_string().contains("max_entries must be between"),
        "{error}"
    );
}

/// 关闭时不提供缓冲、不挂运维路由，`routes` 命令也不列出它。
#[tokio::test]
async fn a_disabled_plugin_offers_no_state_and_no_route() {
    let repository = ConfigLoader::testing()
        .with_override("inspect.enabled", false)
        .unwrap()
        .load()
        .unwrap();
    assert!(InspectPlugin::new().routes(&repository).unwrap().is_empty());
    let mut running = PluginHarness::new()
        .config_override("inspect.enabled", false)
        .plugin(InspectPlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(running.state::<InspectedRequests>().is_none());
    let routes = running.state::<kxed_core::ManagementRoutes>().unwrap();
    assert_eq!(routes.seal().unwrap().1, 0);
    running.shutdown().await.unwrap();
}
