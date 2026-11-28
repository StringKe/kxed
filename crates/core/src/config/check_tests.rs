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

crate::config_section!(Owned, owners = [OwnerPlugin, OtherOwner]);

#[derive(serde::Deserialize)]
struct Shared {
    limit: u32,
}

impl ConfigSection for Shared {
    const NAMESPACE: &'static str = "check_tests_shared";
}

struct FirstReader;
impl Plugin for FirstReader {}

struct SecondReader;
impl Plugin for SecondReader {}

crate::config_section!(
    Shared,
    owners = [SecondReader],
    cluster_consistent = ["limit"]
);
crate::config_section!(Shared, owners = [FirstReader]);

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

/// 配了值却未注册任何 owner 时列出 namespace 与 owner 名；应用读取过或已注册 owner 后即从列表中排除。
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

/// 同一类型在两个地方登记时 owner 取并集：任一 owner 注册即算有读者，都没注册时列出全部 owner。
#[test]
fn owners_registered_in_two_places_are_merged() {
    let config = ConfigLoader::testing()
        .with_override("check_tests_shared.limit", 1)
        .unwrap()
        .load()
        .unwrap();
    let listed = |registered: &[PluginId]| {
        unregistered_owner_sections(&config, registered)
            .unwrap()
            .into_iter()
            .filter(|section| section.starts_with("check_tests_shared"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        listed(&[]),
        ["check_tests_shared (FirstReader or SecondReader)"]
    );
    assert!(listed(&[PluginId::of::<FirstReader>()]).is_empty());
    assert!(listed(&[PluginId::of::<SecondReader>()]).is_empty());

    let merged = crate::section_checks()
        .into_iter()
        .filter(|check| check.namespace == "check_tests_shared")
        .collect::<Vec<_>>();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].cluster_consistent, ["limit"]);
    assert_eq!(config.config::<Shared>().unwrap().limit, 1);
}

/// 任一次登记没写 owner 时合并结果也没有 owner，应用自己读的 section 不会因别处追加 owner 而被跳过；别的类型不参与合并。
#[test]
fn an_ownerless_registration_keeps_the_section_the_apps_own() {
    let ownerless = registration::<Owned>("merged");
    let owned: &'static crate::SectionCheck = Box::leak(Box::new(crate::SectionCheck {
        owners: &[PluginId::of::<OwnerPlugin>],
        ..*registration::<Owned>("merged")
    }));
    let merged = super::check::merged(&[ownerless, owned]);
    assert_eq!(merged.len(), 1);
    assert!(merged[0].owners.is_empty());

    let merged = super::check::merged(&[owned, registration::<Required>("merged")]);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].owners.len(), 1);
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

#[test]
fn a_star_segment_covers_any_one_segment_and_its_subtree() {
    let covers = crate::SectionCheck::matches_key;
    assert!(covers("disks.*.s3.bucket", "disks.media.s3.bucket"));
    assert!(covers("disks.*.s3", "disks.media.s3.secret_access_key"));
    assert!(!covers("disks.*.s3.bucket", "disks.media.s3"));
    assert!(!covers("disks.*.s3.bucket", "disks.media.local.bucket"));
    assert!(!covers("storage.url", "storage.urls"));
}

/// 带 `*` 的键按已配置的条目展开，叶子没配时取 null；不带 `*` 的键没配时取缺省。
#[test]
fn starred_cluster_keys_expand_over_the_configured_entries() {
    let check = crate::SectionCheck {
        namespace: "check_tests_disks",
        cluster_consistent: &["region", "disks.*.bucket"],
        defaults: || serde_json::json!({ "region": "us-east-1" }),
        ..*registration::<Owned>("check_tests_disks")
    };
    let repository = ConfigLoader::testing()
        .with_override("check_tests_disks.disks.media.bucket", "media")
        .and_then(|loader| loader.with_override("check_tests_disks.disks.archive.root", "storage"))
        .and_then(|loader| loader.load())
        .unwrap();
    let values = check.cluster_values(&repository);
    let expected = [
        ("check_tests_disks.region", serde_json::json!("us-east-1")),
        (
            "check_tests_disks.disks.archive.bucket",
            serde_json::Value::Null,
        ),
        (
            "check_tests_disks.disks.media.bucket",
            serde_json::json!("media"),
        ),
    ];
    let expected: Vec<(String, serde_json::Value)> = expected
        .into_iter()
        .map(|(path, value)| (path.to_owned(), value))
        .collect();
    assert_eq!(values, expected);
    let empty = ConfigLoader::testing().load().unwrap();
    assert_eq!(check.cluster_values(&empty).len(), 1);
}
