use kxed_core::plugin::{PluginError, PluginManager, PluginPhase};
use kxed_core::{ConfigError, ConfigLoader};
use kxed_plugin_redis::{RedisConfig, RedisPlugin, RedisPool};
use kxed_plugin_seaorm::{DatabaseConfig, DatabasePool, SeaOrmPlugin};

pub async fn verify() -> Result<(), Box<dyn std::error::Error>> {
    verify_redis().await?;
    verify_database().await?;
    Ok(())
}

async fn verify_redis() -> Result<(), Box<dyn std::error::Error>> {
    let repository = ConfigLoader::testing().load()?;
    assert_section(repository.section::<RedisConfig>(), "redis");

    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository)?;
    manager.register(RedisPlugin::new())?;
    assert_start_failure(manager.boot().await, "kxed_plugin_redis");
    assert!(!manager.app_state().contains::<RedisPool>());
    assert!(!manager.readiness().is_ready());
    Ok(())
}

async fn verify_database() -> Result<(), Box<dyn std::error::Error>> {
    let repository = ConfigLoader::testing().load()?;
    assert_section(repository.section::<DatabaseConfig>(), "database");

    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository)?;
    manager.register(SeaOrmPlugin::new())?;
    assert_start_failure(manager.boot().await, "kxed_plugin_seaorm");
    assert!(!manager.app_state().contains::<DatabasePool>());
    assert!(!manager.readiness().is_ready());
    Ok(())
}

fn assert_section<T>(result: Result<T, ConfigError>, expected: &'static str) {
    assert!(matches!(
        result,
        Err(ConfigError::Section { namespace, .. }) if namespace == expected
    ));
}

fn assert_start_failure(result: Result<(), PluginError>, plugin_fragment: &str) {
    assert!(matches!(
        result,
        Err(PluginError::Lifecycle {
            plugin,
            phase: PluginPhase::Start,
            ..
        }) if plugin.contains(plugin_fragment)
    ));
}
