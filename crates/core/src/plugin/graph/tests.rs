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

struct HintedCapability;

impl PluginCapability for HintedCapability {
    const HINT: Option<crate::plugin::CapabilityHint> = Some(crate::plugin::CapabilityHint::new(
        "HintedPlugin::new()",
        "hinted-feature",
    ));
}

struct HintedConsumer;

impl Plugin for HintedConsumer {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<HintedCapability>();
    }
}

#[test]
fn missing_capability_includes_plugin_and_feature_hint_when_declared() {
    let plugins = vec![RegisteredPlugin::new(HintedConsumer, None).unwrap()];
    let message = resolve_graph(&plugins).unwrap_err().to_string();
    assert!(message.contains("HintedPlugin::new()"), "{message}");
    assert!(message.contains("hinted-feature"), "{message}");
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

/// 内嵌 `DatabasePlugin` 的组合入口，与单独注册的 `DatabasePlugin` 提供同一 capability 时报错给出改法。
struct BundlePlugin;

impl Plugin for BundlePlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<Database>();
    }

    fn embedded_plugins() -> Vec<PluginId> {
        vec![PluginId::of::<DatabasePlugin>()]
    }
}

#[test]
fn a_duplicate_capability_against_a_composite_names_the_fix() {
    for plugins in [
        vec![
            RegisteredPlugin::new(DatabasePlugin, None).unwrap(),
            RegisteredPlugin::new(BundlePlugin, None).unwrap(),
        ],
        vec![
            RegisteredPlugin::new(BundlePlugin, None).unwrap(),
            RegisteredPlugin::new(DatabasePlugin, None).unwrap(),
        ],
    ] {
        let error = resolve_graph(&plugins).unwrap_err();
        let bundle = PluginId::of::<BundlePlugin>().name();
        assert!(
            matches!(&error, PluginError::DuplicateCapability { composite: Some(name), .. } if *name == bundle),
            "{error}"
        );
        let message = error.to_string();
        let database = PluginId::of::<DatabasePlugin>().name();
        assert!(
            message.contains(&format!("remove the separately registered {database}")),
            "{message}"
        );
    }
    let unrelated = vec![
        RegisteredPlugin::new(DatabasePlugin, None).unwrap(),
        RegisteredPlugin::new(AlternateDatabasePlugin, None).unwrap(),
    ];
    let error = resolve_graph(&unrelated).unwrap_err();
    assert!(
        !error.to_string().contains("remove the separately"),
        "{error}"
    );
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

struct CycleA;

impl Plugin for CycleA {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.after::<CycleB>();
    }
}

struct CycleB;

impl Plugin for CycleB {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.after::<CycleA>();
    }
}

/// 预检与 build 给出同一组图错误；还有未构造的 plugin 时缺 capability 不下结论，重名与环照报。
#[test]
fn graph_errors_match_the_build_and_stay_silent_on_unseen_providers() {
    let mut framework = PluginRegistry::new();
    framework.register(DatabasePlugin);
    let mut custom = PluginRegistry::new();
    custom.register(RepositoryPlugin);
    assert!(custom.graph_errors(&framework, false).is_empty());
    let alone = custom.graph_errors(&PluginRegistry::new(), false);
    let mut manager = crate::plugin::PluginManager::new();
    let mut started = PluginRegistry::new();
    started.register(RepositoryPlugin);
    manager.register_all(started).unwrap();
    assert_eq!(alone, vec![manager.build().unwrap_err().to_string()]);
    assert!(custom.graph_errors(&PluginRegistry::new(), true).is_empty());

    custom
        .register(DatabasePlugin)
        .register(CycleA)
        .register(CycleB);
    let errors = custom.graph_errors(&framework, true);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("duplicate plugin"), "{errors:?}");
    assert!(
        errors[1].contains(PluginId::of::<CycleA>().name()),
        "{errors:?}"
    );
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

struct WeakConsumer;

impl Plugin for WeakConsumer {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.after_capability::<Database>();
    }
}

#[test]
fn after_capability_orders_after_provider_when_present_and_ignores_absence() {
    // 没有提供方时不报错。
    let alone = vec![RegisteredPlugin::new(WeakConsumer, None).unwrap()];
    assert_eq!(resolve_graph(&alone).unwrap(), vec![0]);

    // 存在提供方时必须排在提供方之后，不受注册顺序影响。
    let with_provider = vec![
        RegisteredPlugin::new(WeakConsumer, None).unwrap(),
        RegisteredPlugin::new(DatabasePlugin, None).unwrap(),
    ];
    assert_eq!(resolve_graph(&with_provider).unwrap(), vec![1, 0]);
}

