use crate::plugin::{Plugin, PluginId, PluginManager, PluginRun, ProcessLocalProbe};
use crate::{
    check_registered_sections, unregistered_owner_sections, ConfigLoader, ConfigSection,
    ProcessLocalSurface, ProcessLocalUse, ProcessTopology,
};
use std::sync::{Arc, Mutex};

#[derive(serde::Deserialize)]
struct Owned {
    limit: u32,
}

impl ConfigSection for Owned {
    const NAMESPACE: &'static str = "check_tests_owned";

    fn validate(&self) -> Result<(), crate::ConfigError> {
        crate::ConfigError::ensure_range(Self::NAMESPACE, "limit", u64::from(self.limit), 1, 10)
    }
}

struct OwnerPlugin;
impl Plugin for OwnerPlugin {}

struct OtherOwner;
impl Plugin for OtherOwner {}

crate::config_section!(Owned, plugins = [OwnerPlugin, OtherOwner]);

#[derive(serde::Deserialize)]
struct Required {
    max_text_bytes: usize,
}

impl ConfigSection for Required {
    const NAMESPACE: &'static str = "check_tests_required";
}

crate::config_section!(Required);

fn repository(limit: u32) -> crate::ConfigRepository {
    ConfigLoader::testing()
        .with_override("check_tests_owned.limit", limit)
        .unwrap()
        .with_override("check_tests_required.max_text_bytes", 256)
        .unwrap()
        .load()
        .unwrap()
}

fn errors_of(errors: &[crate::ConfigError], namespace: &str) -> Vec<String> {
    errors
        .iter()
        .map(ToString::to_string)
        .filter(|error| error.contains(namespace))
        .collect()
}

/// 编入 binary 就认领 namespace；有 owner 的 section 只在任一 owner 注册时读取校验。
#[test]
fn an_owned_section_is_read_only_when_an_owner_is_registered() {
    let unregistered: [PluginId; 0] = [];
    let config = repository(0);
    assert!(check_registered_sections(&config, &unregistered).is_empty());
    assert!(config.unclaimed_namespaces().is_empty());

    let registered = [PluginId::of::<OtherOwner>()];
    let errors = check_registered_sections(&config, &registered);
    assert!(
        errors_of(&errors, "check_tests_owned")
            .iter()
            .any(|error| error.contains("limit")),
        "{errors:?}"
    );

    let valid = repository(5);
    assert!(check_registered_sections(&valid, &registered).is_empty());
    assert_eq!(valid.config::<Required>().unwrap().max_text_bytes, 256);
}

/// 配了值却没有注册任何 owner 时列出 namespace 与 owner 名；应用读过一次或注册了 owner 就不再列出。
#[test]
fn a_configured_section_without_a_registered_owner_is_listed_until_read() {
    let expected = vec!["check_tests_owned (OwnerPlugin or OtherOwner)".to_owned()];
    let listed = |config: &crate::ConfigRepository, registered: &[PluginId]| {
        unregistered_owner_sections(config, registered).unwrap()
    };
    let config = repository(5);
    assert_eq!(listed(&config, &[]), expected);
    let registered = [PluginId::of::<OwnerPlugin>()];
    assert!(listed(&config, &registered).is_empty());
    config.config::<Owned>().unwrap();
    assert!(listed(&config, &[]).is_empty());

    let raw = repository(5);
    raw.get::<u32>("check_tests_owned.limit").unwrap();
    assert!(listed(&raw, &[]).is_empty());
    let empty = ConfigLoader::testing().load().unwrap();
    assert!(listed(&empty, &[]).is_empty());
}

/// 应用自己的 section 没有配置值也要检查，缺必填项时报错直接给出配置文件与环境变量两种写法。
#[test]
fn an_application_section_without_values_fails_closed_with_the_fix() {
    let empty = ConfigLoader::testing().load().unwrap();
    let errors = errors_of(
        &check_registered_sections(&empty, &[]),
        "check_tests_required",
    );
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains(
            "`check_tests_required.max_text_bytes` is required: set it in config/check_tests_required.toml or KXED__CHECK_TESTS_REQUIRED__MAX_TEXT_BYTES"
        ),
        "{errors:?}"
    );
    assert!(empty.unclaimed_namespaces().is_empty());
}

fn registration<T: ConfigSection>(namespace: &'static str) -> &'static crate::SectionCheck {
    Box::leak(Box::new(crate::SectionCheck {
        namespace,
        type_name: std::any::type_name::<T>,
        type_id: std::any::TypeId::of::<T>,
        cluster_consistent: &[],
        owners: &[],
        secret_keys: &[],
        defaults: T::defaults,
        check: |_| Ok(()),
    }))
}

/// 同一类型登记两次不算冲突；两个类型认领同一个 namespace 时点名双方与改法。
#[test]
fn two_types_claiming_one_namespace_conflict() {
    let owned = registration::<Owned>("shared");
    assert!(super::check::conflicts_in(&[owned, registration::<Owned>("shared")]).is_empty());
    assert!(super::check::conflicts_in(&[owned, registration::<Required>("other")]).is_empty());

    let errors = super::check::conflicts_in(&[owned, registration::<Required>("shared")]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    let error = errors[0].to_string();
    assert!(
        error.contains("config namespace shared is declared by both")
            && error.contains("check_tests::Owned")
            && error.contains("check_tests::Required")
            && error.contains("#[config(namespace"),
        "{error}"
    );
}

struct Probing(Arc<Mutex<Option<bool>>>);

impl Plugin for Probing {
    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> crate::plugin::PluginResult<Vec<ProcessLocalUse>> {
        Ok(if probe.is_registered::<OwnerPlugin>() {
            Vec::new()
        } else {
            vec![ProcessLocalUse::new(
                ProcessLocalSurface::Cache,
                "no shared owner is registered",
            )]
        })
    }

    async fn start(&mut self, ctx: PluginRun) -> crate::plugin::PluginResult {
        let probe = ctx.process_local_probe()?;
        *self.0.lock().unwrap() = Some(probe.is_registered::<OwnerPlugin>());
        Ok(())
    }
}

async fn boot(with_owner: bool) -> (crate::plugin::PluginResult, Option<bool>) {
    let seen = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository(5)).unwrap();
    manager
        .provide_framework_state(ProcessTopology::cluster())
        .unwrap();
    if with_owner {
        manager.register(OwnerPlugin).unwrap();
    }
    manager.register(Probing(seen.clone())).unwrap();
    let result = match manager.build() {
        Ok(()) => manager.start().await,
        Err(error) => Err(error),
    };
    let _ = manager.shutdown().await;
    let observed = *seen.lock().unwrap();
    (result, observed)
}

/// start 阶段的 probe 看到的注册清单就是 manager 里的 plugin，与预检传入的清单同源。
/// 框架在 build 之前用同一份清单判定进程内实现面：缺 owner 时是配置错误，plugin 不会被启动。
#[tokio::test]
async fn the_start_probe_sees_the_registered_plugins() {
    let (result, seen) = boot(true).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(seen, Some(true));
    let (result, seen) = boot(false).await;
    assert_eq!(seen, None, "the plugin must not start");
    let error = result.unwrap_err();
    assert!(error.is_configuration(), "{error}");
    let error = error.to_string();
    assert!(error.contains("no shared owner is registered"), "{error}");
}
