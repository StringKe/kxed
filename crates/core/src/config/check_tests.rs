use crate::plugin::{Plugin, PluginId, PluginManager, PluginRun, ProcessLocalProbe};
use crate::{
    check_registered_sections, ConfigLoader, ConfigSection, ProcessLocalSurface, ProcessLocalUse,
    ProcessTopology,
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

fn repository(limit: u32) -> crate::ConfigRepository {
    ConfigLoader::testing()
        .with_override("check_tests_owned.limit", limit)
        .unwrap()
        .load()
        .unwrap()
}

/// 有 owner 的 section 只在任一 owner 注册时被读取与认领，否则留在未认领里。
#[test]
fn an_owned_section_is_claimed_only_when_an_owner_is_registered() {
    let unregistered: [PluginId; 0] = [];
    let config = repository(0);
    assert!(check_registered_sections(&config, &unregistered).is_empty());
    assert_eq!(config.unclaimed_namespaces(), ["check_tests_owned"]);

    let registered = [PluginId::of::<OtherOwner>()];
    let errors = check_registered_sections(&config, &registered);
    assert!(
        errors
            .iter()
            .any(|error| error.to_string().contains("limit")),
        "{errors:?}"
    );

    let valid = repository(5);
    assert!(check_registered_sections(&valid, &registered).is_empty());
    assert!(valid.unclaimed_namespaces().is_empty());
}

struct Probing(Arc<Mutex<Option<bool>>>);

impl Plugin for Probing {
    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> crate::plugin::PluginResult<Vec<ProcessLocalUse>> {
        Ok(if probe.registered::<OwnerPlugin>() {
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
        *self.0.lock().unwrap() = Some(probe.registered::<OwnerPlugin>());
        ctx.require_state::<ProcessTopology>()?
            .check_process_local(&self.process_local_surfaces(&probe)?)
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
#[tokio::test]
async fn the_start_probe_sees_the_registered_plugins() {
    let (result, seen) = boot(true).await;
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(seen, Some(true));
    let (result, seen) = boot(false).await;
    assert_eq!(seen, Some(false));
    let error = result.unwrap_err().to_string();
    assert!(error.contains("no shared owner is registered"), "{error}");
}