struct SecondaryBundlePlugin;

impl Plugin for SecondaryBundlePlugin {
    fn embedded_plugins() -> Vec<PluginId> {
        vec![PluginId::of::<DatabasePlugin>()]
    }
}

#[test]
fn registry_rejects_embedded_plugin_duplicates_across_all_registration_orders() {
    let mut single_then_bundle = PluginRegistry::new();
    single_then_bundle.try_register(DatabasePlugin).unwrap();
    let error = single_then_bundle
        .try_register(BundlePlugin)
        .err()
        .expect("expected conflict");
    assert!(
        matches!(error, PluginError::EmbeddedPluginConflict { .. }),
        "{error}"
    );
    assert!(error.is_configuration());

    let mut bundle_then_single = PluginRegistry::new();
    bundle_then_single.try_register(BundlePlugin).unwrap();
    let error = bundle_then_single
        .try_register(DatabasePlugin)
        .err()
        .expect("expected conflict");
    assert!(
        matches!(error, PluginError::EmbeddedPluginConflict { .. }),
        "{error}"
    );

    let mut bundle_then_bundle = PluginRegistry::new();
    bundle_then_bundle.try_register(BundlePlugin).unwrap();
    let error = bundle_then_bundle
        .try_register(SecondaryBundlePlugin)
        .err()
        .expect("expected conflict");
    assert!(
        matches!(error, PluginError::EmbeddedPluginConflict { .. }),
        "{error}"
    );

    // 跨 framework 与 custom 预检同样拦截 embedded_plugins 冲突。
    let mut framework = PluginRegistry::new();
    framework.register(DatabasePlugin);
    let mut custom = PluginRegistry::new();
    custom.register(BundlePlugin);
    let errors = custom.graph_errors(&framework, false);
    assert!(
        errors.iter().any(|item| item.contains("registered twice")),
        "{errors:?}"
    );
}

struct SampleBundle;

impl PluginBundle for SampleBundle {
    fn register(self, registry: &mut PluginRegistry) -> PluginResult {
        registry.try_register(DatabasePlugin)?;
        registry.try_register(RepositoryPlugin)?;
        Ok(())
    }
}

#[tokio::test]
async fn plugin_bundle_expands_top_level_plugins_and_exposes_capabilities_on_probe() {
    use crate::ConfigLoader;
    use crate::plugin::{PluginManager, PluginRun, ProcessLocalProbe};
    use std::sync::Mutex;

    struct CapabilityProbeReader(Arc<Mutex<(bool, bool, bool)>>);

    impl Plugin for CapabilityProbeReader {
        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            let probe = ctx.process_local_probe()?;
            *self.0.lock().unwrap() = (
                probe.is_registered::<DatabasePlugin>(),
                probe.has_capability::<Database>(),
                probe.has_capability::<HintedCapability>(),
            );
            Ok(())
        }
    }

    let mut registry = PluginRegistry::new();
    registry.try_register_bundle(SampleBundle).unwrap();
    let preflight_probe =
        ProcessLocalProbe::new(ConfigLoader::testing().load().unwrap(), registry.ids())
            .with_capabilities(registry.provided_capabilities());
    assert!(preflight_probe.is_registered::<DatabasePlugin>());
    assert!(preflight_probe.is_registered::<RepositoryPlugin>());
    assert!(preflight_probe.has_capability::<Database>());
    assert!(!preflight_probe.has_capability::<HintedCapability>());

    // 重复注册 bundle 成员应立即被拒绝且不污染原 registry。
    assert!(matches!(
        registry.try_register_bundle(SampleBundle),
        Err(PluginError::DuplicatePlugin { .. })
    ));

    let seen = Arc::new(Mutex::new((false, false, false)));
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.register_bundle(SampleBundle).unwrap();
    manager
        .register(CapabilityProbeReader(seen.clone()))
        .unwrap();
    manager.boot().await.unwrap();
    manager.shutdown().await.unwrap();
    assert_eq!(*seen.lock().unwrap(), (true, true, false));
}
