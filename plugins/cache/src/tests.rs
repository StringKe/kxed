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
            cache.run_pending_tasks().await;
            assert_eq!(cache.entry_count(), 1);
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
fn expiration_outside_one_second_and_the_moka_limit_is_rejected_before_build() {
    for key in ["cache.time_to_live_secs", "cache.time_to_idle_secs"] {
        for value in [0_u64, 31_536_000_001] {
            let repository = ConfigLoader::testing()
                .with_override(key, value)
                .unwrap()
                .load()
                .unwrap();
            let error = repository
                .section::<CacheConfig>()
                .err()
                .expect("out of range expiration must fail");
            let message = error.to_string();
            assert!(
                message.contains(key.trim_start_matches("cache."))
                    && message.contains("must be between"),
                "{key}={value}: {message}"
            );
        }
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
    cache.run_pending_tasks().await;
    assert_eq!(cache.entry_count(), 1);

    manager.shutdown().await.unwrap();
    assert_maintenance_removed_every_entry(&cache);
    assert!(cache.get(&key).await.is_none());
}

// entry_count 与 weighted_size 只在 maintenance 结束时更新，invalidate_all 本身不改变它们。
fn assert_maintenance_removed_every_entry(cache: &LocalCache) {
    assert_eq!(cache.entry_count(), 0);
    assert_eq!(cache.weighted_size(), 0);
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
    assert_maintenance_removed_every_entry(&cache);
    let key: CacheKey = Arc::from("rollback");
    assert!(cache.get(&key).await.is_none());
}

#[tokio::test]
async fn a_value_larger_than_the_byte_budget_is_never_kept() {
    let cache = ConfigLoader::testing()
        .with_override("cache.max_capacity_bytes", 64)
        .unwrap()
        .with_override("cache.max_entries", 8)
        .unwrap()
        .load()
        .unwrap()
        .section::<CacheConfig>()
        .unwrap()
        .build_cache();
    for key in ["a", "b", "c"] {
        cache.insert(Arc::from(key), Arc::from(&b"v"[..])).await;
    }
    cache.run_pending_tasks().await;
    assert_eq!(cache.entry_count(), 3);

    let oversized: CacheValue = Arc::from(vec![0_u8; 64]);
    cache.insert(Arc::from("fresh"), oversized.clone()).await;
    cache.run_pending_tasks().await;
    assert!(cache.get("fresh").await.is_none());
    assert_eq!(cache.entry_count(), 3);

    cache.insert(Arc::from("a"), oversized).await;
    cache.run_pending_tasks().await;
    assert!(cache.get("a").await.is_none());
    assert_eq!(cache.entry_count(), 0);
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

async fn boot_scope(topology: ProcessTopology, acknowledged: bool) -> CacheScope {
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
    manager.provide_framework_state(topology).unwrap();
    manager.register(CachePlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let scope = manager.app_state().require::<CacheScope>().unwrap();
    manager.shutdown().await.unwrap();
    scope.as_ref().clone()
}

#[tokio::test]
async fn a_process_local_cache_reports_degraded_only_in_an_unacknowledged_cluster() {
    let single = boot_scope(ProcessTopology::single_process(), false).await;
    assert!(!single.clustered());
    assert!(!single.is_degraded());

    let clustered = boot_scope(ProcessTopology::cluster(), false).await;
    assert!(clustered.clustered());
    assert!(!clustered.acknowledged());
    assert!(clustered.is_degraded());

    let acknowledged = boot_scope(ProcessTopology::cluster(), true).await;
    assert!(acknowledged.clustered());
    assert!(acknowledged.acknowledged());
    assert!(!acknowledged.is_degraded());
}

#[tokio::test]
async fn a_member_joining_after_start_turns_the_scope_degraded() {
    let topology = ProcessTopology::single_process();
    let scope = boot_scope(topology.clone(), false).await;
    assert!(!scope.is_degraded());
    topology.mark_clustered();
    assert!(scope.clustered());
    assert!(scope.is_degraded());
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
