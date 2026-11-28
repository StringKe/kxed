use kxed_core::plugin::{PluginError, PluginManager, PluginPhase};
use kxed_core::{ConfigError, ConfigLoader};
use kxed_plugins::redis::{RedisConfig, RedisPlugin, RedisPool};
use kxed_plugins::seaorm::{DatabaseConfig, DatabaseConnection, SeaOrmPlugin};

pub async fn verify() -> Result<(), Box<dyn std::error::Error>> {
    verify_redis().await?;
    verify_database().await?;
    Ok(())
}

async fn verify_redis() -> Result<(), Box<dyn std::error::Error>> {
    let repository = ConfigLoader::testing().load()?;
    assert!(!repository.config::<RedisConfig>()?.is_configured());

    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository)?;
    manager.register(RedisPlugin::new())?;
    manager.boot().await?;
    assert!(!manager.app_state().contains::<RedisPool>());
    assert!(manager.readiness().is_ready());
    manager.shutdown().await?;
    Ok(())
}

async fn verify_database() -> Result<(), Box<dyn std::error::Error>> {
    let repository = ConfigLoader::testing().load()?;
    assert_section(repository.config::<DatabaseConfig>(), "database");

    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository)?;
    manager.register(SeaOrmPlugin::new())?;
    assert_startup_config_failure(manager.boot().await, "kxed_plugins::seaorm");
    assert!(!manager.app_state().contains::<DatabaseConnection>());
    assert!(!manager.readiness().is_ready());
    Ok(())
}

fn assert_section<T>(result: Result<T, ConfigError>, expected: &'static str) {
    assert!(matches!(
        result,
        Err(ConfigError::Section { namespace, .. }) if namespace == expected
    ));
}

fn assert_startup_config_failure(result: Result<(), PluginError>, plugin_fragment: &str) {
    let error = result.expect_err("a missing database section must fail startup");
    assert!(error.is_configuration());
    assert!(matches!(
        error,
        PluginError::Lifecycle {
            plugin,
            phase: PluginPhase::Build,
            ..
        } if plugin.contains(plugin_fragment)
    ));
}
