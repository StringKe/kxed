use super::*;
use crate::plugin::PluginCapability;

struct Database;

impl PluginCapability for Database {}

struct DatabasePlugin;

impl Plugin for DatabasePlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<Database>();
    }
}

struct AlternateDatabasePlugin;

impl Plugin for AlternateDatabasePlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<Database>();
    }
}

struct RepositoryPlugin;

impl Plugin for RepositoryPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require_capability::<Database>();
    }
}

#[test]
fn capability_provider_orders_a_different_concrete_plugin() {
    let plugins = vec![
        RegisteredPlugin::new(RepositoryPlugin).unwrap(),
        RegisteredPlugin::new(DatabasePlugin).unwrap(),
    ];

    assert_eq!(resolve_graph(&plugins).unwrap(), vec![1, 0]);
}

#[test]
fn missing_capability_is_rejected_before_lifecycle_hooks() {
    let plugins = vec![RegisteredPlugin::new(RepositoryPlugin).unwrap()];

    assert!(matches!(
        resolve_graph(&plugins),
        Err(PluginError::MissingCapability { .. })
    ));
}

#[test]
fn duplicate_capability_provider_is_rejected() {
    let plugins = vec![
        RegisteredPlugin::new(DatabasePlugin).unwrap(),
        RegisteredPlugin::new(AlternateDatabasePlugin).unwrap(),
    ];

    assert!(matches!(
        resolve_graph(&plugins),
        Err(PluginError::DuplicateCapability { .. })
    ));
}
