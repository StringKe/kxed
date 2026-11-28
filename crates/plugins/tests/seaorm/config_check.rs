//! 部署漏注入 `database.url` 时 section 没有任何取值，`config check` 预检与启动要给出同一个结论、同一类别。

use kxed_core::plugin::{Plugin, PluginError, PluginManager, PluginPhase, ProcessLocalProbe};
use kxed_core::ConfigLoader;
use kxed_plugins::seaorm::SeaOrmPlugin;

const MISSING_URL: &str = "database URL is invalid or unsupported";

#[tokio::test]
async fn a_missing_database_url_fails_the_config_check_and_start_alike() {
    let repository = ConfigLoader::testing().load().unwrap();
    let probe = ProcessLocalProbe::new(repository.clone(), Vec::new());
    let checked = <SeaOrmPlugin as Plugin>::check_type_config(&probe)
        .expect_err("the config check rejects a missing url")
        .to_string();
    assert!(checked.contains(MISSING_URL), "{checked}");
    let checked_instance = SeaOrmPlugin::new()
        .check_config(&probe)
        .expect_err("the instance check agrees")
        .to_string();
    assert_eq!(checked_instance, checked);

    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    let error = manager
        .boot()
        .await
        .expect_err("startup rejects a missing url");
    let started = error.to_string();
    assert!(
        matches!(
            error,
            PluginError::Lifecycle {
                phase: PluginPhase::Build,
                ..
            }
        ),
        "{started}"
    );
    assert!(error.is_configuration(), "{started}");
    assert!(started.contains(MISSING_URL), "{started}");
}
