use super::*;
use kxed_core::plugin::{
    Plugin, PluginDependencies, PluginError, PluginFuture, PluginManager, PluginStart,
};
use kxed_core::{ConfigLoader, ProcessTopology};
use std::sync::{Arc, Mutex};

struct FailAfterCache(Arc<Mutex<Option<Arc<LocalCache>>>>);

impl Plugin for FailAfterCache {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<CachePlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let cache = ctx.state::<LocalCache>()?;
            cache
                .insert(Arc::from("rollback"), Arc::from(&b"value"[..]))
                .await;
            *self.0.lock().unwrap() = Some(cache);
            Err(PluginError::message("dependent startup failed"))
        })
    }
}

#[test]
fn invalid_capacity_and_entry_bounds_are_rejected() {
    for (path, value) in [
        ("cache.max_capacity_bytes", 0_u64),
        ("cache.max_capacity_bytes", 1_073_741_825),
        ("cache.max_entries", 0),
        ("cache.max_entries", 1_048_577),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        let error = repository
            .section::<CacheConfig>()
            .err()
            .expect("invalid cache bounds must fail");
        assert!(error
            .to_string()
            .contains(path.trim_start_matches("cache.")));
    }
}

#[test]
fn expiration_beyond_moka_limit_is_rejected_before_build() {
    for key in ["cache.time_to_live_secs", "cache.time_to_idle_secs"] {
        let repository = ConfigLoader::testing()
            .with_override(key, 31_536_000_001_u64)
            .unwrap()
            .load()
            .unwrap();
        let error = repository
            .section::<CacheConfig>()
            .err()
            .expect("oversized expiration must fail");
        assert!(error.to_string().contains("must be between"), "{error}");
    }
}

#[tokio::test]
async fn lifecycle_publishes_zero_copy_values_and_clears_on_shutdown() {
    let repository = ConfigLoader::testing().load().unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();

    let cache = manager.app_state().require::<LocalCache>().unwrap();
    let key: CacheKey = Arc::from("account:42");
    let value: CacheValue = Arc::from(&b"cached-value"[..]);
    cache.insert(key.clone(), value.clone()).await;
    let loaded = cache.get(&key).await.unwrap();
    assert!(Arc::ptr_eq(&value, &loaded));

    manager.shutdown().await.unwrap();
    assert!(cache.get(&key).await.is_none());
}

#[tokio::test]
async fn empty_payloads_still_consume_the_entry_budget() {
    let repository = ConfigLoader::testing()
        .with_override("cache.max_capacity_bytes", 4)
        .unwrap()
        .with_override("cache.max_entries", 2)
        .unwrap()
        .load()
        .unwrap();
    let config = repository.section::<CacheConfig>().unwrap();
    let cache = config.build_cache();
    for key in ["a", "b", "c"] {
        cache.insert(Arc::from(key), Arc::from(&b""[..])).await;
    }
    cache.run_pending_tasks().await;
    assert!(cache.entry_count() <= 2);
    assert!(cache.weighted_size() <= 4);
}

#[tokio::test]
async fn later_start_failure_rolls_back_cache_maintenance() {
    let observed = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(FailAfterCache(observed.clone())).unwrap();
    manager.register(CachePlugin::new()).unwrap();
    assert!(manager.boot().await.is_err());

    let cache = observed.lock().unwrap().take().unwrap();
    let key: CacheKey = Arc::from("rollback");
    assert!(cache.get(&key).await.is_none());
}

#[tokio::test]
async fn configured_expiration_reaches_the_matching_cache_policy() {
    let defaults = ConfigLoader::testing()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .unwrap()
        .build_cache();
    assert_eq!(
        defaults.policy().time_to_live(),
        Some(std::time::Duration::from_secs(300))
    );
    assert_eq!(defaults.policy().time_to_idle(), None);

    let idle = ConfigLoader::testing()
        .with_override("cache.time_to_idle_secs", 2)
        .unwrap()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .unwrap()
        .build_cache();
    assert_eq!(
        idle.policy().time_to_live(),
        Some(std::time::Duration::from_secs(300))
    );
    assert_eq!(
        idle.policy().time_to_idle(),
        Some(std::time::Duration::from_secs(2))
    );
}

#[tokio::test]
async fn an_entry_whose_expiration_has_not_elapsed_is_still_readable() {
    let cache = ConfigLoader::testing()
        .with_override("cache.time_to_live_secs", 31_536_000)
        .unwrap()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .unwrap()
        .build_cache();
    let key: CacheKey = Arc::from("account:7");
    let value: CacheValue = Arc::from(&b"cached"[..]);
    cache.insert(key.clone(), value.clone()).await;
    cache.run_pending_tasks().await;
    let loaded = cache.get(&key).await.expect("entry is not expired yet");
    assert!(Arc::ptr_eq(&value, &loaded));
}

async fn boot_scope(clustered: bool, acknowledged: bool) -> CacheScope {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(
            ConfigLoader::testing()
                .with_override("cache.allow_process_local_in_cluster", acknowledged)
                .unwrap()
                .load()
                .unwrap(),
        )
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology { clustered })
        .unwrap();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let scope = *manager.app_state().require::<CacheScope>().unwrap();
    manager.shutdown().await.unwrap();
    scope
}

#[tokio::test]
async fn a_process_local_cache_reports_degraded_only_in_an_unacknowledged_cluster() {
    let single = boot_scope(false, false).await;
    assert!(!single.clustered);
    assert!(!single.is_degraded());

    let clustered = boot_scope(true, false).await;
    assert!(clustered.clustered);
    assert!(!clustered.acknowledged);
    assert!(clustered.is_degraded());

    let acknowledged = boot_scope(true, true).await;
    assert!(acknowledged.clustered);
    assert!(acknowledged.acknowledged);
    assert!(!acknowledged.is_degraded());
}

#[test]
fn the_cluster_acknowledgement_defaults_to_false_and_rejects_unknown_fields() {
    let config = ConfigLoader::testing()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .unwrap();
    assert!(!config.allow_process_local_in_cluster);

    let error = ConfigLoader::testing()
        .with_override("cache.allow_process_local_in_clusters", true)
        .unwrap()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .err()
        .expect("a misspelled cache key must fail closed");
    assert!(
        error
            .to_string()
            .contains("allow_process_local_in_clusters"),
        "{error}"
    );
}
