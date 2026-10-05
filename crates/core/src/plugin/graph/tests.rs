use super::*;
use crate::plugin::PluginCapability;

struct Database;

impl PluginCapability for Database {}

struct DatabasePlugin;

impl Plugin for DatabasePlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<Database>();
    }
}

struct AlternateDatabasePlugin;

impl Plugin for AlternateDatabasePlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<Database>();
    }
}

struct RepositoryPlugin;

impl Plugin for RepositoryPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<Database>();
    }
}

#[test]
fn capability_provider_orders_a_different_concrete_plugin() {
    let plugins = vec![
        RegisteredPlugin::new(RepositoryPlugin, None).unwrap(),
        RegisteredPlugin::new(DatabasePlugin, None).unwrap(),
    ];

    assert_eq!(resolve_graph(&plugins).unwrap(), vec![1, 0]);
}

#[test]
fn missing_capability_is_rejected_before_lifecycle_hooks() {
    let plugins = vec![RegisteredPlugin::new(RepositoryPlugin, None).unwrap()];

    assert!(matches!(
        resolve_graph(&plugins),
        Err(PluginError::MissingCapability { .. })
    ));
}

#[test]
fn duplicate_capability_provider_is_rejected() {
    let plugins = vec![
        RegisteredPlugin::new(DatabasePlugin, None).unwrap(),
        RegisteredPlugin::new(AlternateDatabasePlugin, None).unwrap(),
    ];

    assert!(matches!(
        resolve_graph(&plugins),
        Err(PluginError::DuplicateCapability { .. })
    ));
}

struct LatePlugin;

impl Plugin for LatePlugin {}

#[test]
fn ordered_after_edges_beat_registration_order() {
    let mut late = PluginRegistry::new();
    late.try_register(LatePlugin).unwrap();
    late.add_ordered_after(&[PluginId::of::<DatabasePlugin>()]);
    let mut registry = PluginRegistry::new();
    registry.try_register(LatePlugin).unwrap();
    let (baseline, _) = registry.into_parts();
    assert_eq!(resolve_graph(&baseline).unwrap(), vec![0]);

    let mut registry = PluginRegistry::new();
    registry.extend(late);
    registry.try_register(DatabasePlugin).unwrap();
    let (plugins, errors) = registry.into_parts();
    assert!(errors.is_empty());

    assert_eq!(resolve_graph(&plugins).unwrap(), vec![1, 0]);
}

/// 延迟到 build 的 registration error 要全部报告，否则修一个才能看到下一个。
#[test]
fn build_reports_every_deferred_registration_error() {
    let mut registry = PluginRegistry::new();
    registry.register(LatePlugin).register(LatePlugin);
    registry.register(DatabasePlugin).register(DatabasePlugin);
    let mut manager = crate::plugin::PluginManager::new();
    manager.register_all(registry).unwrap();
    let error = manager.build().unwrap_err();
    let PluginError::Registration { errors } = &error else {
        panic!("expected every registration error, got {error}");
    };
    assert_eq!(errors.len(), 2, "{error}");
    let message = error.to_string();
    assert!(
        message.contains(PluginId::of::<LatePlugin>().name()),
        "{message}"
    );
    assert!(
        message.contains(PluginId::of::<DatabasePlugin>().name()),
        "{message}"
    );
}
